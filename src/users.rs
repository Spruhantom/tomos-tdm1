//! Human account discovery for the user picker.
//!
//! Accounts are looked up through NSS (`getent passwd`), so a directory next to
//! the local files — SSSD for FreeIPA, AD or LDAP, winbind, nss-ldap — is seen
//! the same way the rest of the system sees it.

use std::fs;
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub display_name: String,
    pub uid: u32,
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
    let local = fs::read_to_string("/etc/passwd").unwrap_or_default();
    from_sources(nss.as_deref(), &local)
}

/// What `getent passwd` prints: the local files plus every service
/// `/etc/nsswitch.conf` lists after them. `None` when the lookup cannot be made
/// (no `getent`, or it failed). Public so `tdm 2fa` can tell a directory
/// account from a local one.
pub fn nss_passwd() -> Option<String> {
    let output = Command::new("getent").arg("passwd").output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()
        .filter(|text| !text.trim().is_empty())
}

/// The NSS view when there is one, `/etc/passwd` otherwise — a host whose NSS
/// setup is broken still gets its local accounts.
pub fn from_sources(nss: Option<&str>, local: &str) -> Vec<User> {
    match nss {
        Some(text) if !text.trim().is_empty() => parse_passwd(text),
        _ => parse_passwd(local),
    }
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
