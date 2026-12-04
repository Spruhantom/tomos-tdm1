//! Second factor (TOTP) for the login screen.
//!
//! The code is not checked by TDM. greetd authenticates through PAM, and a
//! `pam_google_authenticator.so` line in `/etc/pam.d/greetd` makes PAM ask
//! for the six-digit code after the password; the greeter already answers
//! extra prompts, so the login screen needs no new UI for it.
//!
//! What PAM cannot do is enroll a secret, so this module covers that side:
//! writing `~/.google_authenticator` in the format the module reads, and
//! telling the user whether the PAM stack is actually wired up.

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use crate::users;

/// Per-user secret file, as written by `google-authenticator`.
pub const SECRET_FILE: &str = ".google_authenticator";
/// The PAM service greetd asks when someone signs in at the login screen.
pub const PAM_SERVICE: &str = "/etc/pam.d/greetd";
/// The module that turns a PAM prompt into "type the code from your app".
pub const MODULE: &str = "pam_google_authenticator.so";
/// What the authenticator app shows as the account's issuer.
pub const ISSUER: &str = "TomOS";

/// Where distributions put PAM modules (`/usr/lib64` on Fedora, the
/// multiarch directory on Debian, plain `/usr/lib` on Arch).
const MODULE_DIRS: [&str; 7] = [
    "/usr/lib/x86_64-linux-gnu/security",
    "/usr/lib/aarch64-linux-gnu/security",
    "/usr/lib/security",
    "/usr/lib64/security",
    "/lib/x86_64-linux-gnu/security",
    "/lib64/security",
    "/lib/security",
];

/// The line to add to the PAM service, and why it goes where it says.
pub fn pam_snippet() -> &'static str {
    "auth required pam_google_authenticator.so nullok"
}

pub fn module_path() -> Option<PathBuf> {
    module_dirs()
        .into_iter()
        .map(|dir| Path::new(dir).join(MODULE))
        .find(|path| path.is_file())
}

/// The directories searched for the module. Public so `tdm 2fa status` can
/// say where it looked instead of only that it found nothing.
pub fn module_dirs() -> Vec<&'static str> {
    MODULE_DIRS.to_vec()
}

pub fn secret_path(home: &Path) -> PathBuf {
    home.join(SECRET_FILE)
}

/// Home directory for `user`, from `/etc/passwd`-formatted text.
pub fn home_dir(passwd: &str, user: &str) -> Option<PathBuf> {
    passwd.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 6 || fields[0] != user || fields[5].is_empty() {
            return None;
        }
        Some(PathBuf::from(fields[5]))
    })
}

/// RFC 4648 base32, uppercase and unpadded — what authenticator apps expect.
pub fn base32(data: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for byte in data {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            let index = ((buffer >> (bits - 5)) & 0x1f) as usize;
            out.push(ALPHABET[index] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        let index = ((buffer << (5 - bits)) & 0x1f) as usize;
        out.push(ALPHABET[index] as char);
    }
    out
}

/// 160 bits of entropy from the kernel, as `google-authenticator` uses.
pub fn random_secret() -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut bytes = vec![0u8; 20];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|error| format!("cannot read /dev/urandom: {error}"))?;
    Ok(bytes)
}

/// `otpauth://` URI an authenticator app can scan or import.
pub fn otpauth_url(issuer: &str, account: &str, secret: &str) -> String {
    format!(
        "otpauth://totp/{}:{}?secret={}&issuer={}&algorithm=SHA1&digits=6&period=30",
        percent_encode(issuer),
        percent_encode(account),
        secret,
        percent_encode(issuer)
    )
}

/// Percent-encode everything but the RFC 3986 unreserved characters.
fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The file `pam_google_authenticator` reads: the secret, then its options.
///
/// `WINDOW_SIZE` counts steps, not seconds: 3 is the module's own default and
/// accepts the current code plus one step either side (90 seconds with a 30
/// second step). 17 — the number `google-authenticator` writes for its own
/// five-second ticks — makes the PAM module accept codes four minutes old.
pub fn file_contents(secret: &str) -> String {
    format!("{secret}\n\" RATE_LIMIT 3 30\n\" WINDOW_SIZE 3\n\" DISALLOW_REUSE\n\" TOTP_AUTH\n")
}

/// Numeric uid for `user`, from `/etc/passwd`-formatted text.
pub fn uid_of(passwd: &str, user: &str) -> Option<u32> {
    passwd.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 4 || fields[0] != user {
            return None;
        }
        fields[2].parse().ok()
    })
}

/// Where an account comes from, as far as this machine can tell.
///
/// `tdm 2fa enable` writes into the account's home directory, which works only
/// for accounts in `/etc/passwd`; a directory account's home and second factor
/// are the server's business.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Account {
    /// In `/etc/passwd`, with the home directory TDM would write into.
    Local { home: PathBuf },
    /// In `/etc/passwd`, but without a home directory.
    LocalWithoutHome,
    /// Only the directory knows it: SSSD/FreeIPA, LDAP or winbind.
    Directory,
    /// Neither `/etc/passwd` nor NSS has it.
    Unknown,
}

/// Which of those `user` is, given `/etc/passwd` and the NSS view.
pub fn locate(user: &str, local: &str, nss: Option<&str>) -> Account {
    fn listed(text: &str, user: &str) -> bool {
        text.lines().any(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            fields.len() >= 6 && fields[0] == user
        })
    }
    if listed(local, user) {
        return match home_dir(local, user) {
            Some(home) => Account::Local { home },
            None => Account::LocalWithoutHome,
        };
    }
    if matches!(nss, Some(text) if listed(text, user)) {
        return Account::Directory;
    }
    Account::Unknown
}

/// What `tdm 2fa status` says for a directory account: there is no local
/// secret file to inspect, and the token is enrolled on the server instead.
pub fn directory_status(user: &str) -> String {
    format!(
        "Second factor for {user}:    on the directory server (not a local account)\n\
         Enroll it there, e.g. 'ipa otptoken-add --owner={user} --type=totp --qrcode';\n\
         pam_sss asks for the code at sign-in. See docs/DIRECTORY-ACCOUNTS.md."
    )
}

/// One account whose second factor is enrolled on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enrolled {
    pub name: String,
    /// Only the directory knows this account, not `/etc/passwd`.
    pub directory: bool,
}

/// What a look through the accounts found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    /// Accounts whose home on this machine holds a secret file.
    pub enrolled: Vec<Enrolled>,
    /// Home directories that exist but that this user may not read: a secret
    /// may be in there, so "not enrolled" would be a guess.
    pub unreadable: Vec<String>,
    /// The scan ran out of time, so its answer is partial.
    pub cut_short: bool,
}

/// How long the scan may take before it reports what it has.
///
/// Every account costs a `stat` in its home, and a home on a mount nobody
/// answers would otherwise hold `tdm check` — and the login screen, which goes
/// through the same lookup — forever.
pub const SCAN_TIMEOUT: Duration = Duration::from_secs(3);

/// Accounts that already have a secret file in their home directory.
///
/// The accounts come from NSS (`getent passwd` output, `nss`), with the local
/// file as the fallback when the lookup cannot be made — the same view the
/// picker's list is built from, so an account the directory provides is not
/// invisible here. Directory accounts count too: with `pam_mkhomedir` their
/// home is on this disk, and the `pam_google_authenticator` line in the PAM
/// stack asks for a code from any account that has the file. Each one is
/// marked with where it comes from, so `tdm check` can say which accounts a
/// local `tdm 2fa disable` can reach.
pub fn scan(nss: Option<&str>, local: &str) -> Scan {
    scan_within(nss, local, SCAN_TIMEOUT)
}

/// The same with an explicit deadline.
pub fn scan_within(nss: Option<&str>, local: &str, limit: Duration) -> Scan {
    let sources = match nss {
        Some(text) if !text.trim().is_empty() => text,
        _ => local,
    };
    let found = Arc::new(Mutex::new(Scan::default()));
    let store = Arc::clone(&found);
    let sources = sources.to_owned();
    let local = local.to_owned();
    let (finished, done) = mpsc::channel();
    std::thread::spawn(move || {
        let mut seen: Vec<String> = Vec::new();
        for line in sources.lines() {
            let fields: Vec<&str> = line.split(':').collect();
            // An empty home field would otherwise make the path relative to
            // the current directory, which is not an account's home.
            if fields.len() < 6 || fields[0].is_empty() || fields[5].is_empty() {
                continue;
            }
            let name = fields[0];
            if seen.iter().any(|known| known == name) {
                continue;
            }
            seen.push(name.to_owned());
            let home = Path::new(fields[5]);
            let mut found = store.lock().unwrap();
            if secret_path(home).is_file() {
                found.enrolled.push(Enrolled {
                    name: name.to_owned(),
                    // The same rule the picker uses, so the two views of an
                    // account cannot drift apart.
                    directory: !users::local_account(&local, name),
                });
            } else if matches!(
                std::fs::read_dir(home),
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied
            ) {
                found.unreadable.push(name.to_owned());
            }
        }
        let _ = finished.send(());
    });
    // A thread that runs past the deadline keeps going, but its answer is
    // already forfeited: it holds no file handles the caller needs.
    let cut_short = done.recv_timeout(limit).is_err();
    let mut scan = found.lock().unwrap().clone();
    scan.cut_short = cut_short;
    scan
}

/// How `/etc/pam.d/greetd` handles the second factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PamWiring {
    /// The service file does not exist (greetd is not installed here).
    NoService,
    /// No `pam_google_authenticator.so` line: codes are never asked for.
    Missing,
    /// Wired, but nothing in the stack asks for a password first.
    NoPasswordLine,
    /// Wired before the password prompt: the greeter's typed password would
    /// be answered to the code prompt instead.
    BeforePassword,
    /// Wired after the password prompt, which is what the greeter expects.
    AfterPassword,
}

pub fn pam_wiring(contents: &str) -> PamWiring {
    let mut module_line = None;
    let mut password_line = None;
    for (index, line) in contents.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if module_line.is_none() && trimmed.contains(MODULE) {
            module_line = Some(index);
        }
        // The password comes from pam_unix, directly or through the distro's
        // shared stack: `@include common-auth` on Debian/Ubuntu,
        // `auth substack password-auth` on Fedora, `system-auth` elsewhere.
        if password_line.is_none()
            && (trimmed.contains("pam_unix.so")
                || trimmed.contains("common-auth")
                || trimmed.contains("system-auth")
                || trimmed.contains("password-auth"))
        {
            password_line = Some(index);
        }
    }
    match (module_line, password_line) {
        (None, _) => PamWiring::Missing,
        (Some(_), None) => PamWiring::NoPasswordLine,
        (Some(module), Some(password)) if module > password => PamWiring::AfterPassword,
        (Some(_), Some(_)) => PamWiring::BeforePassword,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_matches_the_rfc4648_vectors() {
        assert_eq!(base32(b""), "");
        assert_eq!(base32(b"f"), "MY");
        assert_eq!(base32(b"fo"), "MZXQ");
        assert_eq!(base32(b"foo"), "MZXW6");
        assert_eq!(base32(b"foob"), "MZXW6YQ");
        assert_eq!(base32(b"fooba"), "MZXW6YTB");
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
    }

    #[test]
    fn a_secret_is_thirty_two_characters_of_base32() {
        let secret = base32(&random_secret().unwrap());
        assert_eq!(secret.len(), 32);
        assert!(secret
            .chars()
            .all(|c| "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".contains(c)));
    }

    #[test]
    fn the_uri_an_app_scans_is_escaped() {
        assert_eq!(
            otpauth_url("TomOS", "tom", "ABCD2345"),
            "otpauth://totp/TomOS:tom?secret=ABCD2345&issuer=TomOS&algorithm=SHA1&digits=6&period=30"
        );
        // A display name with a space must not break the label.
        assert!(otpauth_url("Tom OS", "a b", "X").contains("/Tom%20OS:a%20b?"));
    }

    #[test]
    fn the_secret_file_is_the_format_the_pam_module_reads() {
        let contents = file_contents("ABCD2345");
        assert_eq!(contents.lines().next(), Some("ABCD2345"));
        assert!(contents.contains("\" TOTP_AUTH"));
        assert!(contents.contains("\" DISALLOW_REUSE"));
        assert!(contents.contains("\" RATE_LIMIT 3 30"));
        // A wide window here would accept stale codes: the module counts it in
        // steps, so 17 would mean four minutes either side.
        assert!(contents.contains("\" WINDOW_SIZE 3"));
        assert!(!contents.contains("WINDOW_SIZE 17"));
    }

    #[test]
    fn the_owner_of_an_account_is_its_uid() {
        let passwd = "root:x:0:0:root:/root:/bin/sh\ntom:x:1000:1000::/home/tom:/bin/sh\n";
        assert_eq!(uid_of(passwd, "tom"), Some(1000));
        assert_eq!(uid_of(passwd, "root"), Some(0));
        assert_eq!(uid_of(passwd, "nobody-here"), None);
        assert_eq!(
            uid_of("broken:x:not-a-number:0::/:/bin/sh\n", "broken"),
            None
        );
    }

    #[test]
    fn only_accounts_with_a_secret_file_are_enrolled() {
        let root = std::env::temp_dir().join(format!("tdm-enrolled-{}", std::process::id()));
        let (alice, bob) = (root.join("alice"), root.join("bob"));
        std::fs::create_dir_all(&alice).unwrap();
        std::fs::create_dir_all(&bob).unwrap();
        std::fs::write(secret_path(&alice), file_contents("ABCD2345")).unwrap();
        let passwd = format!(
            "root:x:0:0:root:/root:/bin/sh\nalice:x:1000:1000::{}:/bin/sh\nbob:x:1001:1001::{}:/bin/sh\nsvc:x:1002:1002:::/bin/sh\n",
            alice.display(),
            bob.display()
        );
        let scan = scan(None, &passwd);
        assert_eq!(
            scan.enrolled,
            [Enrolled {
                name: "alice".to_owned(),
                directory: false
            }]
        );
        // bob's home is readable and holds no secret; root's is 0700, so a
        // scan run as anyone else reports it as unreadable rather than empty.
        assert!(!scan
            .unreadable
            .iter()
            .any(|name| name == "alice" || name == "bob"));
        assert!(!scan.cut_short);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_account_only_nss_knows_is_checked_for_a_secret() {
        // A directory account whose home this machine has made (pam_mkhomedir)
        // and whose secret file is there: it must not be missing from the
        // list just because /etc/passwd does not mention it.
        let root = std::env::temp_dir().join(format!("tdm-nss-{}", std::process::id()));
        let alice = root.join("alice");
        std::fs::create_dir_all(&alice).unwrap();
        std::fs::write(secret_path(&alice), file_contents("ABCD2345")).unwrap();
        let local = "root:x:0:0:root:/root:/bin/sh\n";
        let nss = format!(
            "{local}alice:x:1234567890:1234567890:Alice:{}:/bin/sh\n",
            alice.display()
        );
        assert_eq!(
            scan(Some(&nss), local).enrolled,
            [Enrolled {
                name: "alice".to_owned(),
                directory: true
            }]
        );
        // With NSS unavailable the local file is the fallback, so the same
        // machine reports only what it can see.
        assert!(scan(None, local).enrolled.is_empty());
        assert!(scan(Some("  \n"), local).enrolled.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_home_this_user_cannot_read_is_reported_not_called_empty() {
        // Homes are 0700, so a scan that runs as anyone but its owner cannot
        // look inside: "nothing enrolled" would be a guess there.
        use std::os::unix::fs::PermissionsExt as _;
        let root = std::env::temp_dir().join(format!("tdm-locked-{}", std::process::id()));
        let locked = root.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        let passwd = format!("bob:x:1001:1001::{}:/bin/sh\n", locked.display());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let can_look_inside = std::fs::read_dir(&locked).is_ok();
        let found = scan(None, &passwd);
        // Running as root (the CI containers do) there is nothing hidden.
        if !can_look_inside {
            assert_eq!(found.unreadable, ["bob".to_owned()]);
            assert!(found.enrolled.is_empty());
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(scan(None, "").enrolled.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    const LOCAL: &str = "root:x:0:0:root:/root:/bin/sh\ntom:x:1000:1000:Tom:/home/tom:/bin/sh\n";
    const ALICE_NSS: &str =
        "alice:x:1234567890:1234567890:Alice:/home/example.test/alice:/bin/sh\n";

    #[test]
    fn a_local_account_keeps_its_home_from_passwd() {
        assert_eq!(
            locate("tom", LOCAL, None),
            Account::Local {
                home: PathBuf::from("/home/tom")
            }
        );
        // Being listed by NSS as well (the normal case) changes nothing.
        let nss = format!("{LOCAL}{ALICE_NSS}");
        assert_eq!(
            locate("tom", LOCAL, Some(&nss)),
            Account::Local {
                home: PathBuf::from("/home/tom")
            }
        );
    }

    #[test]
    fn a_directory_account_is_named_as_one() {
        // What an IPA client sees: `getent passwd` knows alice, the local file
        // does not, and her home is not on this disk.
        let nss = format!("{LOCAL}{ALICE_NSS}");
        assert_eq!(locate("alice", LOCAL, Some(&nss)), Account::Directory);
    }

    #[test]
    fn a_directory_account_gets_a_status_line_not_an_error() {
        let text = directory_status("alice");
        assert_eq!(
            text.lines().next(),
            Some("Second factor for alice:    on the directory server (not a local account)")
        );
        assert!(text.contains("ipa otptoken-add --owner=alice"));
        assert!(text.contains("pam_sss"));
    }

    #[test]
    fn an_account_nobody_knows_is_unknown() {
        assert_eq!(locate("carol", LOCAL, Some(LOCAL)), Account::Unknown);
        // No NSS at all: a name that is not in the local file is not a local
        // account, and must not be mistaken for one.
        assert_eq!(locate("alice", LOCAL, None), Account::Unknown);
    }

    #[test]
    fn a_local_account_without_a_home_is_not_a_directory_account() {
        let local = "svc:x:1002:1002:::/bin/sh\n";
        assert_eq!(locate("svc", local, Some(local)), Account::LocalWithoutHome);
    }

    #[test]
    fn the_home_directory_comes_from_passwd() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\ntom:x:1000:1000:Tom:/home/tom:/bin/bash\n";
        assert_eq!(home_dir(passwd, "tom"), Some(PathBuf::from("/home/tom")));
        assert_eq!(home_dir(passwd, "nobody-here"), None);
    }

    #[test]
    fn wiring_is_judged_by_where_the_module_sits() {
        let after = "[terminal]\n-auth optional pam_faildelay.so\n@include common-auth\nauth required pam_google_authenticator.so nullok\n-auth optional pam_gnome_keyring.so\n";
        assert_eq!(pam_wiring(after), PamWiring::AfterPassword);

        let before = "auth required pam_google_authenticator.so nullok\n@include common-auth\n";
        assert_eq!(pam_wiring(before), PamWiring::BeforePassword);

        // Commented out is not wired up.
        let commented = "#auth required pam_google_authenticator.so nullok\n@include common-auth\n";
        assert_eq!(pam_wiring(commented), PamWiring::Missing);

        assert_eq!(pam_wiring(""), PamWiring::Missing);
        assert_eq!(
            pam_wiring("auth required pam_google_authenticator.so nullok\n"),
            PamWiring::NoPasswordLine
        );

        // Fedora/RHEL pull the password in through password-auth.
        let fedora = "auth       substack     password-auth\nauth       required     pam_google_authenticator.so nullok\n";
        assert_eq!(pam_wiring(fedora), PamWiring::AfterPassword);

        // Arch spells it `system-auth`.
        let arch = "auth       required     pam_google_authenticator.so nullok\nauth       include      system-auth\n";
        assert_eq!(pam_wiring(arch), PamWiring::BeforePassword);
    }
}
