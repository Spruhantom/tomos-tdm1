//! tdm-greeter — the TomOS Display Manager login screen (GTK4, run by greetd
//! inside the `cage` kiosk compositor).

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use tdm::config::{Config, Theme};
use tdm::greetd::{self, Event, LoginRequest, Reply};
use tdm::i18n::t;
use tdm::power::{self, Action};
use tdm::session::{self, Session};
use tdm::state::{self, State};
use tdm::users::{self, User};

// ──────────────────────── Login-path timings ────────────────────────

static TIMING_START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// With `TDM_TIMINGS=1`, note one step of the login path on stderr: the
/// supervisor keeps that in `greeter.log`, beside its own `timing` lines, so
/// "signing in feels slow" is answered with numbers instead of guesses.
fn timing(label: &str) {
    if std::env::var_os("TDM_TIMINGS").is_none() {
        return;
    }
    let start = TIMING_START.get_or_init(Instant::now);
    eprintln!(
        "tdm-greeter: timing {label} {}ms",
        start.elapsed().as_millis()
    );
}

// ───────────────────────────── Theme ─────────────────────────────

struct Palette {
    bg: &'static str,
    card: &'static str,
    fg: &'static str,
    muted: &'static str,
    accent: &'static str,  // Tom OS pink
    accent2: &'static str, // cyan
    accent3: &'static str, // purple
    warn: &'static str,
    error: &'static str,
    card_alpha: &'static str,
    glow: bool,
}

const NEON: Palette = Palette {
    bg: "#0a0a12",
    card: "#14141f",
    fg: "#e8e8f0",
    muted: "#8a8aa0",
    accent: "#ff2d96",
    accent2: "#00f0ff",
    accent3: "#c74cff",
    warn: "#ffe14d",
    error: "#ff2d78",
    card_alpha: "0.80",
    glow: true,
};
const DARK: Palette = Palette {
    bg: "#101318",
    card: "#191f28",
    fg: "#e8f5ff",
    muted: "#8da3b8",
    accent: "#37d9ff",
    accent2: "#37d9ff",
    accent3: "#2785a4",
    warn: "#ffc66d",
    error: "#ff6b6b",
    card_alpha: "0.92",
    glow: false,
};
const LIGHT: Palette = Palette {
    bg: "#f5f7fa",
    card: "#ffffff",
    fg: "#17212b",
    muted: "#40566a",
    accent: "#c2006a",
    accent2: "#006b88",
    accent3: "#6a2a9a",
    warn: "#714500",
    error: "#b00030",
    card_alpha: "0.94",
    glow: false,
};
const HIGH_CONTRAST: Palette = Palette {
    bg: "#000000",
    card: "#000000",
    fg: "#ffffff",
    muted: "#ffffff",
    accent: "#ffff00",
    accent2: "#00ffff",
    accent3: "#ffffff",
    warn: "#ffff00",
    error: "#ff8080",
    card_alpha: "1.0",
    glow: false,
};

const CSS_TEMPLATE: &str = r#"
window.tdm { background-color: @BG@; color: @FG@;
  font-family: "JetBrainsMono Nerd Font", "JetBrains Mono", "TDM Icons", "DejaVu Sans Mono", monospace; }
.tdm-scrim { background-image: linear-gradient(180deg, alpha(@BG@,0.70), alpha(@BG@,0.10) 30%, alpha(@BG@,0.10) 70%, alpha(@BG@,0.80)); }
.tdm-bar { padding: 16px 28px; }
.tdm-brand { color: @ACCENT@; font-weight: 900; letter-spacing: 4px; font-size: 15px; text-shadow: @GLOW_ACCENT@; }
.tdm-host { color: @MUTED@; font-size: 13px; }
.tdm-clock { color: @ACCENT2@; font-size: 26px; font-weight: 900; text-shadow: @GLOW_ACCENT2@; }
.tdm-date { color: @FG@; font-size: 13px; }
.tdm-card { background-color: alpha(@CARD@,@CARD_ALPHA@); border: 2px solid alpha(@ACCENT@,0.80);
  border-radius: 20px; padding: 30px 38px 26px 38px; box-shadow: @CARD_SHADOW@; }
.tdm-title { color: @ACCENT@; font-size: 36px; font-weight: 900; letter-spacing: 8px; text-shadow: @GLOW_ACCENT@; }
.tdm-subtitle { color: @ACCENT2@; font-size: 14px; letter-spacing: 3px; text-shadow: @GLOW_ACCENT2@; }
.tdm-label { color: @ACCENT3@; font-size: 11px; font-weight: 900; letter-spacing: 3px; }
.tdm-card entry, .tdm-card dropdown > button {
  background-image: none; background-color: alpha(@BG@,0.90); color: @FG@;
  border: 1px solid alpha(@ACCENT@,0.50); border-radius: 10px; padding: 6px 12px; min-height: 30px;
  box-shadow: none; caret-color: @ACCENT2@; }
.tdm-card entry:focus-within, .tdm-card dropdown > button:focus, .tdm-card dropdown > button:hover {
  border-color: @ACCENT2@; box-shadow: @FOCUS_SHADOW@; }
.tdm-card entry > text > placeholder { color: alpha(@MUTED@,0.85); }
popover > contents, popover > arrow { background-color: @CARD@; border: 1px solid @ACCENT@; color: @FG@; }
popover listview > row:selected, popover row:hover { background-color: alpha(@ACCENT@,0.30); }
button.tdm-signin { background-image: linear-gradient(90deg, @ACCENT@, @ACCENT3@ 55%, @ACCENT2@);
  color: @BG@; font-weight: 900; letter-spacing: 4px; font-size: 14px; border: none; border-radius: 10px;
  padding: 10px; min-height: 26px; box-shadow: @SIGNIN_SHADOW@; text-shadow: none; }
button.tdm-signin:hover { box-shadow: @SIGNIN_HOVER@; }
button.tdm-signin:disabled { background-image: none; background-color: alpha(@MUTED@,0.35); color: @FG@; box-shadow: none; }
button.tdm-ghost { background-image: none; background-color: transparent; color: @MUTED@; border: 1px solid alpha(@MUTED@,0.5);
  border-radius: 10px; padding: 8px 14px; box-shadow: none; }
button.tdm-ghost:hover { color: @FG@; border-color: @FG@; }
button.tdm-power { background-image: none; background-color: alpha(@CARD@,0.75); color: @FG@;
  border: 1px solid alpha(@ACCENT3@,0.60); border-radius: 999px; padding: 6px 18px; font-weight: 700; box-shadow: none; }
button.tdm-power:hover { color: @WARN@; border-color: @WARN@; box-shadow: @POWER_HOVER@; }
.tdm-status { color: @FG@; font-size: 12px; }
.tdm-status.error { color: @ERROR@; font-weight: 800; }
.tdm-status.busy { color: @ACCENT2@; }
.tdm-caps { color: @WARN@; font-size: 12px; font-weight: 900; }
.tdm-hint { color: @MUTED@; font-size: 12px; letter-spacing: 1px; }
.tdm-footer { color: @MUTED@; font-size: 11px; letter-spacing: 2px; }
.tdm-blank { background-color: #000000; }
.tdm-blank-hint { color: #35353f; font-size: 13px; letter-spacing: 4px; }
*:focus-visible { outline: 2px solid @ACCENT2@; outline-offset: 2px; }
"#;

fn palette(theme: Theme) -> &'static Palette {
    match theme {
        Theme::Neon => &NEON,
        Theme::Dark => &DARK,
        Theme::Light => &LIGHT,
        Theme::HighContrast => &HIGH_CONTRAST,
    }
}

fn build_css(theme: Theme, scale: f64) -> String {
    let p = palette(theme);
    let glow = |c: &str, r: u8| {
        if p.glow {
            format!("0 0 {r}px alpha({c},0.85)")
        } else {
            "none".to_owned()
        }
    };
    let (card_shadow, focus, signin, signin_hover, power_hover) = if p.glow {
        (
            format!("0 0 26px alpha({a},0.45), 0 0 70px alpha({b},0.18), inset 0 0 0 1px alpha({b},0.25)", a = p.accent, b = p.accent2),
            format!("0 0 10px alpha({},0.60)", p.accent2),
            format!("0 0 16px alpha({},0.60)", p.accent),
            format!("0 0 26px alpha({},0.85)", p.accent2),
            format!("0 0 12px alpha({},0.60)", p.warn),
        )
    } else {
        let n = || "none".to_owned();
        (n(), format!("0 0 0 2px {}", p.accent2), n(), n(), n())
    };
    let css = CSS_TEMPLATE
        .replace("@GLOW_ACCENT@", &glow(p.accent, 12))
        .replace("@GLOW_ACCENT2@", &glow(p.accent2, 10))
        .replace("@CARD_SHADOW@", &card_shadow)
        .replace("@FOCUS_SHADOW@", &focus)
        .replace("@SIGNIN_SHADOW@", &signin)
        .replace("@SIGNIN_HOVER@", &signin_hover)
        .replace("@POWER_HOVER@", &power_hover)
        .replace("@CARD_ALPHA@", p.card_alpha)
        .replace("@BG@", p.bg)
        .replace("@CARD@", p.card)
        .replace("@FG@", p.fg)
        .replace("@MUTED@", p.muted)
        .replace("@ACCENT@", p.accent)
        .replace("@ACCENT2@", p.accent2)
        .replace("@ACCENT3@", p.accent3)
        .replace("@WARN@", p.warn)
        .replace("@ERROR@", p.error);
    // Every px length in the theme grows with the scale factor, so the whole
    // login screen stays proportional on a HiDPI screen or with large text.
    tdm::style::scale_css(&css, scale)
}

// ───────────────────────────── Helpers ─────────────────────────────

const DEFAULT_BACKGROUNDS: &[&str] = &[
    "/usr/share/backgrounds/tomos/wallpaper-eclipse.png",
    "/usr/share/backgrounds/tomos/wallpaper-eclipse-1080.png",
    "/usr/share/backgrounds/tomos/wallpaper.png",
];
const DEFAULT_LOGOS: &[&str] = &[
    "/usr/share/tdm/logo.png",
    "/usr/share/icons/hicolor/256x256/apps/tomos.png",
];

fn first_existing(configured: &Option<PathBuf>, defaults: &[&str]) -> Option<PathBuf> {
    configured
        .iter()
        .cloned()
        .chain(defaults.iter().map(PathBuf::from))
        .find(|p| p.is_file())
}

const ICON_FONT: &str = "/usr/share/fonts/tdm/TDMIcons.otf";

/// How serious a pre-flight finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Finding {
    level: Level,
    message: String,
}

fn finding(level: Level, message: impl Into<String>) -> Finding {
    Finding {
        level,
        message: message.into(),
    }
}

/// Everything `--check` verifies before TDM is made the login screen.
///
/// Only problems that would leave the machine without a usable login screen
/// are `Fail`; cosmetic ones (a missing wallpaper, no icon font) are `Warn`, so
/// an untidy but working setup still installs.
fn preflight(
    config: &Config,
    config_path: &Path,
    config_explicit: bool,
    sessions: usize,
    icon_font: &Path,
) -> Vec<Finding> {
    let mut findings = Vec::new();

    match (config_path.is_file(), config_explicit) {
        (true, _) => findings.push(finding(
            Level::Ok,
            format!("settings: {}", config_path.display()),
        )),
        (false, true) => findings.push(finding(
            Level::Fail,
            format!(
                "TDM_CONFIG points at a settings file that does not exist: {}",
                config_path.display()
            ),
        )),
        (false, false) => findings.push(finding(
            Level::Warn,
            format!(
                "no settings file at {}; built-in defaults are used",
                config_path.display()
            ),
        )),
    }

    // A custom stylesheet that is not there is the classic reason a login
    // screen looks wrong after a reinstall; refuse to switch to TDM until it is
    // fixed, since the whole point is not to hand the machine a broken screen.
    match &config.css {
        Some(path) if path.is_file() => {
            findings.push(finding(
                Level::Ok,
                format!("custom CSS: {}", path.display()),
            ));
        }
        Some(path) => findings.push(finding(
            Level::Fail,
            format!("custom CSS not found: {}", path.display()),
        )),
        None => findings.push(finding(Level::Ok, "custom CSS: none")),
    }

    for (kind, path) in [("background", &config.background), ("logo", &config.logo)] {
        if let Some(path) = path {
            if path.is_file() {
                findings.push(finding(Level::Ok, format!("{kind}: {}", path.display())));
            } else {
                findings.push(finding(
                    Level::Warn,
                    format!(
                        "{kind} not found, the bundled one is used: {}",
                        path.display()
                    ),
                ));
            }
        }
    }

    if sessions == 0 {
        findings.push(finding(
            Level::Fail,
            "no desktop sessions found; nobody could log in from this screen",
        ));
    } else {
        findings.push(finding(
            Level::Ok,
            format!("{sessions} desktop session(s) found"),
        ));
    }

    if icon_font.is_file() {
        findings.push(finding(
            Level::Ok,
            format!("icon font: {}", icon_font.display()),
        ));
    } else {
        findings.push(finding(
            Level::Warn,
            format!(
                "icon font missing ({}); icons fall back to your system font",
                icon_font.display()
            ),
        ));
    }

    findings
}

/// `tdm-greeter --check`: validate the setup without opening a window, so the
/// installer can refuse to switch login screens onto a broken configuration.
fn check_mode() -> glib::ExitCode {
    let explicit = std::env::var_os("TDM_CONFIG");
    let path = explicit
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(tdm::config::DEFAULT_PATH));
    let config = Config::load();
    let (sessions, warnings) = session::discover_sessions(&config.session_dirs);
    let mut findings = preflight(
        &config,
        &path,
        explicit.is_some(),
        sessions.len(),
        Path::new(ICON_FONT),
    );
    findings.extend(state_findings(
        &State::path(),
        state_account().as_ref(),
        effective_uid(),
    ));

    print_line(&format!(
        "tdm-greeter {} — checking the login screen",
        tdm::VERSION
    ));
    let mut failures = 0;
    for item in &findings {
        let level = match item.level {
            Level::Ok => "ok  ",
            Level::Warn => "warn",
            Level::Fail => "FAIL",
        };
        if item.level == Level::Fail {
            failures += 1;
        }
        print_line(&format!("{level}  {}", item.message));
    }
    for warning in &warnings {
        print_line(&format!("warn  session: {warning}"));
    }

    if failures == 0 {
        print_line("No blocking problems found.");
        glib::ExitCode::SUCCESS
    } else {
        print_line(&format!(
            "{failures} blocking problem(s): this setup would not give you a usable login screen."
        ));
        glib::ExitCode::FAILURE
    }
}

// ──────────────── Can the greeter write its own state? ────────────────

/// A local account, as far as the state-directory check cares.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Account {
    name: String,
    uid: u32,
    gid: u32,
}

/// The `user` line in greetd's config: the account greetd starts the greeter as.
///
/// greetd's file is TOML, but the single assignment wanted here does not justify
/// a parser; read it the way `install.sh` does.
fn greetd_user(contents: &str) -> Option<String> {
    for line in contents.lines() {
        let Some(rest) = line.trim().strip_prefix("user") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let name = rest.trim().trim_matches(['"', '\'']);
        let valid = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
        if valid {
            return Some(name.to_owned());
        }
    }
    None
}

/// Scan `/etc/passwd` for the first account `wanted` accepts.
fn passwd(wanted: impl Fn(&str, u32, u32) -> bool) -> Option<Account> {
    let text = std::fs::read_to_string("/etc/passwd").ok()?;
    for line in text.lines() {
        let mut fields = line.split(':');
        let (Some(name), Some(_password), Some(uid), Some(gid)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (Ok(uid), Ok(gid)) = (uid.parse::<u32>(), gid.parse::<u32>()) else {
            continue;
        };
        if wanted(name, uid, gid) {
            return Some(Account {
                name: name.to_owned(),
                uid,
                gid,
            });
        }
    }
    None
}

fn local_account(name: &str) -> Option<Account> {
    passwd(|candidate, _, _| candidate == name)
}

fn account_for_uid(uid: u32) -> Option<Account> {
    passwd(|_, candidate, _| candidate == uid)
}

/// The account greetd starts the greeter as, found the way `install.sh` does.
fn greeter_account() -> Option<Account> {
    let configured = std::fs::read_to_string("/etc/greetd/config.toml")
        .ok()
        .and_then(|text| greetd_user(&text))
        .and_then(|name| local_account(&name));
    if configured.is_some() {
        return configured;
    }
    ["_greetd", "greeter", "greetd"]
        .iter()
        .find_map(|name| local_account(name))
}

/// The uid this process actually runs as.
fn effective_uid() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("Uid:"))?;
    line.split_whitespace().nth(2)?.parse().ok()
}

/// The account that has to be able to write the state directory.
///
/// Normally greetd's greeter user. An explicit `TDM_STATE` is a local run
/// (`TDM_STATE=/tmp/state tdm-greeter --check`), where the greeter is whoever
/// started it, so that process's own account is the one to prove.
fn state_account() -> Option<Account> {
    if std::env::var_os("TDM_STATE").is_none() {
        return greeter_account();
    }
    effective_uid().and_then(account_for_uid)
}

/// Create and remove a file in `dir`, as this process is now.
fn write_probe(dir: &Path) -> Result<(), String> {
    let path = dir.join(format!(".tdm-check.{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let attempt = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|file| file.sync_all());
    let _ = std::fs::remove_file(&path);
    attempt.map_err(|error| error.to_string())
}

/// The same probe for `runuser` to run as the greeter itself.
const RUNUSER_PROBE: &str =
    "t=\"$1/.tdm-check.$$\"; umask 077; : >\"$t\" || exit 1; rm -f \"$t\" || exit 1";

/// Try the write as `account` through `runuser`.
///
/// A root `--check` (the installer's) must not test the directory with root's own
/// permissions: root can write anywhere, which would pass the very setup this is
/// meant to catch. `Err` means the probe could not be run at all, not that the
/// directory is unwritable.
fn probe_as(account: &Account, dir: &Path) -> Result<Result<(), String>, String> {
    let output = Command::new("runuser")
        .args([
            "-u",
            &account.name,
            "--",
            "/bin/sh",
            "-c",
            RUNUSER_PROBE,
            "sh",
        ])
        .arg(dir)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(Ok(()));
    }
    let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if reason.starts_with("runuser:") {
        return Err(reason);
    }
    Ok(Err(if reason.is_empty() {
        match output.status.code() {
            Some(code) => format!("exit status {code}"),
            None => "it was killed".to_owned(),
        }
    } else {
        reason
    }))
}

/// Whether `--check` may bless a login screen whose greeter cannot write its own
/// state.
///
/// The marker that tells the supervisor a sign-in was accepted sits in the same
/// directory as the remembered user, so a directory the greeter cannot write costs
/// every sign-in its timing and loses the remembered user.
fn state_findings(state_path: &Path, account: Option<&Account>, euid: Option<u32>) -> Vec<Finding> {
    let dir = state_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("/var/lib/tdm"));
    let shown = dir.display();
    let Some(account) = account else {
        return vec![finding(
            Level::Warn,
            format!("could not tell which account runs the greeter, so {shown} was not checked"),
        )];
    };
    if !dir.is_dir() {
        return vec![finding(
            Level::Fail,
            format!(
                "no state directory {shown}: the greeter could not remember the last sign-in or mark one as accepted — run install.sh, or: systemd-tmpfiles --create /etc/tmpfiles.d/tdm.conf"
            ),
        )];
    }

    let writable = format!(
        "state directory: {shown}, writable by {} (state file and sign-in marker)",
        account.name
    );
    let refused = |reason: &str| {
        vec![finding(
            Level::Fail,
            format!(
                "{} cannot write {shown}: {reason}; sign-ins would not be marked and the remembered user would be lost — give {} a writable {shown}: run install.sh again, or chown {}: {shown}",
                account.name, account.name, account.name
            ),
        )]
    };

    if euid == Some(account.uid) {
        return match write_probe(dir) {
            Ok(()) => vec![finding(Level::Ok, writable)],
            Err(reason) => refused(&reason),
        };
    }
    if euid == Some(0) {
        match probe_as(account, dir) {
            Ok(Ok(())) => return vec![finding(Level::Ok, writable)],
            Ok(Err(reason)) => return refused(&reason),
            // No usable runuser: fall back to what ownership and mode promise.
            Err(_) => {}
        }
    }
    ownership_finding(dir, account)
}

/// What ownership and mode promise the greeter, for the runs that cannot try the
/// write itself (an unprivileged `--check`).
fn ownership_finding(dir: &Path, account: &Account) -> Vec<Finding> {
    let shown = dir.display();
    let Ok(meta) = std::fs::metadata(dir) else {
        return vec![finding(
            Level::Warn,
            format!("cannot read {shown}, so it was not checked"),
        )];
    };
    let mode = meta.permissions().mode() & 0o777;
    if permits(mode, meta.uid(), meta.gid(), account) {
        return vec![finding(
            Level::Ok,
            format!(
                "state directory: {shown}, owned by {} (mode {mode:04o}); the write itself was not tried — run --check as root to try it",
                account.name
            ),
        )];
    }
    vec![finding(
        Level::Fail,
        format!(
            "state directory {shown} is not writable by {} (owned by uid {}, mode {mode:04o}); sign-ins would not be marked and the remembered user would be lost — run install.sh again, or: chown {}: {shown} && chmod 750 {shown}",
            account.name,
            meta.uid(),
            account.name
        ),
    )]
}

/// Whether a directory with `mode`, owned by `uid:gid`, lets `account` write.
///
/// Only the primary group counts: these are system accounts, and one with a
/// supplementary group is not something `--check` can see without asking NSS.
fn permits(mode: u32, uid: u32, gid: u32, account: &Account) -> bool {
    if uid == account.uid {
        mode & 0o200 != 0
    } else if gid == account.gid {
        mode & 0o020 != 0
    } else {
        mode & 0o002 != 0
    }
}

/// `--safe-mode` (or `TDM_SAFE_MODE=1`): start with built-in defaults, ignoring
/// `/etc/tdm/greeter.conf`. The session supervisor uses this after repeated
/// crashes, so a broken setting cannot cost you the login screen.
fn safe_mode_requested(args: &[String]) -> bool {
    args.iter().any(|a| a == "--safe-mode") || std::env::var_os("TDM_SAFE_MODE").is_some()
}

/// The monitor's own scale factor, used by `scale = auto` (HiDPI laptops).
fn display_scale() -> f64 {
    gdk::Display::default()
        .and_then(|display| display.monitors().item(0))
        .and_then(|object| object.downcast::<gdk::Monitor>().ok())
        .map(|monitor| f64::from(monitor.scale_factor()))
        .unwrap_or(1.0)
}

/// Save the remembered sign-in, reporting a failure on stderr.
fn save_state(state: &State) {
    if let Err(error) = state.save_to(&State::path()) {
        eprintln!("tdm-greeter: could not save state: {error}");
    }
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|h| h.trim().to_owned())
        .unwrap_or_else(|_| "tomos".to_owned())
}

fn now(format: &str) -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|d| d.format(format).ok())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class(class);
    l
}

fn field_label(text: &str, widget: &impl IsA<gtk::Widget>) -> gtk::Label {
    let l = gtk::Label::with_mnemonic(text);
    l.add_css_class("tdm-label");
    l.set_halign(gtk::Align::Start);
    l.set_mnemonic_widget(Some(widget));
    l
}

fn set_status(status: &gtk::Label, text: &str, kind: &str) {
    for class in ["error", "busy"] {
        status.remove_css_class(class);
    }
    if !kind.is_empty() {
        status.add_css_class(kind);
    }
    status.set_text(text);
    // `TDM_TRACE_UI=1` mirrors what the label says on stderr, so the test on a
    // virtual screen can assert the exact wording without reading pixels.
    if std::env::var_os("TDM_TRACE_UI").is_some() {
        eprintln!("tdm-greeter: status: {text}");
    }
}

/// How one account reads in the picker.
fn user_label(user: &User) -> String {
    if user.display_name == user.name {
        format!("\u{f007}  {}", user.name)
    } else {
        format!("\u{f007}  {} ({})", user.display_name, user.name)
    }
}

/// The picker's last row: a name the list does not show can be typed instead.
const OTHER_USER: &str = "\u{f234}  Other user…";

/// Add the accounts the directory reported to a picker that is already drawn.
///
/// The local accounts are the rows above "Other user…", so the new ones go
/// where that row was and it moves back to the end: every index the rest of the
/// screen holds (`Ui::users`, the remembered selection) keeps its meaning.
fn add_directory_users(ui: &Ui, model: &gtk::StringList, arrived: &[User]) {
    if arrived.is_empty() {
        return;
    }
    let other = model.n_items().saturating_sub(1);
    let other_was_selected = ui.user_dropdown.selected() == other;
    model.splice(other, 1, &[]);
    let labels: Vec<String> = arrived.iter().map(user_label).collect();
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    model.splice(other, 0, &refs);
    model.append(OTHER_USER);
    ui.users.borrow_mut().extend_from_slice(arrived);
    if other_was_selected {
        ui.user_dropdown.set_selected(model.n_items() - 1);
    }
    timing("directory accounts added to the picker");
}

/// Whether a key press is the Ctrl+Alt+Delete the screen tells people about:
/// it puts the picker on "Other user…", so any account can be typed in.
fn other_user_shortcut(key: gdk::Key, modifiers: gdk::ModifierType) -> bool {
    key == gdk::Key::Delete
        && modifiers.contains(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK)
}

/// The account a sign-in would use: a typed name wins over the picker, because
/// typing one is the deliberate act. A directory account that is not listed is
/// reached exactly this way.
fn chosen_username(show_users: bool, picked: Option<&User>, typed: &str) -> String {
    let typed = typed.trim();
    if show_users && !typed.is_empty() {
        return typed.to_owned();
    }
    match picked {
        Some(user) if show_users => user.name.clone(),
        _ => typed.to_owned(),
    }
}

// ───────────────────────────── UI ─────────────────────────────

struct Ui {
    user_dropdown: gtk::DropDown,
    username: gtk::Entry,
    password: gtk::PasswordEntry,
    extra_label: gtk::Label,
    /// Answers extra PAM prompts: hidden for secrets, readable otherwise.
    extra: gtk::Entry,
    extra_box: gtk::Box,
    session_dropdown: gtk::DropDown,
    signin: gtk::Button,
    cancel: gtk::Button,
    status: gtk::Label,
    /// The rows above "Other user…", in the picker's order. A `RefCell` because
    /// accounts only the directory knows are added after the screen is up.
    users: RefCell<Vec<User>>,
    sessions: Vec<Session>,
    config: Config,
    busy: Cell<bool>,
    awaiting_extra: Cell<bool>,
    reply_tx: RefCell<Option<Sender<Reply>>>,
    event_tx: Sender<Event>,
    pending: RefCell<Option<(String, String)>>, // (user, session name) for the state file
    /// Power buttons, with whether polkit allows their action.
    power_buttons: Vec<PowerButton>,
    /// The "this desktop is taking too long" timer, while one is running.
    watchdog: RefCell<Option<glib::SourceId>>,
}

impl Ui {
    fn selected_username(&self) -> String {
        let idx = self.user_dropdown.selected() as usize;
        let users = self.users.borrow();
        chosen_username(
            self.config.show_users,
            users.get(idx),
            &self.username.text(),
        )
    }

    /// Put the picker on "Other user…" and focus the name, so Ctrl+Alt+Delete
    /// leads straight to typing any account. With no list there is nothing to
    /// leave: the name field is already the only way in.
    fn use_other_user(&self) {
        let other = self.users.borrow().len() as u32;
        if self.config.show_users && other > 0 {
            self.user_dropdown.set_selected(other);
        }
        self.username.grab_focus();
    }

    fn other_user_selected(&self) -> bool {
        let users = self.users.borrow();
        !self.config.show_users
            || users.is_empty()
            || self.user_dropdown.selected() as usize >= users.len()
    }

    fn set_busy(&self, busy: bool) {
        // Power buttons are traced after every change, so a test can see them
        // freeze while a sign-in is in flight.
        self.busy.set(busy);
        self.user_dropdown.set_sensitive(!busy);
        self.username.set_sensitive(!busy);
        self.password.set_sensitive(!busy);
        self.session_dropdown
            .set_sensitive(!busy && !self.sessions.is_empty());
        self.cancel.set_visible(busy);
        self.signin
            .set_sensitive(!busy && !self.sessions.is_empty());
        self.signin.set_label(if busy {
            t("SIGNING IN…")
        } else {
            t("SIGN IN")
        });
        // Suspend/restart/shut down must not fire while PAM is mid-conversation.
        for power in &self.power_buttons {
            power.button.set_sensitive(!busy && power.allowed);
        }
        trace_power_buttons(&self.power_buttons);
        if !busy {
            self.awaiting_extra.set(false);
            self.extra_box.set_visible(false);
            *self.reply_tx.borrow_mut() = None;
        }
    }

    fn submit(self: &Rc<Self>) {
        if self.awaiting_extra.get() {
            let answer = self.extra.text().to_string();
            self.extra.set_text("");
            if let Some(tx) = self.reply_tx.borrow().as_ref() {
                let _ = tx.send(Reply::Answer(answer));
            }
            self.awaiting_extra.set(false);
            self.signin.set_sensitive(false);
            set_status(&self.status, "Checking…", "busy");
            return;
        }
        if self.busy.get() {
            return;
        }
        let username = self.selected_username();
        if !users::is_valid_username(&username) {
            set_status(&self.status, "Enter a valid username.", "error");
            self.username.grab_focus();
            return;
        }
        let Some(session) = self
            .sessions
            .get(self.session_dropdown.selected() as usize)
            .cloned()
        else {
            set_status(&self.status, "No desktop session is installed.", "error");
            return;
        };
        let socket = match std::env::var("GREETD_SOCK") {
            Ok(s) => s,
            Err(_) => {
                set_status(
                    &self.status,
                    "GREETD_SOCK is not set — TDM must be started by greetd.",
                    "error",
                );
                return;
            }
        };
        // The desktop starts in the layout the password was typed in.
        let mut env = session.environment();
        env.extend(self.config.xkb_environment());
        let request = LoginRequest {
            username: username.clone(),
            password: self.password.text().to_string(),
            command: session.launch_command(),
            env,
        };
        self.password.set_text("");
        *self.pending.borrow_mut() = Some((username, session.name.clone()));
        let (reply_tx, reply_rx) = mpsc::channel();
        *self.reply_tx.borrow_mut() = Some(reply_tx);
        self.set_busy(true);
        set_status(&self.status, t("Signing in…"), "busy");
        let events = self.event_tx.clone();
        thread::spawn(move || greetd::login(&socket, request, &events, &reply_rx));
        timing("password sent to greetd");
    }

    fn cancel_login(&self) {
        if let Some(tx) = self.reply_tx.borrow().as_ref() {
            let _ = tx.send(Reply::Cancel);
            set_status(&self.status, "Cancelling…", "busy");
        }
    }

    fn clear_watchdog(&self) {
        if let Some(id) = self.watchdog.borrow_mut().take() {
            id.remove();
        }
    }

    /// Apply a change to the remembered sign-in, if remembering is on.
    fn update_state(&self, change: impl FnOnce(&mut State)) {
        if !self.config.remember {
            return;
        }
        let mut state = State::load_from(&State::path());
        change(&mut state);
        save_state(&state);
    }

    fn handle(self: &Rc<Self>, event: Event, app: &gtk::Application) -> bool {
        match event {
            Event::Prompt { message, secret } => {
                self.extra_label
                    .set_text(&message.trim().trim_end_matches(':').to_uppercase());
                // A prompt PAM wants echoed (a username re-entry, some second
                // factors) must stay readable; only real secrets are hidden.
                self.extra.set_visibility(!secret);
                self.extra_box.set_visible(true);
                self.awaiting_extra.set(true);
                self.signin.set_sensitive(true);
                self.signin.set_label("CONTINUE");
                set_status(&self.status, &message, "busy");
                // The field was only just made visible: GTK cannot focus a
                // widget that is not mapped yet, so focusing it here would be a
                // no-op and the typed code would land in the password field.
                let weak = Rc::downgrade(self);
                glib::idle_add_local_once(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.extra.grab_focus();
                    }
                });
            }
            Event::Info(message) => set_status(&self.status, &message, "busy"),
            Event::Starting => {
                timing("greetd accepted the password");
                // greetd accepted the password and is starting the desktop.
                // Record the attempt, so that a greeter start instead of a
                // desktop can be reported as a failure next time.
                let attempt = self.pending.borrow().clone();
                if let Some((user, session)) = attempt {
                    self.update_state(|state| state.begin_attempt(&user, &session));
                }
                set_status(&self.status, t("Starting your desktop…"), "busy");
                // A desktop that hangs instead of exiting would otherwise leave
                // this message up for ever; say so after a while.
                self.clear_watchdog();
                let weak = Rc::downgrade(self);
                let app = app.clone();
                let id = glib::timeout_add_seconds_local_once(START_WATCHDOG_SECONDS, move || {
                    if let Some(ui) = weak.upgrade() {
                        *ui.watchdog.borrow_mut() = None;
                        if ui.busy.get() {
                            set_status(
                                &ui.status,
                                t("The desktop is taking unusually long to start. Press Ctrl+Alt+F2 for a text console, or keep waiting."),
                                "error",
                            );
                            // greetd only starts a session once the greeter has
                            // exited, and restarts a greeter that exits early,
                            // so quitting returns to a fresh login screen.
                            if ui.config.stuck_retry {
                                let weak = Rc::downgrade(&ui);
                                let app = app.clone();
                                glib::timeout_add_seconds_local_once(
                                    RETRY_AFTER_STUCK_SECONDS,
                                    move || {
                                        if let Some(ui) = weak.upgrade() {
                                            if ui.busy.get() {
                                                set_status(
                                                    &ui.status,
                                                    "Returning to the login screen…",
                                                    "busy",
                                                );
                                                app.quit();
                                            }
                                        }
                                    },
                                );
                            }
                        }
                    }
                });
                *self.watchdog.borrow_mut() = Some(id);
            }
            Event::Started => {
                timing("greetd started the desktop");
                self.clear_watchdog();
                // greetd has accepted the sign-in and is starting the desktop.
                // Leave the marker the crash supervisor reads, so it stands
                // down instead of starting another greeter on a seat greetd
                // has already taken.
                // Without this marker the crash supervisor reads the exit as
                // a crash and starts another greeter on a seat greetd has
                // taken, so a write that fails has to be visible.
                if let Err(error) = state::mark_signed_in(&State::path()) {
                    eprintln!("tdm-greeter: cannot leave the sign-in marker: {error}");
                }
                set_status(
                    &self.status,
                    "Welcome to Tom OS — starting your desktop…",
                    "busy",
                );
                self.update_state(State::confirm);
                app.quit();
                return false;
            }
            Event::AuthFailed(message) => {
                self.clear_watchdog();
                self.set_busy(false);
                set_status(&self.status, &message, "error");
                self.password.grab_focus();
            }
            Event::Failed(message) => {
                self.clear_watchdog();
                self.set_busy(false);
                set_status(&self.status, &message, "error");
            }
            Event::Cancelled => {
                self.clear_watchdog();
                self.set_busy(false);
                set_status(&self.status, t("Sign-in cancelled."), "");
                self.password.grab_focus();
            }
        }
        true
    }
}

/// How long a sign-in may sit in `Starting` before the screen says it is stuck.
const START_WATCHDOG_SECONDS: u32 = 45;
/// How long the stuck notice stays up before returning to the login screen
/// (`stuck_retry = true`). greetd restarts the greeter once it exits, so this
/// is a retry rather than a dead end.
const RETRY_AFTER_STUCK_SECONDS: u32 = 10;

/// A power button, its polkit verdict and the action behind it.
struct PowerButton {
    button: gtk::Button,
    allowed: bool,
    action: Action,
}

/// With `TDM_TRACE_UI=1`, echo each power button's real state: the virtual
/// screen test checks "disabled, and the tooltip says why" and "frozen while a
/// sign-in is in flight" on the widgets themselves, not on pixels.
fn trace_note(note: &gtk::Label) {
    if std::env::var_os("TDM_TRACE_UI").is_some() {
        eprintln!("tdm-greeter: power note: {}", note.text());
    }
}

fn trace_power_buttons(buttons: &[PowerButton]) {
    if std::env::var_os("TDM_TRACE_UI").is_none() {
        return;
    }
    for power in buttons {
        let tooltip = power.button.tooltip_text().unwrap_or_default();
        eprintln!(
            "tdm-greeter: power: {} ({}) sensitive={} tooltip={}",
            power.action.label(),
            power.action.polkit_action(),
            power.button.is_sensitive(),
            if tooltip.is_empty() {
                "-"
            } else {
                tooltip.as_str()
            },
        );
    }
}

fn power_button(
    icon: &str,
    action: Action,
    question: &'static str,
    window: &gtk::ApplicationWindow,
    status: &gtk::Label,
    note: &gtk::Label,
) -> gtk::Button {
    let button = gtk::Button::with_label(&format!("{icon}  {}", action.label()));
    button.add_css_class("tdm-power");
    button.set_tooltip_text(Some(question));
    let window = window.clone();
    let status = status.clone();
    let note = note.clone();
    button.connect_clicked(move |_| {
        let dialog = gtk::AlertDialog::builder()
            .modal(true)
            .message(question)
            .buttons(["Cancel", "Continue"])
            .cancel_button(0)
            .default_button(1)
            .build();
        let status = status.clone();
        let note = note.clone();
        dialog.choose(Some(&window), None::<&gio::Cancellable>, move |result| {
            if result != Ok(1) {
                return;
            }
            // Report next to the buttons, not only in the card: a refused
            // request used to look like a dead button.
            let outcome = power::perform(action);
            if outcome.success {
                set_status(&status, &format!("{} requested…", action.label()), "busy");
                note.set_text(&format!("{} requested.", action.label()));
                note.remove_css_class("error");
            } else {
                eprintln!("tdm-greeter: {} failed: {}", action.label(), outcome.detail);
                set_status(
                    &status,
                    &format!("{} failed: {}", action.label(), outcome.detail),
                    "error",
                );
                note.set_text(&format!("{} failed: {}", action.label(), outcome.detail));
                note.add_css_class("error");
            }
        });
    });
    button
}

fn build(app: &gtk::Application, safe: bool) {
    // Safe mode ignores the settings file: the supervisor only gets here after
    // the greeter crashed repeatedly, and those settings are the likely cause.
    let config = if safe {
        Config::default()
    } else {
        Config::load()
    };
    let scale = config.scale.resolve(display_scale());
    let mut state = if config.remember {
        State::load_from(&State::path())
    } else {
        State::default()
    };
    // An attempt still in the file means greetd came back to us instead of
    // starting a desktop: the last sign-in did not start. When remembering is
    // off `state` is empty, so nothing is reported or written.
    let failed = state.take_failed();
    if failed.is_some() {
        save_state(&state);
    }

    let provider = gtk::CssProvider::new();
    provider.load_from_string(&build_css(config.theme, scale));
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_USER,
        );
        gtk::Settings::for_display(&display)
            .set_gtk_application_prefer_dark_theme(config.theme != Theme::Light);
        // Optional user CSS (css = /etc/tdm/style.css), loaded after the theme so it wins.
        if let Some(path) = config.css.as_ref().filter(|p| p.is_file()) {
            let custom = gtk::CssProvider::new();
            custom.connect_parsing_error(|_, section, error| {
                eprintln!("tdm-greeter: custom CSS {}: {}", section.to_str(), error);
            });
            custom.load_from_path(path);
            gtk::style_context_add_provider_for_display(
                &display,
                &custom,
                gtk::STYLE_PROVIDER_PRIORITY_USER + 1,
            );
        } else if let Some(path) = &config.css {
            eprintln!("tdm-greeter: custom CSS not found: {}", path.display());
        }
    }

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Tom OS — Sign in")
        .default_width(1280)
        .default_height(800)
        .build();
    window.add_css_class("tdm");

    // Background wallpaper + scrim
    let overlay = gtk::Overlay::new();
    if let Some(bg) = first_existing(&config.background, DEFAULT_BACKGROUNDS) {
        let picture = gtk::Picture::for_filename(&bg);
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_can_shrink(true);
        overlay.set_child(Some(&picture));
    }
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_css_class("tdm-scrim");
    root.set_hexpand(true);
    root.set_vexpand(true);
    overlay.add_overlay(&root);

    // Top bar
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    top.add_css_class("tdm-bar");
    let brand = label(&format!("\u{f0e7}  {}", config.brand), "tdm-brand");
    brand.set_visible(!config.brand.is_empty());
    let host = label(&format!("@ {}", hostname()), "tdm-host");
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let clock_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let clock = label(&now(&config.clock_format), "tdm-clock");
    clock.set_halign(gtk::Align::End);
    let date = label(&now(&config.date_format), "tdm-date");
    date.set_halign(gtk::Align::End);
    clock_box.append(&clock);
    clock_box.append(&date);
    top.append(&brand);
    top.append(&host);
    top.append(&spacer);
    top.append(&clock_box);
    root.append(&top);

    // Centre card
    let centre = gtk::Box::new(gtk::Orientation::Vertical, 0);
    centre.set_vexpand(true);
    centre.set_valign(gtk::Align::Center);
    centre.set_halign(gtk::Align::Center);
    let card = gtk::Box::new(gtk::Orientation::Vertical, 10);
    card.add_css_class("tdm-card");
    card.set_width_request(tdm::style::scaled_px(420.0, scale));

    if let Some(logo) = first_existing(&config.logo, DEFAULT_LOGOS) {
        let image = gtk::Image::from_file(&logo);
        image.set_pixel_size(tdm::style::scaled_px(112.0, scale));
        image.set_margin_bottom(4);
        card.append(&image);
    }
    let title = label(&config.title, "tdm-title");
    card.append(&title);
    if !config.subtitle.is_empty() {
        let subtitle = label(&config.subtitle, "tdm-subtitle");
        subtitle.set_margin_bottom(10);
        card.append(&subtitle);
    }

    // User picker. The local file alone is drawn here: asking the directory
    // first would hold the whole screen for as long as `getent` may take
    // (users::LOOKUP_TIMEOUT), and the accounts it adds are filled in below
    // once its answer arrives.
    let local_passwd = users::local_passwd();
    let users_list = if config.show_users {
        users::parse_passwd(&local_passwd)
    } else {
        Vec::new()
    };
    timing("local accounts listed");
    let mut user_labels: Vec<String> = users_list.iter().map(user_label).collect();
    user_labels.push(OTHER_USER.to_owned());
    let refs: Vec<&str> = user_labels.iter().map(String::as_str).collect();
    let user_model = gtk::StringList::new(&refs);
    let user_dropdown = gtk::DropDown::builder().model(&user_model).build();
    let username = gtk::Entry::builder()
        .placeholder_text("username")
        .hexpand(true)
        .build();
    username.set_input_purpose(gtk::InputPurpose::FreeForm);

    let remembered_user = failed
        .as_ref()
        .map(|(user, _)| user.clone())
        .or_else(|| state.last_user.clone())
        .or_else(|| config.default_user.clone());
    if let Some(i) = remembered_user
        .as_deref()
        .and_then(|n| users_list.iter().position(|u| u.name == n))
    {
        user_dropdown.set_selected(i as u32);
    } else if let Some(name) = &remembered_user {
        user_dropdown.set_selected(users_list.len() as u32);
        username.set_text(name);
    }
    // A machine whose accounts are all the directory's has no local list yet.
    // Keep the picker there, so the answer that arrives a moment later has
    // somewhere to go instead of leaving only the typed-name field.
    let show_picker =
        config.show_users && (!users_list.is_empty() || users::Directory::state().configured());
    let user_label_target: gtk::Widget = if show_picker {
        user_dropdown.clone().upcast()
    } else {
        username.clone().upcast()
    };
    card.append(&field_label("_USER", &user_label_target));
    if show_picker {
        card.append(&user_dropdown);
    }
    card.append(&username);
    // The shortcut only makes sense while there is a list to leave, so the
    // line appears with the picker and nowhere else.
    let other_hint = label(
        "CTRL + ALT + DELETE  ·  sign in with any username",
        "tdm-hint",
    );
    other_hint.set_halign(gtk::Align::Start);
    other_hint.set_visible(show_picker);
    card.append(&other_hint);
    if show_picker && std::env::var_os("TDM_TRACE_UI").is_some() {
        eprintln!("tdm-greeter: hint: {}", other_hint.text());
    }

    let password = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .hexpand(true)
        .activates_default(false)
        .build();
    password.set_placeholder_text(Some("password"));
    card.append(&field_label("_PASSWORD", &password));
    card.append(&password);

    let caps = label("\u{f071}  CAPS LOCK IS ON", "tdm-caps");
    caps.set_halign(gtk::Align::Start);
    caps.set_visible(false);
    card.append(&caps);

    // Extra PAM prompt (OTP, password change …)
    let extra_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let extra = gtk::Entry::builder()
        .hexpand(true)
        .visibility(false)
        .build();
    let extra_label = field_label("RESPONSE", &extra);
    extra_box.append(&extra_label);
    extra_box.append(&extra);
    extra_box.set_visible(false);
    card.append(&extra_box);

    // Session picker
    let (sessions, warnings) = session::discover_sessions(&config.session_dirs);
    for w in &warnings {
        eprintln!("tdm-greeter: {w}");
    }
    let session_labels: Vec<String> = sessions
        .iter()
        .map(|s| format!("\u{f108}  {}", s.name))
        .collect();
    let srefs: Vec<&str> = session_labels.iter().map(String::as_str).collect();
    let session_dropdown = if srefs.is_empty() {
        gtk::DropDown::from_strings(&["No desktop sessions found"])
    } else {
        gtk::DropDown::from_strings(&srefs)
    };
    session_dropdown.set_selected(session::preferred_index(
        &sessions,
        state.last_session.as_deref(),
        config.default_session.as_deref(),
        failed.as_ref().map(|(_, session)| session.as_str()),
    ) as u32);
    session_dropdown.set_sensitive(!sessions.is_empty());
    card.append(&field_label("_SESSION", &session_dropdown));
    card.append(&session_dropdown);

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    actions.set_margin_top(10);
    let signin = gtk::Button::with_label(t("SIGN IN"));
    signin.add_css_class("tdm-signin");
    signin.set_hexpand(true);
    signin.set_sensitive(!sessions.is_empty());
    let cancel = gtk::Button::with_label("Cancel");
    cancel.add_css_class("tdm-ghost");
    cancel.set_visible(false);
    actions.append(&signin);
    actions.append(&cancel);
    card.append(&actions);

    let initial_status = if safe {
        "SAFE MODE — your settings are ignored. If this keeps happening, press Ctrl+Alt+F2, log in and run: sudo tomos-dm previous".to_owned()
    } else if sessions.is_empty() {
        "No Wayland or X11 sessions are installed.".to_owned()
    } else if let Some((_, session)) = &failed {
        format!(
            "{session} did not start last time. Try another desktop, or press Ctrl+Alt+F2 for a text console."
        )
    } else {
        String::new()
    };
    let status = label(&initial_status, "tdm-status");
    if safe || (!sessions.is_empty() && failed.is_some()) {
        status.add_css_class("error");
    }
    status.set_wrap(true);
    status.set_max_width_chars(44);
    status.set_halign(gtk::Align::Center);
    status.set_justify(gtk::Justification::Center);
    card.append(&status);

    centre.append(&card);
    root.append(&centre);

    // Bottom bar
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    bottom.add_css_class("tdm-bar");
    // What a power request did, shown right next to the buttons.
    let power_note = label("", "tdm-status");
    power_note.set_ellipsize(gtk::pango::EllipsizeMode::End);
    power_note.set_max_width_chars(72);
    // Ask polkit once per action, as this process, before anyone presses a
    // button: a rule that does not name the greeter user should look disabled,
    // not look like a dead button.
    let mut power_buttons: Vec<PowerButton> = Vec::new();
    if config.show_power {
        for (icon, action, question) in [
            ("\u{f186}", Action::Suspend, "Suspend this computer?"),
            ("\u{f0e2}", Action::Reboot, "Restart this computer?"),
            ("\u{f011}", Action::PowerOff, "Shut down this computer?"),
        ] {
            let verdict = power::authorization(action);
            let button = power_button(icon, action, question, &window, &status, &power_note);
            let allowed = verdict != power::Auth::Denied;
            if !allowed {
                button.set_sensitive(false);
                let reason = format!("Not allowed by polkit: {}", action.polkit_action());
                button.set_tooltip_text(Some(&reason));
                eprintln!(
                    "tdm-greeter: {} is not authorised ({})",
                    action.label(),
                    action.polkit_action()
                );
            }
            bottom.append(&button);
            power_buttons.push(PowerButton {
                button,
                allowed,
                action,
            });
        }
        trace_power_buttons(&power_buttons);

        // An insensitive GTK button does not show its tooltip, so the reason it
        // is greyed out has to be somewhere a person can actually read.
        let refused = power_buttons.iter().any(|power| !power.allowed);
        if refused {
            power_note.add_css_class("error");
            power_note.set_text(t(
                "Power actions are not allowed here (polkit). Hold the power button to switch off, or press Ctrl+Alt+F2.",
            ));
            trace_note(&power_note);
        }
    }
    bottom.append(&power_note);
    let spacer2 = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer2.set_hexpand(true);
    bottom.append(&spacer2);
    bottom.append(&label(
        &format!("TDM {}  ·  TOMOS DISPLAY MANAGER", tdm::VERSION),
        "tdm-footer",
    ));
    root.append(&bottom);

    // Optional idle blanking (`blank_after`): the login screen sits lit for
    // hours, which is burn-in on OLED and wasted backlight. Any input wakes it.
    let last_activity = Rc::new(Cell::new(Instant::now()));
    let blank = gtk::Box::new(gtk::Orientation::Vertical, 0);
    blank.add_css_class("tdm-blank");
    blank.set_hexpand(true);
    blank.set_vexpand(true);
    let blank_hint = label(t("PRESS ANY KEY"), "tdm-blank-hint");
    blank_hint.set_halign(gtk::Align::Center);
    blank_hint.set_valign(gtk::Align::End);
    blank_hint.set_margin_bottom(40);
    blank.append(&blank_hint);
    blank.set_visible(false);
    overlay.add_overlay(&blank);
    {
        let last = last_activity.clone();
        let blank = blank.clone();
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(move |_, _, _| {
            last.set(Instant::now());
            blank.set_visible(false);
        });
        window.add_controller(motion);
    }
    if config.blank_after > 0 {
        let last = last_activity.clone();
        let blank = blank.clone();
        let seconds = config.blank_after;
        glib::timeout_add_seconds_local(1, move || {
            blank.set_visible(last.get().elapsed().as_secs() >= seconds);
            glib::ControlFlow::Continue
        });
    }

    window.set_child(Some(&overlay));

    let (event_tx, event_rx): (Sender<Event>, Receiver<Event>) = mpsc::channel();
    let ui = Rc::new(Ui {
        user_dropdown,
        username,
        password,
        extra_label,
        extra,
        extra_box,
        session_dropdown,
        signin,
        cancel,
        status,
        users: RefCell::new(users_list),
        sessions,
        config,
        busy: Cell::new(false),
        awaiting_extra: Cell::new(false),
        reply_tx: RefCell::new(None),
        event_tx,
        pending: RefCell::new(None),
        power_buttons,
        watchdog: RefCell::new(None),
    });

    // Ask the directory in the background and add what only it knows when the
    // answer comes. Waiting for it here would put a directory that has stopped
    // answering back in front of the login screen.
    if ui.config.show_users {
        let (directory_tx, directory_rx) = mpsc::channel();
        let local = local_passwd.clone();
        thread::spawn(move || {
            let found = users::directory_users(users::nss_passwd().as_deref(), &local);
            let _ = directory_tx.send(found);
        });
        let ui2 = Rc::downgrade(&ui);
        let model = user_model.clone();
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let arrived = match directory_rx.try_recv() {
                Ok(found) => found,
                Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => return glib::ControlFlow::Break,
            };
            if let Some(ui) = ui2.upgrade() {
                add_directory_users(&ui, &model, &arrived);
            }
            glib::ControlFlow::Break
        });
    }

    // The username entry stays visible under the picker, so an account the list
    // does not show can just be typed. Choosing from the list clears it: then
    // the list decides.
    let sync_other = {
        let ui = ui.clone();
        move || {
            if ui.other_user_selected() {
                ui.username.grab_focus();
            } else {
                if !ui.username.text().is_empty() {
                    ui.username.set_text("");
                }
                ui.password.grab_focus();
            }
        }
    };
    sync_other();
    {
        // Typing switches the picker to "Other user…", so the list never shows
        // an account the screen is not about to use.
        let ui2 = ui.clone();
        ui.username.connect_changed(move |_| {
            if std::env::var_os("TDM_TRACE_UI").is_some() {
                eprintln!("tdm-greeter: username: {}", ui2.username.text());
            }
            let typed = !ui2.username.text().trim().is_empty();
            let other = ui2.users.borrow().len() as u32;
            if typed && ui2.config.show_users && ui2.user_dropdown.selected() != other {
                ui2.user_dropdown.set_selected(other);
            }
        });
    }
    {
        let sync_other = sync_other.clone();
        ui.user_dropdown
            .connect_selected_notify(move |_| sync_other());
    }

    {
        let ui2 = ui.clone();
        ui.username.connect_activate(move |_| {
            ui2.password.grab_focus();
        });
    }
    {
        let ui2 = ui.clone();
        ui.password.connect_activate(move |_| ui2.submit());
    }
    {
        let ui2 = ui.clone();
        ui.extra.connect_activate(move |_| ui2.submit());
    }
    {
        let ui2 = ui.clone();
        ui.signin.connect_clicked(move |_| ui2.submit());
    }
    {
        let ui2 = ui.clone();
        ui.cancel.connect_clicked(move |_| ui2.cancel_login());
    }

    // Escape cancels a running sign-in; Ctrl+Alt+Delete switches the picker to
    // the typed-name row. Capture phase, so it works whichever field has focus.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let ui2 = ui.clone();
        let last = last_activity.clone();
        let blank = blank.clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            last.set(Instant::now());
            blank.set_visible(false);
            if other_user_shortcut(key, state) && !ui2.busy.get() {
                ui2.use_other_user();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape && ui2.busy.get() {
                ui2.cancel_login();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    window.add_controller(keys);

    // Caps Lock indicator
    if let Some(keyboard) = gdk::Display::default()
        .and_then(|d| d.default_seat())
        .and_then(|s| s.keyboard())
    {
        caps.set_visible(keyboard.is_caps_locked());
        let caps2 = caps.clone();
        keyboard.connect_caps_lock_state_notify(move |k| caps2.set_visible(k.is_caps_locked()));
    }

    // Clock
    {
        let fmt_c = ui.config.clock_format.clone();
        let fmt_d = ui.config.date_format.clone();
        glib::timeout_add_seconds_local(1, move || {
            clock.set_text(&now(&fmt_c));
            date.set_text(&now(&fmt_d));
            glib::ControlFlow::Continue
        });
    }

    // Worker → UI events
    {
        let ui2 = ui.clone();
        let app2 = app.clone();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            while let Ok(event) = event_rx.try_recv() {
                if !ui2.handle(event, &app2) {
                    return glib::ControlFlow::Break;
                }
            }
            glib::ControlFlow::Continue
        });
    }

    {
        let ui2 = ui.clone();
        window.connect_close_request(move |_| {
            ui2.cancel_login();
            glib::Propagation::Proceed
        });
    }

    // Request fullscreen only after the surface is mapped. Asking before the
    // first commit crashes cage 0.2.x / wlroots 0.19
    // (wlr_xdg_surface_schedule_configure: surface->initialized assertion).
    // Under cage the window is already fullscreen, so this is cosmetic there.
    window.connect_map(|_| timing("window mapped"));

    if std::env::var_os("TDM_WINDOWED").is_none() {
        window.connect_map(|w| {
            let w = w.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
                w.fullscreen();
            });
        });
    }
    window.present();
}

/// Print to stdout, ignoring a closed pipe (`tdm-greeter --print-css | head`).
fn print_line(text: &str) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stdout(), "{text}");
}

fn main() -> glib::ExitCode {
    timing("process started");
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        print_line(&format!("tdm-greeter {}", tdm::VERSION));
        return glib::ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--check") {
        return check_mode();
    }
    if args.iter().any(|a| a == "--print-css") {
        let config = Config::load();
        // Without a display there is nothing to detect, so auto means 1x
        // here; use TDM_SCALE=1.5 to preview a HiDPI stylesheet.
        print_line(&build_css(config.theme, config.scale.resolve(1.0)));
        return glib::ExitCode::SUCCESS;
    }
    let safe = safe_mode_requested(&args);
    if safe {
        eprintln!("tdm-greeter: safe mode, ignoring /etc/tdm/greeter.conf");
    } else if Config::load().accessibility {
        // The greetd config switches the accessibility bridge off for speed;
        // with `accessibility = true` it has to be back on before GTK starts.
        std::env::remove_var("NO_AT_BRIDGE");
        std::env::set_var("GTK_A11Y", "atspi");
    }
    let app = gtk::Application::builder()
        .application_id("org.tomos.DisplayManager.Greeter")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| build(app, safe));
    // GTK must not see our own flags.
    app.run_with_args(&args[..1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_alt_delete_is_the_other_user_shortcut() {
        let both = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK;
        assert!(other_user_shortcut(gdk::Key::Delete, both));
        assert!(
            !other_user_shortcut(gdk::Key::Delete, gdk::ModifierType::CONTROL_MASK),
            "Ctrl+Delete belongs to the text field"
        );
        assert!(!other_user_shortcut(
            gdk::Key::Delete,
            gdk::ModifierType::empty()
        ));
        assert!(!other_user_shortcut(gdk::Key::BackSpace, both));
    }

    #[test]
    fn every_theme_css_has_no_unreplaced_placeholders() {
        for theme in [Theme::Neon, Theme::Dark, Theme::Light, Theme::HighContrast] {
            let css = build_css(theme, 1.0);
            assert!(
                !css.contains('@') || !css.contains("@ACCENT"),
                "placeholder left in {theme:?}"
            );
            assert!(!css.contains("@BG@"));
        }
    }

    #[test]
    fn every_theme_falls_back_to_the_bundled_icon_font() {
        // data/fonts/TDMIcons.otf carries the icons for distros without a Nerd Font
        for theme in [Theme::Neon, Theme::Dark, Theme::Light, Theme::HighContrast] {
            assert!(build_css(theme, 1.0).contains("\"TDM Icons\""), "{theme:?}");
        }
    }

    #[test]
    fn neon_theme_uses_tomos_palette() {
        let css = build_css(Theme::Neon, 1.0);
        assert!(css.contains("#ff2d96") && css.contains("#00f0ff") && css.contains("#c74cff"));
    }

    #[test]
    fn a_scale_of_one_leaves_the_theme_alone() {
        let css = build_css(Theme::Neon, 1.0);
        assert!(css.contains("font-size: 36px"));
        assert!(css.contains("border-radius: 20px"));
    }

    #[test]
    fn a_scale_enlarges_the_whole_theme() {
        let css = build_css(Theme::Neon, 1.5);
        assert!(
            css.contains("font-size: 54px"),
            "the 36px title should grow"
        );
        assert!(
            css.contains("border-radius: 30px"),
            "the 20px card radius should grow"
        );
        assert!(!css.contains("font-size: 36px"));
        // Colours must survive unchanged.
        assert!(css.contains("#ff2d96") && css.contains("#00f0ff"));
    }

    fn account(name: &str) -> User {
        User {
            name: name.to_owned(),
            display_name: name.to_owned(),
            uid: 1000,
            origin: users::Origin::Local,
        }
    }

    #[test]
    fn a_typed_name_beats_the_picker() {
        let tom = account("tom");
        assert_eq!(chosen_username(true, Some(&tom), "alice"), "alice");
        assert_eq!(chosen_username(true, Some(&tom), "  alice "), "alice");
        // Nothing typed: the picker decides.
        assert_eq!(chosen_username(true, Some(&tom), ""), "tom");
        assert_eq!(chosen_username(true, Some(&tom), "   "), "tom");
        // No account picked ("Other user…"): whatever is typed.
        assert_eq!(chosen_username(true, None, "alice"), "alice");
        // The picker is off entirely.
        assert_eq!(chosen_username(false, Some(&tom), "alice"), "alice");
        assert_eq!(chosen_username(false, None, ""), "");
    }

    fn blocking(findings: &[Finding]) -> Vec<&str> {
        findings
            .iter()
            .filter(|f| f.level == Level::Fail)
            .map(|f| f.message.as_str())
            .collect()
    }

    #[test]
    fn a_complete_setup_has_no_blocking_problems() {
        let mut config = Config::default();
        let existing = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        config.css = Some(existing);
        let findings = preflight(
            &config,
            Path::new("/nonexistent/greeter.conf"),
            false,
            2,
            Path::new("/nonexistent/font.otf"),
        );
        assert_eq!(blocking(&findings), Vec::<&str>::new(), "{findings:?}");
        assert!(findings
            .iter()
            .any(|f| f.message.contains("2 desktop session(s)")));
    }

    #[test]
    fn a_missing_custom_css_blocks_the_install() {
        let mut config = Config::default();
        config.css = Some(PathBuf::from("/nonexistent/style.css"));
        let findings = preflight(
            &config,
            Path::new("/nonexistent/greeter.conf"),
            false,
            1,
            Path::new("/nonexistent/font.otf"),
        );
        assert_eq!(
            blocking(&findings),
            ["custom CSS not found: /nonexistent/style.css"]
        );
    }

    #[test]
    fn an_explicit_missing_settings_file_blocks_the_install() {
        let findings = preflight(
            &Config::default(),
            Path::new("/nonexistent/greeter.conf"),
            true,
            1,
            Path::new("/nonexistent/font.otf"),
        );
        assert!(blocking(&findings).iter().any(|m| m.contains("TDM_CONFIG")));
    }

    #[test]
    fn a_machine_without_sessions_blocks_the_install() {
        let findings = preflight(
            &Config::default(),
            Path::new("/nonexistent/greeter.conf"),
            false,
            0,
            Path::new("/nonexistent/font.otf"),
        );
        assert!(blocking(&findings)
            .iter()
            .any(|m| m.contains("no desktop sessions")));
    }

    #[test]
    fn a_missing_icon_font_is_only_a_warning() {
        let findings = preflight(
            &Config::default(),
            Path::new("/nonexistent/greeter.conf"),
            false,
            1,
            Path::new("/nonexistent/font.otf"),
        );
        assert!(blocking(&findings).is_empty());
        assert!(findings
            .iter()
            .any(|f| f.level == Level::Warn && f.message.contains("icon font missing")));
    }

    fn account_named(name: &str, uid: u32, gid: u32) -> Account {
        Account {
            name: name.to_owned(),
            uid,
            gid,
        }
    }

    fn ready_account() -> Account {
        let uid = effective_uid().expect("this process runs as some uid");
        account_for_uid(uid).unwrap_or(account_named("me", uid, uid))
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tdm-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_greeter_user_comes_from_greets_own_config() {
        let greetd = "[terminal]\nvt = 7\n\n[default_session]\ncommand = \"/usr/bin/tdm-session\"\nuser = \"_greetd\"\n";
        assert_eq!(greetd_user(greetd).as_deref(), Some("_greetd"));
        assert_eq!(greetd_user("[terminal]\nvt = 7\n"), None);
        assert_eq!(
            greetd_user("[default_session]\nusername = \"nobody\"\n"),
            None
        );
    }

    #[test]
    fn a_greeter_that_cannot_write_its_state_blocks_the_install() {
        let dir = temp_dir("check-unwritable");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let me = ready_account();
        let stranger = account_named("_greetd", me.uid + 1, me.gid + 1);
        // euid is neither root nor the greeter: ownership and mode decide.
        let findings = state_findings(&dir.join("state"), Some(&stranger), None);
        assert!(
            blocking(&findings)
                .iter()
                .any(|message| message.contains("not writable by _greetd")),
            "{findings:?}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_writable_state_directory_passes_and_leaves_nothing_behind() {
        let dir = temp_dir("check-writable");
        let me = ready_account();
        let findings = state_findings(&dir.join("state"), Some(&me), Some(me.uid));
        assert_eq!(blocking(&findings), Vec::<&str>::new(), "{findings:?}");
        assert!(findings[0].message.contains("writable by"), "{findings:?}");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(leftovers.is_empty(), "the probe left {leftovers:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_state_directory_blocks_the_install() {
        let me = ready_account();
        let findings = state_findings(Path::new("/nonexistent/tdm/state"), Some(&me), Some(me.uid));
        assert!(
            blocking(&findings)
                .iter()
                .any(|message| message.contains("no state directory")),
            "{findings:?}"
        );
    }

    #[test]
    fn an_unknown_greeter_account_is_only_a_warning() {
        let findings = state_findings(Path::new("/var/lib/tdm/state"), None, None);
        assert!(blocking(&findings).is_empty(), "{findings:?}");
        assert!(
            findings[0].message.contains("could not tell"),
            "{findings:?}"
        );
    }

    #[test]
    fn ownership_and_mode_decide_when_no_write_can_be_tried() {
        let greeter = account_named("_greetd", 987, 987);
        assert!(permits(0o750, 987, 987, &greeter), "owner, writable");
        assert!(permits(0o770, 0, 987, &greeter), "group, writable");
        assert!(permits(0o757, 0, 0, &greeter), "others, writable");
        assert!(!permits(0o750, 0, 0, &greeter), "root-owned 0750");
        assert!(!permits(0o555, 987, 987, &greeter), "owner, read-only");
    }

    #[test]
    fn safe_mode_is_asked_for_by_flag_or_environment() {
        let args = |extra: &str| vec!["tdm-greeter".to_owned(), extra.to_owned()];
        std::env::remove_var("TDM_SAFE_MODE");
        assert!(safe_mode_requested(&args("--safe-mode")));
        assert!(!safe_mode_requested(&args("--print-css")));
        std::env::set_var("TDM_SAFE_MODE", "1");
        assert!(safe_mode_requested(&args("")));
        std::env::remove_var("TDM_SAFE_MODE");
    }

    #[test]
    fn picks_first_existing_path() {
        let missing = Some(PathBuf::from("/nonexistent.png"));
        assert_eq!(first_existing(&missing, &["/also/missing"]), None);
        assert_eq!(
            first_existing(&None, &["/etc/hostname", "/nope"]).is_some(),
            Path::new("/etc/hostname").is_file()
        );
    }
}
