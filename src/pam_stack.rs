//! What a PAM service actually reaches.
//!
//! greetd's own file in `/etc/pam.d` usually includes the distribution's shared
//! stack (`@include common-auth` on Debian and Ubuntu, `auth substack
//! password-auth` on Fedora), so the module that decides a directory sign-in is
//! often named in another file. Both are followed here, so `tdm check` can say
//! whether a domain account can sign in at all — the two ways it breaks are
//! invisible from the picker.

use std::path::Path;

/// Where PAM keeps its service files.
pub const BASE: &str = "/etc/pam.d";

/// One module on one line of a service file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// `auth`, `account`, `session` or `password` — the line's type field.
    pub phase: String,
    /// The module the line loads, e.g. `pam_sss.so`.
    pub module: String,
}

/// The lines of `service`, following the files it includes.
pub fn entries(base: &Path, service: &str) -> Vec<Entry> {
    let mut walker = Walker {
        active: Vec::new(),
        entries: Vec::new(),
    };
    walker.walk(base, service, 0);
    walker.entries
}

/// The same for greetd, whose file is `/etc/pam.d/greetd`.
pub fn greetd_entries() -> Vec<Entry> {
    entries(Path::new(BASE), "greetd")
}

struct Walker {
    active: Vec<String>,
    entries: Vec<Entry>,
}

impl Walker {
    fn walk(&mut self, base: &Path, service: &str, depth: usize) {
        // Depth and the active include chain: a stack that includes itself is
        // a configuration mistake, not a reason for `tdm check` to hang.
        if depth > 8 || self.active.iter().any(|active| active == service) {
            return;
        }
        self.active.push(service.to_owned());
        let text = match std::fs::read_to_string(base.join(service)) {
            Ok(text) => text,
            Err(_) => {
                self.active.pop();
                return;
            }
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split_whitespace().collect();
            if let Some(included) = include_target(&fields) {
                let name = included.rsplit('/').next().unwrap_or(included);
                self.walk(base, name, depth + 1);
                continue;
            }
            let Some(module) = fields.iter().find(|field| field.ends_with(".so")) else {
                continue;
            };
            let phase = fields[0].trim_start_matches('-');
            if !matches!(phase, "auth" | "account" | "session" | "password") {
                continue;
            }
            let module = module.rsplit('/').next().unwrap_or(module);
            self.entries.push(Entry {
                phase: phase.to_owned(),
                module: module.to_owned(),
            });
        }
        self.active.pop();
    }
}

/// The service an include line pulls in, if the line is one.
fn include_target<'a>(fields: &[&'a str]) -> Option<&'a str> {
    match fields {
        ["@include", target, ..] => Some(target),
        [_, "include" | "substack", target, ..] => Some(target),
        _ => None,
    }
}

/// The phases `module` runs in, in file order and without repeats.
pub fn phases(entries: &[Entry], module: &str) -> Vec<String> {
    let mut phases: Vec<String> = Vec::new();
    for entry in entries.iter().filter(|entry| entry.module == module) {
        if !phases.contains(&entry.phase) {
            phases.push(entry.phase.clone());
        }
    }
    phases
}

/// `tdm check`'s verdict on `pam_sss`.
///
/// The module has to run in `auth` (the password or the token) and in
/// `account` (the server's answer on whether the account may sign in at all).
/// A stack with only one of the two fails in ways that look like a wrong
/// password, which is the most expensive kind of support call.
pub fn directory_sign_in(entries: &[Entry]) -> String {
    let phases = phases(entries, "pam_sss.so");
    let has = |phase: &str| phases.iter().any(|found| found == phase);
    match phases.len() {
        0 => "no - greetd's PAM stack has no pam_sss (see docs/DIRECTORY-ACCOUNTS.md)".to_owned(),
        _ if has("auth") && has("account") => format!("yes, pam_sss in {}", phases.join(" and ")),
        _ => format!(
            "half wired - pam_sss only in {} (it needs auth and account)",
            phases.join(" and ")
        ),
    }
}

/// `tdm check`'s verdict on whether a first sign-in gets a home directory.
pub fn home_creation(entries: &[Entry]) -> String {
    for module in ["pam_mkhomedir.so", "pam_oddjob_mkhomedir.so"] {
        if phases(entries, module)
            .iter()
            .any(|phase| phase == "session")
        {
            return format!("yes, {module} in session");
        }
    }
    "no - a first sign-in can fail without a home (see docs/DIRECTORY-ACCOUNTS.md)".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(tag: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("tdm-pam-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for (name, text) in files {
            std::fs::write(root.join(name), text).unwrap();
        }
        root
    }

    const GREETD: &str = "[terminal]\n\
        -auth optional pam_faildelay.so delay=2000000\n\
        @include common-auth\n\
        @include common-account\n\
        @include common-session\n";
    const COMMON_AUTH: &str = "auth [success=1 default=ignore] pam_unix.so\n\
        auth sufficient pam_sss.so use_first_pass\n";
    const COMMON_ACCOUNT: &str =
        "account [default=bad success=ok user_unknown=ignore] pam_sss.so\n";
    const COMMON_SESSION: &str =
        "session optional pam_sss.so\nsession optional pam_mkhomedir.so skel=/etc/skel umask=0077\n";

    #[test]
    fn an_included_file_is_part_of_the_stack() {
        // An IPA client's greetd file names no directory module itself: the
        // distribution's common-* files do, and those are what runs.
        let base = fixture(
            "include",
            &[
                ("greetd", GREETD),
                ("common-auth", COMMON_AUTH),
                ("common-account", COMMON_ACCOUNT),
                ("common-session", COMMON_SESSION),
            ],
        );
        let stack = entries(&base, "greetd");
        assert_eq!(phases(&stack, "pam_sss.so"), ["auth", "account", "session"]);
        assert_eq!(
            directory_sign_in(&stack),
            "yes, pam_sss in auth and account and session"
        );
        assert_eq!(home_creation(&stack), "yes, pam_mkhomedir.so in session");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_stack_without_the_directory_module_says_so() {
        let base = fixture(
            "missing",
            &[
                ("greetd", "@include common-auth\n@include common-session\n"),
                ("common-auth", "auth required pam_unix.so\n"),
                ("common-session", "session optional pam_unix.so\n"),
            ],
        );
        let stack = entries(&base, "greetd");
        assert!(stack.iter().any(|entry| entry.module == "pam_unix.so"));
        assert!(directory_sign_in(&stack).starts_with("no - "));
        assert!(home_creation(&stack).starts_with("no - "));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn pam_sss_in_one_phase_only_is_half_wired() {
        // pam_sss in auth alone lets the password through but never asks the
        // server whether the account may sign in.
        let base = fixture(
            "half",
            &[
                ("greetd", "@include common-auth\n"),
                ("common-auth", "auth sufficient pam_sss.so use_first_pass\n"),
            ],
        );
        let stack = entries(&base, "greetd");
        assert!(directory_sign_in(&stack).starts_with("half wired - pam_sss only in auth"));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_oddjob_home_helper_counts_too() {
        let base = fixture(
            "oddjob",
            &[
                ("greetd", "@include common-session\n"),
                (
                    "common-session",
                    "session optional pam_oddjob_mkhomedir.so umask=0077\n",
                ),
            ],
        );
        assert_eq!(
            home_creation(&entries(&base, "greetd")),
            "yes, pam_oddjob_mkhomedir.so in session"
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_stack_that_includes_itself_terminates() {
        let base = fixture(
            "cycle",
            &[("greetd", "@include loop\n"), ("loop", "@include greetd\n")],
        );
        assert!(entries(&base, "greetd").is_empty());
        // A missing service file is an empty stack, not a panic.
        assert!(entries(&base, "no-such-service").is_empty());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_shared_include_is_traversed_each_time_it_appears() {
        // PAM include directives execute the referenced stack each time.
        // A global visited set would incorrectly suppress the second run.
        let base = fixture(
            "shared",
            &[
                ("greetd", "@include common-auth\\n@include common-auth\\n"),
                ("common-auth", "auth required pam_sss.so\\n"),
            ],
        );
        let stack = entries(&base, "greetd");
        assert_eq!(
            stack
                .iter()
                .filter(|entry| entry.module == "pam_sss.so")
                .count(),
            2
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_module_given_by_path_is_still_recognised() {
        let base = fixture(
            "path",
            &[(
                "greetd",
                "auth required /lib/x86_64-linux-gnu/security/pam_google_authenticator.so nullok\n",
            )],
        );
        let stack = entries(&base, "greetd");
        assert_eq!(
            stack,
            [Entry {
                phase: "auth".to_owned(),
                module: "pam_google_authenticator.so".to_owned()
            }]
        );
        std::fs::remove_dir_all(&base).unwrap();
    }
}
