use std::env;
use std::process::ExitCode;
use tdm::config::Config;
use tdm::pam_stack;
use tdm::power;
use tdm::session::{self, discover_sessions};
use tdm::twofa;
use tdm::users::{discover_users, Directory, Lookup};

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

/// Rewrite a greetd `config.toml` so the session command goes through the
/// supervisor. `None` means there is nothing to change (already migrated, or
/// greetd does not run TDM at all).
fn migrate_greetd(contents: &str) -> Option<String> {
    if contents.contains("tdm-session") || !contents.contains("tdm-greeter") {
        return None;
    }
    let mut out = String::new();
    let mut changed = false;
    for line in contents.lines() {
        let trimmed = line.trim_start();
        if !changed && trimmed.starts_with("command") && line.contains("tdm-greeter") {
            if let (Some(start), Some(end)) = (line.find('"'), line.rfind('"')) {
                if end > start {
                    let value = &line[start + 1..end];
                    // Keep the environment and renderer settings that came
                    // before `cage`, drop the cage invocation and the greeter.
                    let mut words: Vec<&str> = value.split_whitespace().collect();
                    if let Some(index) = words.iter().position(|word| *word == "cage") {
                        words.truncate(index);
                    }
                    if words
                        .last()
                        .is_some_and(|word| word.ends_with("tdm-greeter"))
                    {
                        words.pop();
                    }
                    let mut new_value = words.join(" ");
                    if !new_value.is_empty() {
                        new_value.push(' ');
                    }
                    new_value.push_str("/usr/bin/tdm-session");
                    let indent = &line[..line.len() - trimmed.len()];
                    out.push_str(&format!(
                        "{indent}command = \"{new_value}\"{}\n",
                        &line[end + 1..]
                    ));
                    changed = true;
                    continue;
                }
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    if !changed {
        return None;
    }
    if !contents.ends_with('\n') {
        out.pop();
    }
    Some(out)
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

/// The screen reader the supervisor starts when `accessibility = true`.
///
/// It looks in `PATH` as well as the usual places, because `tdm-session`
/// starts Orca with `command -v orca`: reporting "none installed" here while
/// the supervisor does start one would be a lie.
fn screen_reader() -> Option<String> {
    ["/usr/bin/orca", "/usr/local/bin/orca"]
        .into_iter()
        .find(|path| std::path::Path::new(path).is_file())
        .map(str::to_owned)
        .or_else(|| command_path("orca"))
}

/// The first line of a file, e.g. `/proc/version`.
fn first_line(path: &str) -> String {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.lines().next().map(|line| line.trim().to_owned()))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// An executable on `PATH`.
fn command_path(name: &str) -> Option<String> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
        .map(|candidate| candidate.display().to_string())
}

/// The last `lines` lines of a file, or a note that it is not there.
fn tail(path: &str, lines: usize) -> String {
    match std::fs::read_to_string(path) {
        Ok(contents) => {
            let all: Vec<&str> = contents.lines().collect();
            all[all.len().saturating_sub(lines)..].join("\n")
        }
        Err(_) => "(not present)".to_owned(),
    }
}

/// `tdm doctor`: the facts a bug report needs, in one text blob. Nothing secret
/// is included — the greeter config holds settings, the crash log holds GTK
/// and greeter output, and no password is ever written anywhere.
fn doctor_report() -> String {
    use std::fmt::Write as _;
    let config = Config::load();
    let greetd_path = "/etc/greetd/config.toml";
    let greetd = std::fs::read_to_string(greetd_path).unwrap_or_default();
    let mut report = String::new();
    let _ = writeln!(
        report,
        "TomOS Display Manager {} - diagnostics",
        tdm::VERSION
    );
    let _ = writeln!(report, "kernel:        {}", first_line("/proc/version"));
    let _ = writeln!(
        report,
        "greetd:        {}",
        if greetd.contains("tdm-session") {
            "tdm-session (supervised)"
        } else if greetd.contains("tdm-greeter") {
            "tdm-greeter directly - run 'tdm migrate'"
        } else if greetd.is_empty() {
            "no /etc/greetd/config.toml"
        } else {
            "not TDM"
        }
    );
    for tool in ["cage", "dbus-run-session", "startx", "pkcheck", "systemctl"] {
        let _ = writeln!(
            report,
            "{:<14} {}",
            format!("{tool}:"),
            command_path(tool).unwrap_or_else(|| "not found".to_owned())
        );
    }
    let (sessions, warnings) = discover_sessions(&config.session_dirs);
    let _ = writeln!(
        report,
        "sessions:      {} ({})",
        sessions.len(),
        warnings.len()
    );
    let _ = writeln!(report, "theme:         {:?}", config.theme);
    let _ = writeln!(
        report,
        "keyboard:      {}",
        if config.keyboard_layout.is_empty() {
            "system default"
        } else {
            &config.keyboard_layout
        }
    );
    let _ = writeln!(
        report,
        "output:        {}",
        if config.output.is_empty() {
            "cage default"
        } else {
            &config.output
        }
    );
    let _ = writeln!(report, "blank_after:   {}", config.blank_after);
    let _ = writeln!(report, "accessibility: {}", config.accessibility);
    let _ = writeln!(report, "stuck_retry:   {}", config.stuck_retry);
    let _ = writeln!(
        report,
        "screen reader: {}",
        screen_reader().as_deref().unwrap_or("none installed")
    );
    for action in [
        power::Action::Suspend,
        power::Action::Reboot,
        power::Action::PowerOff,
    ] {
        let _ = writeln!(
            report,
            "polkit {:<45} {:?}",
            action.polkit_action(),
            power::authorization(action)
        );
    }
    let _ = writeln!(
        report,
        "\n--- {greetd_path} ---\n{}",
        if greetd.is_empty() {
            "(not present)".to_owned()
        } else {
            greetd
        }
    );
    let _ = writeln!(
        report,
        "\n--- /etc/tdm/greeter.conf ---\n{}",
        std::fs::read_to_string("/etc/tdm/greeter.conf")
            .unwrap_or_else(|_| "(not present)".to_owned())
    );
    for path in [
        "/var/lib/tdm/greeter.log",
        "/var/lib/tdm/greeter.log.previous",
    ] {
        let _ = writeln!(
            report,
            "\n--- {path} (last 40 lines) ---\n{}",
            tail(path, 40)
        );
    }
    let _ = writeln!(
        report,
        "\nNo passwords or tokens are in this report: greeter.conf is settings only and the crash log is greeter output."
    );
    report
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
    out!("    migrate          Point greetd at the crash supervisor (needs sudo)");
    out!("    2fa <action>     Authenticator-app second factor: enable | disable | status [user]");
    out!("    power <action>   suspend | hibernate | reboot | poweroff | firmware");
    out!("    doctor           Print a bug-report bundle (settings, logs, verdicts)");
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
            // Where each account comes from is part of what the picker will
            // offer: a directory account cannot be enrolled here.
            for user in discover_users() {
                out!(
                    "{:<6} {:<16} {}{}",
                    user.uid,
                    user.name,
                    user.display_name,
                    user.origin.note()
                );
            }
        }
        "config" => out!("{:#?}", Config::load()),
        "migrate" => {
            let path = "/etc/greetd/config.toml";
            let contents = std::fs::read_to_string(path)
                .map_err(|error| format!("cannot read {path}: {error} (run with sudo)"))?;
            match migrate_greetd(&contents) {
                None => out!("greetd already starts /usr/bin/tdm-session; nothing to do."),
                Some(updated) => {
                    let backup = format!("{path}.before-tdm-migrate");
                    std::fs::copy(path, &backup).map_err(|error| {
                        format!("cannot back up {path}: {error} (run with sudo)")
                    })?;
                    std::fs::write(path, &updated)
                        .map_err(|error| format!("cannot write {path}: {error} (run with sudo)"))?;
                    out!("greetd now starts /usr/bin/tdm-session (the crash supervisor).");
                    out!("previous config saved as {backup}");
                    out!("take effect at the next login screen; see 'tdm check'");
                }
            }
        }
        "2fa" | "two-factor" => twofa_command()?,
        "power" => {
            let name = env::args().nth(2).unwrap_or_default();
            let action = power::Action::from_name(&name).ok_or_else(|| {
                format!(
                    "unknown action '{name}': try suspend, hibernate, reboot, poweroff or firmware"
                )
            })?;
            let outcome = power::perform(action);
            if !outcome.success {
                return Err(outcome.detail);
            }
            out!("{} requested.", action.label());
        }
        "doctor" => out!("{}", doctor_report()),
        "check" => {
            let config = Config::load();
            for (directory, kind) in session::search_dirs(&config.session_dirs) {
                out!(
                    "{:<10} session directory: {}",
                    kind.label(),
                    directory.display()
                );
            }
            let (sessions, warnings) = discover_sessions(&config.session_dirs);
            out!("Valid visible sessions:    {}", sessions.len());
            let greetd = std::fs::read_to_string("/etc/greetd/config.toml").unwrap_or_default();
            // Since 0.2 the command is /usr/bin/tdm-session, which starts cage
            // and keeps the greeter alive; older installs point straight at it.
            let uses_tdm = greetd.contains("tdm-greeter") || greetd.contains("tdm-session");
            let supervised = greetd.contains("tdm-session");
            out!(
                "greetd command:            {}",
                if supervised {
                    "tdm-session (crash supervisor active)"
                } else if uses_tdm {
                    "direct tdm-greeter - run 'sudo tdm migrate'"
                } else {
                    "NO (see /etc/greetd/config.toml)"
                }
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
                "Accessibility:             {}",
                if config.accessibility {
                    "on (the at-spi bridge is enabled)"
                } else {
                    "off (set accessibility = true to enable)"
                }
            );
            out!(
                "Screen blanking:           {}",
                if config.blank_after == 0 {
                    "off".to_owned()
                } else {
                    format!(
                        "after {}s (black overlay; the backlight stays on)",
                        config.blank_after
                    )
                }
            );
            out!(
                "Stuck-sign-in recovery:    {}",
                if config.stuck_retry {
                    "on (returns to the login screen)"
                } else {
                    "off (stuck_retry = true to enable)"
                }
            );
            out!(
                "Keyboard layout:           {}",
                if config.keyboard_layout.is_empty() {
                    "system default".to_owned()
                } else {
                    config.keyboard_layout.clone()
                }
            );
            out!(
                "Login screen output:       {}",
                if config.output.is_empty() {
                    "cage default (last)".to_owned()
                } else {
                    config.output.clone()
                }
            );
            // Where the names in the picker come from: a directory only lists
            // its accounts when it is told to, so say which case this is.
            let domain = Directory::state();
            out!("Account domain:            {}", domain.describe());
            if domain.configured() {
                // Directory sign-in is PAM's business, and the two ways it
                // breaks are invisible from the picker and from greetd: a
                // stack that never asks the directory, and a first sign-in
                // with nowhere to put a home directory.
                let stack = pam_stack::greetd_entries();
                out!(
                    "Directory sign-in:         {}",
                    pam_stack::directory_sign_in(&stack)
                );
                out!(
                    "Home creation:             {}",
                    pam_stack::home_creation(&stack)
                );
            }
            // PAM asks for the code, so the greeter cannot show this state:
            // what matters is whether the module and the stack agree.
            // Accounts come from NSS, so a directory account is looked at
            // like any other; and their second factor is the server's, which
            // "nothing enrolled" would wrongly invite the admin to fix here.
            let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
            let nss = tdm::users::nss_lookup();
            let scan = twofa::scan(nss.text(), &passwd);
            out!(
                "Second factor:             {}",
                second_factor_text(&scan, &domain, matches!(nss, Lookup::TimedOut))
            );
            out!(
                "Second-factor module:      {}",
                match twofa::module_path() {
                    Some(found) => found.display().to_string(),
                    None => format!("{} not installed", twofa::MODULE),
                }
            );
            out!(
                "Code prompt at log-in:     {}",
                wiring_text(twofa::pam_wiring(
                    &std::fs::read_to_string(twofa::PAM_SERVICE).unwrap_or_default()
                ))
            );
            out!(
                "Screen reader:             {}",
                match screen_reader() {
                    Some(path) => format!("{path} (started with accessibility = true)"),
                    None => "none installed (orca is not installed)".to_owned(),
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
                if std::path::Path::new("/usr/bin/systemctl").is_file() {
                    "yes"
                } else {
                    "MISSING"
                },
                if std::path::Path::new("/usr/bin/loginctl").is_file() {
                    "yes"
                } else {
                    "no"
                }
            );
            out!(
                "Power buttons:             {}",
                if config.show_power {
                    "shown"
                } else {
                    "hidden (show_power = false)"
                }
            );
            let rules = std::fs::read_to_string("/etc/polkit-1/rules.d/50-tdm-greeter.rules")
                .unwrap_or_default();
            out!(
                "Power polkit rule:         {}",
                power_rule_status(&rules, greeter_user(&greetd).as_deref())
            );
            let dm = std::fs::read_link("/etc/systemd/system/display-manager.service")
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "not set".to_owned());
            out!("display-manager.service:   {dm}");
            out!("Greeter theme:             {}", config.theme.name());
            out!("Display scale:             {}", config.scale.describe());
            match &config.css {
                Some(path) if path.is_file() => {
                    out!("Custom CSS:                {}", path.display())
                }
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

/// `tdm 2fa`: enroll, remove or inspect the authenticator-app second factor.
fn twofa_command() -> Result<(), String> {
    let action = env::args().nth(2).unwrap_or_else(|| "status".to_owned());
    let user = env::args()
        .nth(3)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| {
            env::var("SUDO_USER")
                .ok()
                .filter(|name| !name.is_empty() && name != "root")
                .or_else(|| env::var("USER").ok().filter(|name| !name.is_empty()))
                .unwrap_or_else(|| "root".to_owned())
        });
    if !tdm::users::is_valid_username(&user) {
        return Err(format!("'{user}' is not a valid user name"));
    }
    let passwd = std::fs::read_to_string("/etc/passwd")
        .map_err(|error| format!("cannot read /etc/passwd: {error}"))?;
    let account = twofa::locate(&user, &passwd, tdm::users::nss_passwd().as_deref());
    // A directory account has no local file to look at: its token is on the
    // server, which is a fact to report rather than something to refuse.
    if action == "status" {
        if let twofa::Account::Directory = account {
            out!("{}", twofa::directory_status(&user));
            return Ok(());
        }
    }
    let home = match account {
        twofa::Account::Local { home } => home,
        twofa::Account::LocalWithoutHome => {
            return Err(format!("no home directory for '{user}' in /etc/passwd"))
        }
        twofa::Account::Directory => {
            return Err(format!(
                "'{user}' is a directory account (SSSD/LDAP), not a local one, so there is\n\
                 nothing to enroll here: its home directory and its second factor belong to\n\
                 the server. With FreeIPA, add a token there instead:\n\
                 \n\
                 ipa otptoken-add --owner={user} --type=totp --qrcode\n\
                 \n\
                 pam_sss then asks for the code at sign-in. See docs/DIRECTORY-ACCOUNTS.md."
            ))
        }
        twofa::Account::Unknown => {
            return Err(format!(
                "no account named '{user}': it is not in /etc/passwd and NSS does not know it"
            ))
        }
    };
    let path = twofa::secret_path(&home);
    let wiring = match std::fs::read_to_string(twofa::PAM_SERVICE) {
        Ok(contents) => twofa::pam_wiring(&contents),
        Err(_) => twofa::PamWiring::NoService,
    };

    match action.as_str() {
        "enable" => {
            if twofa::module_path().is_none() {
                return Err(format!(
                    "{} is not installed, so a code could never be checked.\n\
                     Install it first (Debian/Ubuntu: libpam-google-authenticator,\n\
                     Fedora/RHEL: google-authenticator, or your distribution's equivalent)\n\
                     and run this again.",
                    twofa::MODULE
                ));
            }
            if path.exists() {
                return Err(format!(
                    "{} already exists: run 'tdm 2fa disable {user}' first to replace the secret",
                    path.display()
                ));
            }
            let secret = twofa::base32(&twofa::random_secret()?);
            write_secret_file(&path, &secret, &user)?;
            out!("Second factor enrolled for {user}.");
            out!("secret file: {}", path.display());
            out!();
            out!("Add it to your authenticator app (Google Authenticator, Aegis, 1Password, ...):");
            out!();
            out!("    {}", twofa::otpauth_url(twofa::ISSUER, &user, &secret));
            out!();
            out!("or type the key by hand: {secret}   (6 digits, 30 seconds)");
            print_pam_help(wiring, &user);
        }
        "disable" => {
            if !path.is_file() {
                return Err(format!(
                    "no second factor is enrolled for {user} ({})",
                    path.display()
                ));
            }
            std::fs::remove_file(&path)
                .map_err(|error| format!("cannot remove {}: {error}", path.display()))?;
            out!("Second factor removed for {user}.");
            out!("Sign-in no longer asks for a code; the app entry can be deleted.");
        }
        "status" => {
            out!(
                "Second factor for {user}:    {}",
                if path.is_file() {
                    format!("enrolled ({})", path.display())
                } else {
                    "not enrolled ('tdm 2fa enable')".to_owned()
                }
            );
            out!(
                "PAM module:                {}",
                match twofa::module_path() {
                    Some(found) => found.display().to_string(),
                    None => format!("{} not installed", twofa::MODULE),
                }
            );
            out!("Asked at the login screen: {}", wiring_text(wiring));
        }
        other => {
            return Err(format!(
                "unknown 2fa action '{other}': try enable, disable or status"
            ))
        }
    }
    Ok(())
}

/// Write the secret where the PAM module reads it, readable by its owner only.
fn write_secret_file(path: &std::path::Path, secret: &str, user: &str) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    std::fs::write(path, twofa::file_contents(secret))
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("cannot restrict {}: {error}", path.display()))?;
    // pam_google_authenticator refuses a secret file that belongs to somebody
    // else, and it runs as the account it authenticates, so the file has to
    // belong to that account. Enrolling another user (sudo tdm 2fa enable
    // alice, or plain root) writes it as root; hand it over. Run as the user
    // themselves, the owner is already right and nothing happens here.
    let owner = std::fs::metadata(path).map(|meta| meta.uid()).ok();
    let wanted = std::fs::read_to_string("/etc/passwd")
        .ok()
        .and_then(|passwd| twofa::uid_of(&passwd, user));
    if let (Some(owner), Some(wanted)) = (owner, wanted) {
        if owner != wanted {
            let handed_over = std::process::Command::new("chown")
                .arg(format!("{user}:"))
                .arg(path)
                .status()
                .map(|status| status.success())
                .unwrap_or(false);
            if !handed_over {
                eprintln!(
                    "warning: {} belongs to uid {owner}, not {user}; run 'sudo chown {user}: {}'",
                    path.display(),
                    path.display()
                );
            }
        }
    }
    Ok(())
}

/// The `Second factor:` line of `tdm check`.
///
/// Each account is named with where it comes from, because that decides what
/// can be done about it here; and a scan that could not look inside a home, or
/// that ran out of time, says so instead of reporting a firm zero.
fn second_factor_text(scan: &twofa::Scan, domain: &Directory, lookup_timed_out: bool) -> String {
    let mut text = match (scan.enrolled.is_empty(), domain.configured()) {
        (false, _) => {
            let names: Vec<String> = scan
                .enrolled
                .iter()
                .map(|account| {
                    if account.directory {
                        format!("{} (directory)", account.name)
                    } else {
                        account.name.clone()
                    }
                })
                .collect();
            format!("{} account(s): {}", names.len(), names.join(", "))
        }
        (true, true) if scan.unreadable.is_empty() => {
            "none local; directory accounts use their server token".to_owned()
        }
        (true, true) => "none visible; directory accounts use their server token".to_owned(),
        (true, false) if scan.unreadable.is_empty() => {
            "no account enrolled ('tdm 2fa enable')".to_owned()
        }
        (true, false) => "none visible to this user".to_owned(),
    };
    if !scan.unreadable.is_empty() {
        text.push_str(&format!(
            "; {} home(s) not readable by this user (run 'sudo tdm check')",
            scan.unreadable.len()
        ));
    }
    if scan.cut_short {
        text.push_str("; some home directories did not answer");
    }
    if lookup_timed_out {
        text.push_str("; the account lookup timed out");
    }
    text
}

/// One line for the second factor's state, shared by `2fa status` and `check`.
fn wiring_text(wiring: twofa::PamWiring) -> String {
    match wiring {
        twofa::PamWiring::AfterPassword => "yes, after the password".to_owned(),
        twofa::PamWiring::BeforePassword => {
            "yes, but before the password - move it below @include common-auth".to_owned()
        }
        twofa::PamWiring::NoPasswordLine => {
            "yes, but nothing in the stack asks for a password".to_owned()
        }
        twofa::PamWiring::Missing => "no - see 'tdm 2fa enable'".to_owned(),
        twofa::PamWiring::NoService => format!("no {} file on this system", twofa::PAM_SERVICE),
    }
}

/// Say what still has to change in the PAM stack, if anything.
fn print_pam_help(wiring: twofa::PamWiring, user: &str) {
    out!();
    if wiring == twofa::PamWiring::AfterPassword {
        out!("The login screen already asks for a code after the password; nothing else to do.");
    } else {
        if wiring == twofa::PamWiring::BeforePassword {
            out!(
                "warning: {} currently sits above the password prompt.",
                twofa::MODULE
            );
            out!("Move it below the '@include common-auth' line, or the password field's");
            out!("contents would be answered to the code prompt.");
            out!();
        }
        out!(
            "The login screen does not ask for a code yet. Add this line to {}:",
            twofa::PAM_SERVICE
        );
        out!();
        out!("    {}", twofa::pam_snippet());
        out!();
        out!("Place it after '@include common-auth' so the password is asked first.");
    }
    out!();
    out!("'nullok' lets every other account keep signing in with a password;",);
    out!("{user} is the one who is asked for a code.");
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
    fn the_secret_file_is_private_and_readable_by_the_module() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("tdm-2fa-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(tdm::twofa::SECRET_FILE);
        write_secret_file(&path, "ABCD2345", "tdm-test-no-such-account").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the secret must not be world-readable");
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.starts_with("ABCD2345\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_the_greeter_user_from_greetd_config() {
        assert_eq!(greeter_user(GREETD).as_deref(), Some("_greetd"));
        assert_eq!(greeter_user("user = greeter\n").as_deref(), Some("greeter"));
        assert_eq!(greeter_user("# user = \"nobody\"\n").as_deref(), None);
        assert_eq!(greeter_user("").as_deref(), None);
    }

    #[test]
    fn migrates_a_direct_greeter_command() {
        let old = "[default_session]\ncommand = \"env GDK_DEBUG=no-portals NO_AT_BRIDGE=1 GSK_RENDERER=cairo cage -s -m last -- /usr/bin/tdm-greeter\"\nuser = \"_greetd\"\n";
        let new = migrate_greetd(old).expect("the direct command should migrate");
        assert_eq!(
            new,
            "[default_session]\ncommand = \"env GDK_DEBUG=no-portals NO_AT_BRIDGE=1 GSK_RENDERER=cairo /usr/bin/tdm-session\"\nuser = \"_greetd\"\n"
        );
        assert_eq!(
            migrate_greetd(&new),
            None,
            "migrating twice must do nothing"
        );
    }

    #[test]
    fn migrates_bare_and_env_only_commands() {
        assert_eq!(
            migrate_greetd("command = \"cage -s -m last -- /usr/bin/tdm-greeter\"\n").unwrap(),
            "command = \"/usr/bin/tdm-session\"\n"
        );
        assert_eq!(
            migrate_greetd("command = \"env GSK_RENDERER=cairo tdm-greeter\"\n").unwrap(),
            "command = \"env GSK_RENDERER=cairo /usr/bin/tdm-session\"\n"
        );
    }

    #[test]
    fn leaves_other_greeters_alone() {
        assert_eq!(migrate_greetd("command = \"gtkgreet\"\n"), None);
        assert_eq!(migrate_greetd(""), None);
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
