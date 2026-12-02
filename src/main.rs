use tdm::config::Config;
use tdm::session::{self, discover_sessions};
use tdm::users::discover_users;
use std::env;
use std::process::ExitCode;

/// Print a line, ignoring a closed pipe.
///
/// Rust ignores `SIGPIPE`, so writing into `tdm check | head` would otherwise
/// panic — and with `panic = "abort"` that aborts the process instead of
/// ending the report quietly.
macro_rules! out {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

/// The greeter user from `/etc/greetd/config.toml` (`user = "_greetd"`).
fn greeter_user(greetd_config: &str) -> Option<String> {
    greetd_config
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.strip_prefix("user"))
        .filter_map(|rest| rest.trim_start().strip_prefix('='))
        .map(|value| value.trim().trim_matches('"').to_owned())
        .find(|user| !user.is_empty())
}

/// Whether the polkit rule lets that user suspend, restart and power off.
fn power_rule_status(rules: &str, user: Option<&str>) -> String {
    if rules.trim().is_empty() {
        return "MISSING (/etc/polkit-1/rules.d/50-tdm-greeter.rules)".to_owned();
    }
    match user {
        Some(user) if rules.contains(&format!("\"{user}\"")) => format!("allows {user}"),
        Some(user) => format!("present, but does not name the greeter user ({user})"),
        None => "present".to_owned(),
    }
}

fn print_help() {
    out!("TomOS Display Manager (tdm) {}", tdm::VERSION);
    out!();
    out!("USAGE:");
    out!("    tdm <COMMAND>");
    out!();
    out!("COMMANDS:");
    out!("    list-sessions    List installed Wayland and X11 desktop sessions");
    out!("    list-users       List accounts shown in the greeter user picker");
    out!("    config           Show the effective greeter configuration");
    out!("    check            Check sessions, greeter config and greetd setup");
    out!("    version          Print version information");
    out!("    help             Show this help");
}

fn run() -> Result<(), String> {
    let command = env::args().nth(1).unwrap_or_else(|| "help".to_owned());
    match command.as_str() {
        "help" | "--help" | "-h" => print_help(),
        "version" | "--version" | "-V" => out!("tdm {}", tdm::VERSION),
        "list-sessions" | "list" => {
            let config = Config::load();
            let (sessions, warnings) = discover_sessions(&config.session_dirs);
            if sessions.is_empty() {
                out!("No desktop sessions found.");
                out!("Looked for wayland-sessions/ and xsessions/ in the XDG data directories.");
                out!("Run 'tdm check' to see which directories were searched.");
            } else {
                out!(
                    "{:<10}  {:<24}  {:<32}  DESKTOP FILE",
                    "TYPE",
                    "SESSION",
                    "COMMAND"
                );
                for session in &sessions {
                    out!(
                        "{:<10}  {:<24}  {:<32}  {}",
                        session.kind.label(),
                        session.name,
                        session.exec,
                        session.file.display()
                    );
                }
                out!();
                out!("{} session(s) found.", sessions.len());
            }
            for warning in warnings {
                eprintln!("warning: {warning}");
            }
        }
        "list-users" | "users" => {
            for user in discover_users() {
                out!("{:<6} {:<16} {}", user.uid, user.name, user.display_name);
            }
        }
        "config" => out!("{:#?}", Config::load()),
        "check" => {
            let config = Config::load();
            for (directory, kind) in session::search_dirs(&config.session_dirs) {
                out!("{:<10} session directory: {}", kind.label(), directory.display());
            }
            let (sessions, warnings) = discover_sessions(&config.session_dirs);
            out!("Valid visible sessions:    {}", sessions.len());
            let greetd = std::fs::read_to_string("/etc/greetd/config.toml").unwrap_or_default();
            // Since 0.2 the command is /usr/bin/tdm-session, which starts cage
            // and keeps the greeter alive; older installs point straight at it.
            let uses_tdm = greetd.contains("tdm-greeter") || greetd.contains("tdm-session");
            out!(
                "greetd uses TDM:           {}",
                if uses_tdm { "yes" } else { "NO (see /etc/greetd/config.toml)" }
            );
            out!(
                "Crash supervisor:          {}",
                if std::path::Path::new("/usr/bin/tdm-session").is_file() {
                    "yes (/usr/bin/tdm-session)"
                } else {
                    "not installed"
                }
            );
            out!(
                "Last greeter crash log:    {}",
                if std::path::Path::new("/var/lib/tdm/greeter.log").is_file() {
                    "/var/lib/tdm/greeter.log"
                } else {
                    "none"
                }
            );
            // The power buttons ask logind, which asks polkit. Both halves are
            // worth reporting: a missing rule looks exactly like a dead button.
            out!(
                "Power commands:            systemctl {}, loginctl {}",
                if std::path::Path::new("/usr/bin/systemctl").is_file() { "yes" } else { "MISSING" },
                if std::path::Path::new("/usr/bin/loginctl").is_file() { "yes" } else { "no" }
            );
            out!(
                "Power buttons:             {}",
                if config.show_power { "shown" } else { "hidden (show_power = false)" }
            );
            let rules = std::fs::read_to_string("/etc/polkit-1/rules.d/50-tdm-greeter.rules")
                .unwrap_or_default();
            out!("Power polkit rule:         {}", power_rule_status(&rules, greeter_user(&greetd).as_deref()));
            let dm = std::fs::read_link("/etc/systemd/system/display-manager.service")
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "not set".to_owned());
            out!("display-manager.service:   {dm}");
            out!("Greeter theme:             {}", config.theme.name());
            out!("Display scale:             {}", config.scale.describe());
            match &config.css {
                Some(path) if path.is_file() => out!("Custom CSS:                {}", path.display()),
                Some(path) => out!("Custom CSS:                MISSING ({})", path.display()),
                None => out!("Custom CSS:                none"),
            }
            if warnings.is_empty() {
                out!("Session metadata check:    no errors found");
            } else {
                out!("Session metadata check:    {} warning(s)", warnings.len());
                for warning in warnings {
                    eprintln!("warning: {warning}");
                }
            }
        }
        other => return Err(format!("unknown command '{other}'. Run 'tdm help'.")),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tdm: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREETD: &str = "[terminal]\nvt = 7\n\n[default_session]\ncommand = \"env GSK_RENDERER=cairo /usr/bin/tdm-session\"\nuser = \"_greetd\"\n";

    #[test]
    fn reads_the_greeter_user_from_greetd_config() {
        assert_eq!(greeter_user(GREETD).as_deref(), Some("_greetd"));
        assert_eq!(greeter_user("user = greeter\n").as_deref(), Some("greeter"));
        assert_eq!(greeter_user("# user = \"nobody\"\n").as_deref(), None);
        assert_eq!(greeter_user("").as_deref(), None);
    }

    #[test]
    fn reports_a_missing_or_mismatched_polkit_rule() {
        assert!(power_rule_status("", Some("_greetd")).starts_with("MISSING"));
        let rule = "if (subject.user == \"_greetd\") { return polkit.Result.YES; }";
        assert_eq!(power_rule_status(rule, Some("_greetd")), "allows _greetd");
        assert!(power_rule_status(rule, Some("greeter")).contains("does not name"));
        assert_eq!(power_rule_status(rule, None), "present");
    }
}
