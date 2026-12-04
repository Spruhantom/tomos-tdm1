//! Human account discovery for the user picker.
//!
//! Accounts are looked up through NSS (`getent passwd`), so a directory next to
//! the local files — SSSD for FreeIPA, AD or LDAP, winbind, nss-ldap — is seen
//! the same way the rest of the system sees it.

use std::fs;
use std::io::Read as _;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub display_name: String,
    pub uid: u32,
    /// Which side of `/etc/passwd` the account is on.
    pub origin: Origin,
}

/// Where an account the picker offers comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Listed in `/etc/passwd` on this machine.
    Local,
    /// Only the directory knows it: SSSD, winbind or nss-ldap.
    Directory,
}

impl Origin {
    /// What `tdm list-users` adds after the account, so the origin of a name
    /// in the picker is visible without cross-reading `tdm check`.
    pub fn note(&self) -> &'static str {
        match self {
            Origin::Local => "",
            Origin::Directory => " (directory)",
        }
    }
}

/// An SSSD domain, from the `[domain/NAME]` sections of `/etc/sssd/sssd.conf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Domain {
    pub name: String,
    /// `enumerate = true`: the domain lists all of its accounts, which is the
    /// only way they can appear in a picker built from `getent passwd`.
    pub enumerate: bool,
}

/// Where SSSD keeps its configuration.
pub const SSSD_CONF: &str = "/etc/sssd/sssd.conf";

const MIN_UID: u32 = 1000;
/// `nobody` and `nobody4`: "no such account" entries some systems put above
/// the human range.
const NOBODY_UID: u32 = 65534;
const NOBODY4_UID: u32 = 65535;

fn is_login_shell(shell: &str) -> bool {
    !(shell.is_empty()
        || shell.ends_with("/nologin")
        || shell.ends_with("/false")
        || shell.ends_with("/sync"))
}

/// Parse `/etc/passwd`-formatted text into login-capable human users.
///
/// `getent passwd` prints the same syntax, so this parses both the local file
/// and the NSS view.
pub fn parse_passwd(contents: &str) -> Vec<User> {
    let mut users: Vec<User> = contents
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            if fields.len() < 7 || fields[0].is_empty() || fields[0].starts_with('#') {
                return None;
            }
            let uid: u32 = fields[2].parse().ok()?;
            // Above MIN_UID covers directory accounts too, whose uids are often
            // far larger than any local one; only the "no such user" ids and
            // non-login shells are dropped.
            if uid < MIN_UID
                || uid == NOBODY_UID
                || uid == NOBODY4_UID
                || !is_login_shell(fields[6])
            {
                return None;
            }
            let gecos = fields[4].split(',').next().unwrap_or("").trim();
            Some(User {
                name: fields[0].to_owned(),
                display_name: if gecos.is_empty() {
                    fields[0].to_owned()
                } else {
                    gecos.to_owned()
                },
                uid,
                // Everything in one `/etc/passwd`-formatted text is treated
                // as local until `from_sources` knows better.
                origin: Origin::Local,
            })
        })
        .collect();
    users.sort_by_key(|u| u.uid);
    users.dedup_by(|a, b| a.name == b.name);
    users
}

/// The accounts to offer, as NSS reports them.
pub fn discover_users() -> Vec<User> {
    let nss = nss_passwd();
    let local = local_passwd();
    from_sources(nss.as_deref(), &local)
}

/// `/etc/passwd` as text, read once so that the accounts the directory reports
/// later are compared against the same file the picker was drawn from.
pub fn local_passwd() -> String {
    fs::read_to_string("/etc/passwd").unwrap_or_default()
}

/// The accounts in `/etc/passwd`, without asking NSS.
///
/// The login screen draws its picker from this so the screen can appear at
/// once: `getent` talks to a directory server, and one that has stopped
/// answering would otherwise hold the sign-in screen for [`LOOKUP_TIMEOUT`].
pub fn local_users() -> Vec<User> {
    parse_passwd(&local_passwd())
}

/// The accounts only the directory knows, to add once its answer arrives.
///
/// Everything `/etc/passwd` lists is left out: the screen has already drawn
/// those, so a late answer can only add rows, never reorder or rename one.
pub fn directory_users(nss: Option<&str>, local: &str) -> Vec<User> {
    from_sources(nss, local)
        .into_iter()
        .filter(|user| user.origin == Origin::Directory)
        .collect()
}

/// How long an NSS lookup may take before TDM stops waiting for it.
///
/// The login screen asks for the account list before it can draw, and `getent`
/// talks to the directory: a server that stopped answering must not hold the
/// screen for as long as NSS is willing to retry. A directory that is up
/// answers in a fraction of a second.
pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(3);

/// What an NSS lookup gave back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// The accounts, in `getent passwd` syntax.
    Print(String),
    /// No answer: no `getent`, a non-zero exit, or nothing printed.
    NoAnswer,
    /// It was still running at the deadline and was stopped. Worth keeping
    /// apart from `NoAnswer`: a directory that stopped answering is a
    /// different problem from a host without one.
    TimedOut,
}

impl Lookup {
    pub fn text(&self) -> Option<&str> {
        match self {
            Lookup::Print(text) => Some(text),
            _ => None,
        }
    }
}

/// What `getent passwd` prints: the local files plus every service
/// `/etc/nsswitch.conf` lists after them. Public so `tdm 2fa` can tell a
/// directory account from a local one.
pub fn nss_passwd() -> Option<String> {
    nss_lookup().text().map(str::to_owned)
}

/// The same lookup, keeping the reason there is no list.
pub fn nss_lookup() -> Lookup {
    run_with_timeout("getent", &["passwd"], LOOKUP_TIMEOUT)
}

/// Run a command and give up on it after `limit`, killing it.
fn run_with_timeout(program: &str, args: &[&str], limit: Duration) -> Lookup {
    let mut child = match Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return Lookup::NoAnswer,
    };
    // Drain the output from a thread: a pipe that fills up would stop the
    // child from ever exiting on a host with thousands of accounts.
    let Some(mut pipe) = child.stdout.take() else {
        return Lookup::NoAnswer;
    };
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        pipe.read_to_string(&mut text).ok().map(|_| text)
    });
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let text = reader.join().ok().flatten();
                return match text {
                    Some(text) if status.success() && !text.trim().is_empty() => {
                        Lookup::Print(text)
                    }
                    _ => Lookup::NoAnswer,
                };
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            // Out of time, or the child cannot be asked about: stop it. The
            // reader thread ends when the pipe closes.
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Lookup::TimedOut;
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Lookup::NoAnswer;
            }
        }
    }
}

/// The NSS view when there is one, `/etc/passwd` otherwise — a host whose NSS
/// setup is broken still gets its local accounts.
///
/// Accounts that `/etc/passwd` does not mention are marked as the directory's,
/// which is what `tdm list-users` prints and what stops a directory account
/// from looking like one `tdm 2fa enable` could enroll.
pub fn from_sources(nss: Option<&str>, local: &str) -> Vec<User> {
    match nss {
        Some(text) if !text.trim().is_empty() => {
            let mut users = parse_passwd(text);
            for user in &mut users {
                user.origin = if local_account(local, &user.name) {
                    Origin::Local
                } else {
                    Origin::Directory
                };
            }
            users
        }
        _ => parse_passwd(local),
    }
}

/// Whether `/etc/passwd`-formatted text lists `name`.
pub fn local_account(local: &str, name: &str) -> bool {
    local
        .lines()
        .filter_map(|line| line.split(':').next())
        .any(|entry| entry == name)
}

/// What this process can learn about the SSSD domains on the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sssd {
    /// No configuration file: local accounts only.
    NotConfigured,
    /// The file is there but root-only — as on an IPA client, where
    /// `ipa-client-install` writes it 0600 root:root. Saying "no domain" here
    /// would be wrong; only `sudo tdm check` can list the domains.
    NotReadable,
    /// The domains the file declares.
    Domains(Vec<Domain>),
}

impl Sssd {
    /// Turn the attempt to read `/etc/sssd/sssd.conf` into a state.
    pub fn from_read(result: std::io::Result<String>) -> Self {
        match result {
            Ok(conf) => Sssd::Domains(parse_sssd_domains(&conf)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Sssd::NotConfigured,
            // Permission denied is the normal IPA client case; anything else is
            // still "there, but this run cannot say what is in it".
            Err(_) => Sssd::NotReadable,
        }
    }

    /// The state of `/etc/sssd/sssd.conf` on this machine.
    pub fn state() -> Self {
        Sssd::from_read(fs::read_to_string(SSSD_CONF))
    }
}

/// Where nsswitch sends account lookups.
pub const NSSWITCH: &str = "/etc/nsswitch.conf";

/// The services `/etc/nsswitch.conf` sends `passwd` lookups to.
///
/// `files` and the `systemd` user database are left out: they are parts of this
/// machine, not a directory, and their accounts have their homes here. What is
/// left — `sss`, `winbind`, `ldap` (which nslcd installs) — is a domain, and
/// that is the question the `Account domain:` line answers.
pub fn directory_modules(conf: &str) -> Vec<String> {
    let mut modules: Vec<String> = Vec::new();
    for line in conf.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("passwd") {
            continue;
        }
        for field in value.split_whitespace() {
            // `sss [SUCCESS=return]`: the bracket is a status action, not a module.
            let module = field.split('[').next().unwrap_or("").trim();
            if matches!(module, "sss" | "winbind" | "ldap")
                && !modules.iter().any(|seen| seen == module)
            {
                modules.push(module.to_owned());
            }
        }
    }
    modules
}

/// Where accounts beyond `/etc/passwd` come from, as far as this process can
/// tell: SSSD's configuration file, or nsswitch naming another client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Directory {
    /// Nothing configured: local accounts only.
    None,
    /// SSSD is configured; how much of it can be read is in [`Sssd`].
    Sssd(Sssd),
    /// No SSSD file, but nsswitch hands `passwd` to `winbind` or `ldap`.
    Modules(Vec<String>),
}

impl Directory {
    /// What this machine has, reading both files once.
    pub fn state() -> Self {
        Directory::from_sources(fs::read_to_string(SSSD_CONF), fs::read_to_string(NSSWITCH))
    }

    /// The same from both reads, so the decision can be tested.
    pub fn from_sources(sssd: std::io::Result<String>, nsswitch: std::io::Result<String>) -> Self {
        let sssd = Sssd::from_read(sssd);
        // An SSSD file that is there wins: it is the one that names domains.
        if sssd != Sssd::NotConfigured {
            return Directory::Sssd(sssd);
        }
        let modules = nsswitch
            .map(|conf| directory_modules(&conf))
            .unwrap_or_default();
        if modules.is_empty() {
            Directory::None
        } else {
            Directory::Modules(modules)
        }
    }

    /// Whether some domain, and not only the local files, can provide accounts.
    pub fn configured(&self) -> bool {
        !matches!(self, Directory::None)
    }

    /// The `Account domain:` line of `tdm check`.
    pub fn describe(&self) -> String {
        match self {
            Directory::None | Directory::Sssd(Sssd::NotConfigured) => {
                "none (local accounts only)".to_owned()
            }
            Directory::Modules(modules) => {
                format!("{} (through nsswitch, not SSSD)", modules.join(", "))
            }
            Directory::Sssd(Sssd::NotReadable) => {
                "configured, not readable by this user (run 'sudo tdm check')".to_owned()
            }
            Directory::Sssd(Sssd::Domains(domains)) if domains.is_empty() => {
                "configured, but no [domain/] section".to_owned()
            }
            Directory::Sssd(Sssd::Domains(domains)) => domains
                .iter()
                .map(|domain| {
                    if domain.enumerate {
                        format!("{} (enumerate on)", domain.name)
                    } else {
                        format!("{} (enumerate off: type the name)", domain.name)
                    }
                })
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
}

/// Parse the `[domain/NAME]` sections of an SSSD configuration.
///
/// Only `enumerate` matters here: with it off (SSSD's default) the domain's
/// accounts still authenticate, they are just not listed.
pub fn parse_sssd_domains(conf: &str) -> Vec<Domain> {
    let mut domains: Vec<Domain> = Vec::new();
    let mut current: Option<usize> = None;
    for line in conf.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = line[1..line.len() - 1].trim();
            current = match section.strip_prefix("domain/") {
                Some(name) if !name.is_empty() => {
                    let index = match domains.iter().position(|d| d.name == name) {
                        Some(index) => index,
                        None => {
                            domains.push(Domain {
                                name: name.to_owned(),
                                enumerate: false,
                            });
                            domains.len() - 1
                        }
                    };
                    Some(index)
                }
                // A different kind of section: its keys are not a domain's.
                _ => None,
            };
            continue;
        }
        let Some(index) = current else {
            continue;
        };
        if let Some((key, value)) = line.split_once('=') {
            if key.trim().eq_ignore_ascii_case("enumerate") {
                domains[index].enumerate = matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "true" | "yes" | "1"
                );
            }
        }
    }
    domains
}

/// Validate a typed username before sending it to greetd.
pub fn is_valid_username(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '@' | '$'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWD: &str = "root:x:0:0:root:/root:/bin/bash\n\
        _greetd:x:998:998::/var/lib/greetd:/bin/false\n\
        tom:x:1000:1000:Tom,,,:/home/tom:/bin/bash\n\
        guest:x:1001:1001::/home/guest:/usr/bin/zsh\n\
        svc:x:1002:1002::/srv:/usr/sbin/nologin\n\
        nobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin\n";

    #[test]
    fn keeps_only_human_login_accounts() {
        let users = parse_passwd(PASSWD);
        let names: Vec<_> = users.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(names, ["tom", "guest"]);
        assert_eq!(users[0].display_name, "Tom");
        assert_eq!(users[1].display_name, "guest");
    }

    #[test]
    fn a_domain_account_from_nss_is_offered() {
        // What `getent passwd` prints with SSSD enumerating: the local file
        // plus accounts that live in the directory.
        let nss = format!(
            "{PASSWD}alice:x:1234567890:1234567890:Alice Example:/home/example.test/alice:/bin/bash\n"
        );
        let users = from_sources(Some(&nss), PASSWD);
        let names: Vec<_> = users.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(names, ["tom", "guest", "alice"]);
        assert_eq!(users[2].display_name, "Alice Example");
    }

    #[test]
    fn only_the_accounts_the_directory_adds_are_late_arrivals() {
        let nss = format!(
            "{PASSWD}alice:x:1234567890:1234567890:Alice Example:/home/example.test/alice:/bin/bash\n"
        );
        let late = directory_users(Some(&nss), PASSWD);
        assert_eq!(late.len(), 1, "only the account /etc/passwd does not list");
        assert_eq!(late[0].name, "alice");
        assert_eq!(late[0].origin, Origin::Directory);
        // A host without a directory, or one that did not answer, adds nothing:
        // the screen keeps the local accounts it already drew.
        assert!(directory_users(None, PASSWD).is_empty());
        assert!(directory_users(Some(" \n"), PASSWD).is_empty());
    }

    #[test]
    fn list_users_marks_the_accounts_only_nss_knows() {
        // What `tdm list-users` adds after each name: nothing for a local
        // account, `(directory)` for one the local file does not mention.
        let nss = format!(
            "{PASSWD}alice:x:1234567890:1234567890:Alice Example:/home/example.test/alice:/bin/bash\n"
        );
        let notes: Vec<(String, &'static str)> = from_sources(Some(&nss), PASSWD)
            .iter()
            .map(|user| (user.name.clone(), user.origin.note()))
            .collect();
        assert_eq!(
            notes,
            [
                ("tom".to_owned(), ""),
                ("guest".to_owned(), ""),
                ("alice".to_owned(), " (directory)")
            ]
        );
        // Without NSS every account read is the local file's.
        assert!(from_sources(None, PASSWD)
            .iter()
            .all(|user| user.origin == Origin::Local));
    }

    #[test]
    fn without_nss_the_local_file_still_works() {
        let users = from_sources(None, PASSWD);
        assert_eq!(users.len(), 2);
        // getent printing nothing (NSS down) falls back too.
        assert_eq!(from_sources(Some("  \n"), PASSWD), users);
    }

    #[test]
    fn sssd_domains_and_their_enumerate_setting() {
        let conf = "[sssd]\nservices = nss, pam\n\n\
            [domain/example.test]\n\
            id_provider = ipa\n\
            enumerate = true\n\n\
            [domain/other.test]\n\
            id_provider = ldap\n\n\
            [pam]\n\
            enumerate = true\n";
        let domains = parse_sssd_domains(conf);
        assert_eq!(
            domains,
            [
                Domain {
                    name: "example.test".to_owned(),
                    enumerate: true
                },
                Domain {
                    name: "other.test".to_owned(),
                    enumerate: false
                },
            ]
        );
    }

    #[test]
    fn a_host_without_sssd_has_no_domains() {
        assert_eq!(
            Sssd::from_read(Err(std::io::Error::from(std::io::ErrorKind::NotFound))),
            Sssd::NotConfigured
        );
        assert!(parse_sssd_domains("").is_empty());
        assert!(parse_sssd_domains("[sssd]\nservices = nss\n").is_empty());
    }

    #[test]
    fn a_root_only_sssd_conf_is_not_reported_as_no_domain() {
        // An IPA client: the file is 0600 root:root, so a plain `tdm check`
        // cannot read it and must not claim SSSD is absent.
        for kind in [
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::Other,
        ] {
            assert_eq!(
                Sssd::from_read(Err(std::io::Error::from(kind))),
                Sssd::NotReadable
            );
        }
    }

    #[test]
    fn a_readable_sssd_conf_gives_its_domains() {
        let conf = "[domain/example.test]\nenumerate = true\n";
        assert_eq!(
            Sssd::from_read(Ok(conf.to_owned())),
            Sssd::Domains(vec![Domain {
                name: "example.test".to_owned(),
                enumerate: true
            }])
        );
    }

    #[test]
    fn a_lookup_that_answers_is_read() {
        assert_eq!(
            run_with_timeout(
                "printf",
                &["alice:x:1000:1000::/home/alice:/bin/sh"],
                Duration::from_secs(5)
            ),
            Lookup::Print("alice:x:1000:1000::/home/alice:/bin/sh".to_owned())
        );
    }

    #[test]
    fn a_lookup_that_hangs_is_given_up_on() {
        // What an unreachable directory does to `getent`: it waits. The login
        // screen cannot, so the wait is cut short.
        let start = Instant::now();
        assert_eq!(
            run_with_timeout("sleep", &["30"], Duration::from_millis(200)),
            Lookup::TimedOut
        );
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_failed_lookup_is_no_answer() {
        assert_eq!(
            run_with_timeout("false", &[], Duration::from_secs(5)),
            Lookup::NoAnswer
        );
        // Empty output is no answer too: `getent` printing nothing means NSS
        // knows nothing, and the local file has to be used instead.
        assert_eq!(
            run_with_timeout("true", &[], Duration::from_secs(5)),
            Lookup::NoAnswer
        );
        assert_eq!(
            run_with_timeout("no-such-program-tdm", &[], Duration::from_secs(5)),
            Lookup::NoAnswer
        );
    }

    #[test]
    fn nsswitch_names_the_directory_modules() {
        let conf = "passwd:         files sss\n\
            # passwd: files winbind\n\
            group:          files ldap\n\
            passwd:         compat winbind [SUCCESS=return]\n";
        assert_eq!(
            directory_modules(conf),
            ["sss".to_owned(), "winbind".to_owned()]
        );
        // This machine's own databases are not a directory.
        assert!(directory_modules("passwd: files systemd\n").is_empty());
        assert!(directory_modules("").is_empty());
    }

    #[test]
    fn a_winbind_host_has_a_domain_without_sssd() {
        let state = Directory::from_sources(
            Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
            Ok("passwd: files winbind\n".to_owned()),
        );
        assert_eq!(state, Directory::Modules(vec!["winbind".to_owned()]));
        assert!(state.configured());
        assert_eq!(state.describe(), "winbind (through nsswitch, not SSSD)");
    }

    #[test]
    fn sssd_wins_over_nsswitch_and_a_local_host_has_neither() {
        let sssd = Directory::from_sources(
            Ok("[domain/example.test]\n".to_owned()),
            Ok("passwd: files sss\n".to_owned()),
        );
        assert_eq!(
            sssd.describe(),
            "example.test (enumerate off: type the name)"
        );
        let local = Directory::from_sources(
            Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
            Ok("passwd: files\n".to_owned()),
        );
        assert_eq!(local, Directory::None);
        assert!(!local.configured());
        assert_eq!(local.describe(), "none (local accounts only)");
    }

    #[test]
    fn validates_usernames() {
        assert!(is_valid_username("tom"));
        assert!(is_valid_username("first.last"));
        assert!(is_valid_username("alice@example.test"));
        assert!(!is_valid_username(""));
        assert!(!is_valid_username("-rf"));
        assert!(!is_valid_username("tom smith"));
        assert!(!is_valid_username("a/b"));
    }
}
