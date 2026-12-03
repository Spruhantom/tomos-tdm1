//! Suspend, restart and shut down from the login screen.
//!
//! The greeter runs as the greeter user (not root), so a power request goes
//! through logind, which asks polkit for the matching
//! `org.freedesktop.login1.*` action.
//!
//! It used to call `loginctl poweroff`, but `loginctl` in systemd 255 on
//! Debian/Ubuntu (so Zorin and Tom OS) has no power verbs at all: that call
//! fails with "Unknown command verb 'poweroff'." and nothing happens.
//! `systemctl` has always had the verbs and raises exactly the same polkit
//! actions, so it is tried first; `loginctl` stays as a fallback for systems
//! whose loginctl still understands them.
//!
//! The greeter may also be started with a minimal `PATH`, so absolute paths
//! come before the bare names.

use std::process::Command;

/// A power action offered by the login screen's bottom bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Suspend,
    Hibernate,
    Reboot,
    PowerOff,
    /// Restart into the firmware setup screen (UEFI).
    Firmware,
}

impl Action {
    /// The verb both `systemctl` and older `loginctl` use.
    pub fn verb(self) -> &'static str {
        match self {
            Self::Suspend => "suspend",
            Self::Hibernate => "hibernate",
            Self::Reboot => "reboot",
            Self::PowerOff => "poweroff",
            // The firmware screen is a reboot with an extra flag; see `args`.
            Self::Firmware => "reboot",
        }
    }

    /// The arguments that follow the program name.
    fn args(self) -> Vec<String> {
        let mut args = vec!["--no-ask-password".to_owned(), self.verb().to_owned()];
        if self == Self::Firmware {
            args.push("--firmware-setup".to_owned());
        }
        args
    }

    /// The button text, also used in status messages.
    pub fn label(self) -> &'static str {
        match self {
            Self::Suspend => "Suspend",
            Self::Hibernate => "Hibernate",
            Self::Reboot => "Restart",
            Self::PowerOff => "Shut down",
            Self::Firmware => "Reboot to firmware",
        }
    }

    /// The polkit action logind checks for this request.
    pub fn polkit_action(self) -> &'static str {
        match self {
            Self::Suspend => "org.freedesktop.login1.suspend",
            Self::Hibernate => "org.freedesktop.login1.hibernate",
            Self::Reboot => "org.freedesktop.login1.reboot",
            Self::PowerOff => "org.freedesktop.login1.power-off",
            Self::Firmware => "org.freedesktop.login1.reboot",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "suspend" | "sleep" => Some(Self::Suspend),
            "hibernate" | "hibernate-now" => Some(Self::Hibernate),
            "reboot" | "restart" => Some(Self::Reboot),
            "poweroff" | "power-off" | "shutdown" | "shut-down" => Some(Self::PowerOff),
            "firmware" | "firmware-setup" | "bios" | "uefi" => Some(Self::Firmware),
            _ => None,
        }
    }
}

/// The commands to try, in order: `systemctl` by absolute path, then by name,
/// then the same for `loginctl`.
pub fn candidates(action: Action) -> Vec<(String, Vec<String>)> {
    [
        "/usr/bin/systemctl",
        "/bin/systemctl",
        "systemctl",
        "/usr/bin/loginctl",
        "/bin/loginctl",
        "loginctl",
    ]
    .iter()
    .map(|program| ((*program).to_owned(), action.args()))
    .collect()
}

/// What polkit would do with this request right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auth {
    Allowed,
    /// Refused, or would need a password nobody can type at a login screen.
    Denied,
    /// `pkcheck` is missing or could not answer.
    Unknown,
}

impl Auth {
    /// pkcheck exits 0 when authorised, 1 when not, 2 when it would have to
    /// ask (there is no agent on the login screen, so that is a refusal), and
    /// 3 or more for its own errors.
    fn from_pkcheck(code: Option<i32>) -> Self {
        match code {
            Some(0) => Self::Allowed,
            Some(1) | Some(2) => Self::Denied,
            _ => Self::Unknown,
        }
    }
}

/// Ask polkit about this action as the greeter process itself, so the buttons
/// can say "not allowed" before the user presses one. The subject pkcheck sees
/// is the same unix-process logind will present.
pub fn authorization(action: Action) -> Auth {
    let pid = std::process::id().to_string();
    for program in ["/usr/bin/pkcheck", "/bin/pkcheck", "pkcheck"] {
        match Command::new(program)
            .args(["--action-id", action.polkit_action(), "--process", &pid])
            .output()
        {
            Ok(output) => return Auth::from_pkcheck(output.status.code()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Auth::Unknown,
        }
    }
    Auth::Unknown
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub success: bool,
    /// Why it failed, ready to show next to the button and in the journal.
    pub detail: String,
}

/// One line to show the user: the tool's own first error line, plus how it ended.
fn describe_failure(program: &str, code: Option<i32>, stderr: &str) -> String {
    let reason = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no error message");
    match code {
        Some(code) => format!("{reason} ({program} exited with {code})"),
        None => format!("{reason} ({program} was killed)"),
    }
}

/// Ask logind to suspend, restart or power off, and report what happened.
pub fn perform(action: Action) -> Outcome {
    let mut missing = Vec::new();
    for (program, args) in candidates(action) {
        match Command::new(&program).args(&args).output() {
            Ok(output) if output.status.success() => {
                return Outcome {
                    success: true,
                    detail: String::new(),
                };
            }
            Ok(output) => {
                return Outcome {
                    success: false,
                    detail: describe_failure(
                        &program,
                        output.status.code(),
                        &String::from_utf8_lossy(&output.stderr),
                    ),
                };
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => missing.push(program),
            Err(error) => {
                return Outcome {
                    success: false,
                    detail: format!("{program}: {error}"),
                };
            }
        }
    }
    Outcome {
        success: false,
        detail: format!(
            "no systemctl or loginctl could be started (tried {})",
            missing.join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_has_its_verb_and_polkit_action() {
        assert_eq!(Action::PowerOff.verb(), "poweroff");
        assert_eq!(Action::Reboot.verb(), "reboot");
        assert_eq!(Action::Suspend.verb(), "suspend");
        assert_eq!(
            Action::PowerOff.polkit_action(),
            "org.freedesktop.login1.power-off"
        );
        assert_eq!(Action::PowerOff.label(), "Shut down");
    }

    #[test]
    fn systemctl_is_tried_before_loginctl() {
        // loginctl on systemd 255 has no power verbs, so it must never be the
        // first thing the buttons run.
        let candidates = candidates(Action::PowerOff);
        assert_eq!(candidates[0].0, "/usr/bin/systemctl");
        assert_eq!(candidates[0].1, ["--no-ask-password", "poweroff"]);
        let first_loginctl = candidates
            .iter()
            .position(|(p, _)| p.contains("loginctl"))
            .unwrap();
        let last_systemctl = candidates
            .iter()
            .rposition(|(p, _)| p.contains("systemctl"))
            .unwrap();
        assert!(last_systemctl < first_loginctl);
    }

    #[test]
    fn no_candidate_can_prompt_for_a_password() {
        // There is no polkit agent on the login screen: asking would only hang.
        for action in [Action::Suspend, Action::Reboot, Action::PowerOff] {
            for (program, args) in candidates(action) {
                assert_eq!(args[0], "--no-ask-password", "{program} {}", action.label());
                assert_eq!(args[1], action.verb());
            }
        }
    }

    #[test]
    fn failure_reports_the_tools_own_reason() {
        let detail = describe_failure("loginctl", Some(1), "Unknown command verb 'poweroff'.\n");
        assert_eq!(
            detail,
            "Unknown command verb 'poweroff'. (loginctl exited with 1)"
        );
        assert_eq!(
            describe_failure("systemctl", Some(1), "\n  Access denied\n"),
            "Access denied (systemctl exited with 1)"
        );
        assert_eq!(
            describe_failure("systemctl", None, ""),
            "no error message (systemctl was killed)"
        );
    }

    #[test]
    fn reads_polkat_verdicts_from_pkcheck() {
        assert_eq!(Auth::from_pkcheck(Some(0)), Auth::Allowed);
        assert_eq!(Auth::from_pkcheck(Some(1)), Auth::Denied);
        assert_eq!(
            Auth::from_pkcheck(Some(2)),
            Auth::Denied,
            "challenge = nobody can answer"
        );
        assert_eq!(Auth::from_pkcheck(Some(3)), Auth::Unknown);
        assert_eq!(Auth::from_pkcheck(None), Auth::Unknown);
    }

    #[test]
    fn parses_action_names() {
        assert_eq!(Action::from_name("restart"), Some(Action::Reboot));
        assert_eq!(Action::from_name("shutdown"), Some(Action::PowerOff));
        assert_eq!(Action::from_name("hibernate"), Some(Action::Hibernate));
        assert_eq!(Action::from_name("bios"), Some(Action::Firmware));
        assert_eq!(
            Action::Firmware.args(),
            ["--no-ask-password", "reboot", "--firmware-setup"]
        );
        assert_eq!(Action::Hibernate.args(), ["--no-ask-password", "hibernate"]);
    }
}
