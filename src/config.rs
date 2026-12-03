//! Greeter configuration (`/etc/tdm/greeter.conf`).
//!
//! Simple `key = value` lines; `#` and `;` start comments. Unknown keys are
//! ignored so older greeters keep working with newer configuration files.

use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_PATH: &str = "/etc/tdm/greeter.conf";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Neon,
    Dark,
    Light,
    HighContrast,
}

impl Theme {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "dark" => Self::Dark,
            "light" => Self::Light,
            "high-contrast" | "high_contrast" | "contrast" => Self::HighContrast,
            _ => Self::Neon,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Neon => "neon",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::HighContrast => "high-contrast",
        }
    }
}

/// How large the login screen is drawn.
///
/// `Auto` (the default) follows the monitor's scale factor, so a HiDPI laptop
/// gets a login screen that is actually readable. A number is used as-is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scale {
    Auto,
    Fixed(f64),
}

impl Scale {
    pub const MIN: f64 = 0.75;
    pub const MAX: f64 = 3.0;

    pub fn parse(value: &str) -> Self {
        let value = value.trim().trim_matches('"');
        if value.is_empty() || value.eq_ignore_ascii_case("auto") {
            return Self::Auto;
        }
        let number = value.trim_end_matches(|c| c == 'x' || c == 'X');
        match number.parse::<f64>() {
            Ok(factor) if factor.is_finite() => Self::Fixed(factor.clamp(Self::MIN, Self::MAX)),
            _ => Self::Auto,
        }
    }

    /// The factor to draw with, given what the display reports.
    pub fn resolve(self, detected: f64) -> f64 {
        match self {
            Self::Auto => {
                let detected = if detected.is_finite() && detected > 0.0 {
                    detected
                } else {
                    1.0
                };
                detected.clamp(Self::MIN, Self::MAX)
            }
            Self::Fixed(factor) => factor.clamp(Self::MIN, Self::MAX),
        }
    }

    pub fn describe(self) -> String {
        match self {
            Self::Auto => "auto".to_owned(),
            Self::Fixed(factor) => format!("{factor}x"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub theme: Theme,
    pub background: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub title: String,
    /// Text in the top-left corner (after the bolt icon).
    pub brand: String,
    /// Extra GTK CSS loaded on top of the theme.
    pub css: Option<PathBuf>,
    pub subtitle: String,
    pub default_user: Option<String>,
    pub default_session: Option<String>,
    pub remember: bool,
    pub show_users: bool,
    pub show_power: bool,
    /// Blank the screen after this many idle seconds (`0` disables it).
    pub blank_after: u64,
    /// Start the greeter with the accessibility bridge enabled.
    pub accessibility: bool,
    /// XKB layout(s) for the login screen and the desktop, e.g. `us` or
    /// `us:intl`, `ru,us`. Empty leaves the system default alone.
    pub keyboard_layout: String,
    /// Output cage puts the login screen on: an output name, `last` or `first`.
    /// Empty uses cage's own default.
    pub output: String,
    /// Return to the login screen when a sign-in sits in `Starting` for too
    /// long, instead of leaving the notice up until someone switches to a TTY.
    pub stuck_retry: bool,
    pub clock_format: String,
    pub date_format: String,
    /// Size of the whole screen: `auto` follows the monitor, a number is fixed.
    pub scale: Scale,
    /// Extra data directories searched for desktop sessions, like `XDG_DATA_DIRS`.
    pub session_dirs: Vec<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: Theme::Neon,
            background: None,
            logo: None,
            title: "TOM OS".to_owned(),
            brand: "TOM OS".to_owned(),
            css: None,
            subtitle: "Welcome to Tom OS".to_owned(),
            default_user: None,
            default_session: None,
            remember: true,
            show_users: true,
            show_power: true,
            blank_after: 0,
            accessibility: false,
            keyboard_layout: String::new(),
            output: String::new(),
            stuck_retry: false,
            clock_format: "%H:%M".to_owned(),
            date_format: "%A %e %B".to_owned(),
            scale: Scale::Auto,
            session_dirs: Vec::new(),
        }
    }
}

fn parse_bool(value: &str, fallback: bool) -> bool {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => fallback,
    }
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim().trim_matches('"');
    (!value.is_empty()).then(|| value.to_owned())
}

impl Config {
    /// `XKB_DEFAULT_LAYOUT`/`VARIANT` for the desktop session, so it starts in
    /// the same layout the password was typed in.
    pub fn xkb_environment(&self) -> Vec<String> {
        if self.keyboard_layout.is_empty() {
            return Vec::new();
        }
        let (layout, variant) = match self.keyboard_layout.split_once(':') {
            Some((layout, variant)) => (layout, variant),
            None => (self.keyboard_layout.as_str(), ""),
        };
        let mut env = vec![format!("XKB_DEFAULT_LAYOUT={layout}")];
        if !variant.is_empty() {
            env.push(format!("XKB_DEFAULT_VARIANT={variant}"));
        }
        env
    }

    pub fn parse(contents: &str) -> Self {
        let mut config = Self::default();
        for raw in contents.lines() {
            let line = raw.trim();
            if line.is_empty()
                || line.starts_with('#')
                || line.starts_with(';')
                || line.starts_with('[')
            {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "theme" => config.theme = Theme::parse(value),
                "background" => config.background = non_empty(value).map(PathBuf::from),
                "logo" => config.logo = non_empty(value).map(PathBuf::from),
                "title" => config.title = non_empty(value).unwrap_or(config.title),
                "brand" => config.brand = non_empty(value).unwrap_or_default(),
                "css" => config.css = non_empty(value).map(PathBuf::from),
                "subtitle" => config.subtitle = non_empty(value).unwrap_or_default(),
                "default_user" => config.default_user = non_empty(value),
                "default_session" => config.default_session = non_empty(value),
                "remember" => config.remember = parse_bool(value, config.remember),
                "show_users" => config.show_users = parse_bool(value, config.show_users),
                "show_power" => config.show_power = parse_bool(value, config.show_power),
                "blank_after" => {
                    // Seconds; a day is the useful upper bound, 0 means never.
                    config.blank_after = value
                        .trim()
                        .parse::<u64>()
                        .map(|seconds| seconds.min(86_400))
                        .unwrap_or(config.blank_after)
                }
                "accessibility" => config.accessibility = parse_bool(value, config.accessibility),
                "keyboard_layout" => {
                    // Only xkb-safe characters: this string ends up in the
                    // greetd command's environment.
                    config.keyboard_layout = non_empty(value)
                        .filter(|value| {
                            value.chars().all(|c| {
                                c.is_ascii_alphanumeric() || matches!(c, ',' | '-' | '_' | ':')
                            })
                        })
                        .unwrap_or_default();
                }
                "stuck_retry" => config.stuck_retry = parse_bool(value, config.stuck_retry),
                "output" => {
                    config.output = non_empty(value)
                        .filter(|value| {
                            value
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                        })
                        .unwrap_or_default();
                }
                "clock_format" => {
                    config.clock_format = non_empty(value).unwrap_or(config.clock_format)
                }
                "date_format" => {
                    config.date_format = non_empty(value).unwrap_or(config.date_format)
                }
                "scale" => config.scale = Scale::parse(value),
                "session_dirs" => {
                    config.session_dirs = value
                        .trim_matches('"')
                        .split(':')
                        .map(str::trim)
                        .filter(|dir| !dir.is_empty())
                        .map(PathBuf::from)
                        .collect();
                }
                _ => {}
            }
        }
        config
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .map(|c| Self::parse(&c))
            .unwrap_or_default()
    }

    /// Load `/etc/tdm/greeter.conf` (or `$TDM_CONFIG`), then apply `$TDM_THEME`.
    pub fn load() -> Self {
        let path = std::env::var_os("TDM_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_PATH));
        let mut config = Self::load_from(&path);
        if let Ok(theme) = std::env::var("TDM_THEME") {
            config.theme = Theme::parse(&theme);
        }
        if let Ok(scale) = std::env::var("TDM_SCALE") {
            config.scale = Scale::parse(&scale);
        }
        config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_neon_theme() {
        assert_eq!(Config::parse("").theme, Theme::Neon);
        assert_eq!(Theme::parse("bogus"), Theme::Neon);
    }

    #[test]
    fn parses_brand_and_css() {
        let c = Config::parse("brand = TOM'S PC\ncss = /etc/tdm/style.css\n");
        assert_eq!(c.brand, "TOM'S PC");
        assert_eq!(c.css.as_deref(), Some(Path::new("/etc/tdm/style.css")));
        let d = Config::parse("");
        assert_eq!(d.brand, "TOM OS");
        assert!(d.css.is_none());
        assert_eq!(Config::parse("brand =\n").brand, "");
    }

    #[test]
    fn parses_all_keys() {
        let c = Config::parse(
            "# comment\ntheme = high-contrast\nbackground=/a.png\nlogo = \"/b.png\"\n\
             default_user=tom\ndefault_session = Tom OS (Hyprland)\nremember=no\n\
             show_power=false\ntitle=HELLO\n",
        );
        assert_eq!(c.theme, Theme::HighContrast);
        assert_eq!(c.background.as_deref(), Some(Path::new("/a.png")));
        assert_eq!(c.logo.as_deref(), Some(Path::new("/b.png")));
        assert_eq!(c.default_user.as_deref(), Some("tom"));
        assert_eq!(c.default_session.as_deref(), Some("Tom OS (Hyprland)"));
        assert!(!c.remember);
        assert!(!c.show_power);
        assert!(c.show_users);
        assert_eq!(c.title, "HELLO");
    }

    #[test]
    fn parses_and_clamps_scale() {
        assert_eq!(Scale::parse("auto"), Scale::Auto);
        assert_eq!(Scale::parse(""), Scale::Auto);
        assert_eq!(Scale::parse(" 1.5 "), Scale::Fixed(1.5));
        assert_eq!(Scale::parse("2x"), Scale::Fixed(2.0));
        assert_eq!(Scale::parse("10"), Scale::Fixed(Scale::MAX));
        assert_eq!(Scale::parse("0.1"), Scale::Fixed(Scale::MIN));
        assert_eq!(Scale::parse("big"), Scale::Auto);
        assert_eq!(Config::parse("").scale, Scale::Auto);
        assert_eq!(Config::parse("scale = 1.25\n").scale, Scale::Fixed(1.25));
    }

    #[test]
    fn resolves_scale_against_the_display() {
        assert_eq!(Scale::Auto.resolve(2.0), 2.0);
        assert_eq!(Scale::Auto.resolve(0.0), 1.0);
        assert_eq!(Scale::Auto.resolve(f64::NAN), 1.0);
        assert_eq!(Scale::Auto.resolve(10.0), Scale::MAX);
        assert_eq!(Scale::Fixed(1.5).resolve(2.0), 1.5);
        assert_eq!(Scale::describe(Scale::Fixed(1.5)), "1.5x");
    }

    #[test]
    fn parses_extra_session_directories() {
        assert!(Config::parse("").session_dirs.is_empty());
        assert_eq!(
            Config::parse("session_dirs = /opt/share:/usr/local/share\n").session_dirs,
            [
                PathBuf::from("/opt/share"),
                PathBuf::from("/usr/local/share")
            ]
        );
        assert!(Config::parse("session_dirs =\n").session_dirs.is_empty());
    }

    #[test]
    fn reads_the_keyboard_layout_and_output() {
        let c = Config::parse("keyboard_layout = us:intl\noutput = HDMI-A-1\n");
        assert_eq!(c.keyboard_layout, "us:intl");
        assert_eq!(c.output, "HDMI-A-1");
        assert_eq!(
            c.xkb_environment(),
            ["XKB_DEFAULT_LAYOUT=us", "XKB_DEFAULT_VARIANT=intl"]
        );
        // A shell-metacharacter layout or output would end up in a command
        // line, so it is dropped instead of escaped.
        let bad = Config::parse("keyboard_layout = us;reboot\noutput = $(id)\n");
        assert!(bad.keyboard_layout.is_empty());
        assert!(bad.output.is_empty());
        assert!(bad.xkb_environment().is_empty());
        // Multiple layouts are passed through as xkb expects them.
        let multi = Config::parse("keyboard_layout = ru,us\n");
        assert_eq!(multi.xkb_environment(), ["XKB_DEFAULT_LAYOUT=ru,us"]);
        assert!(!Config::parse("").stuck_retry);
        assert!(Config::parse("stuck_retry = yes\n").stuck_retry);
    }

    #[test]
    fn parses_screen_blanking_and_accessibility() {
        let c = Config::parse("blank_after = 600\naccessibility = yes\n");
        assert_eq!(c.blank_after, 600);
        assert!(c.accessibility);
        // Off by default: a login screen that dims unexpectedly is worse than one that does not.
        assert_eq!(Config::parse("").blank_after, 0);
        assert!(!Config::parse("").accessibility);
        // Junk and silly values leave the default alone / clamp.
        assert_eq!(Config::parse("blank_after = soon\n").blank_after, 0);
        assert_eq!(Config::parse("blank_after = 999999\n").blank_after, 86_400);
        assert!(!Config::parse("accessibility = maybe\n").accessibility);
    }

    #[test]
    fn ignores_garbage_lines() {
        let c = Config::parse("this is not a key\n[section]\n=empty\ntheme=light");
        assert_eq!(c.theme, Theme::Light);
    }
}
