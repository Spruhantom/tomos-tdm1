//! Minimal localisation.
//!
//! Every string lives in the code in English; a catalogue at
//! `/usr/share/tdm/locale/<lang>.conf` (or `$TDM_LOCALE_DIR/<lang>.conf`)
//! overrides the ones it translates. The file is `key = value` lines, the key
//! being the English string itself, so a partial catalogue is fine and a
//! missing or broken one falls back to English — a translation can never
//! break the login screen.
//!
//! This is deliberately smaller than gettext: no build step, no `.mo` files,
//! and a translator can test a file by dropping it in place.

use std::collections::HashMap;
use std::sync::OnceLock;

static CATALOG: OnceLock<HashMap<String, String>> = OnceLock::new();

/// The language to look for: `TDM_LANG` first (so it can be forced), then the
/// usual locale variables. `de_DE.UTF-8` and `de_DE@euro` both mean `de_DE`.
pub fn language() -> String {
    language_from(
        ["TDM_LANG", "LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|name| std::env::var(name).ok()),
    )
}

/// The first non-blank locale value, cut at `.` and `@`.
fn language_from(mut values: impl Iterator<Item = String>) -> String {
    values
        .find(|value| !value.trim().is_empty())
        .map(|value| {
            value
                .trim()
                .split(['.', '@'])
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .unwrap_or_default()
}

/// Where catalogues are looked for; `TDM_LOCALE_DIR` makes this testable.
pub fn locale_dir() -> String {
    std::env::var("TDM_LOCALE_DIR").unwrap_or_else(|_| "/usr/share/tdm/locale".to_owned())
}

/// Parse a catalogue: `English = translation`, `#` comments, blank lines.
/// A key without a translation is skipped rather than mapping to "".
pub fn parse_catalog(contents: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            let value = value.trim().trim_matches('"');
            if !key.is_empty() && !value.is_empty() {
                map.insert(key.to_owned(), value.to_owned());
            }
        }
    }
    map
}

fn catalog() -> &'static HashMap<String, String> {
    CATALOG.get_or_init(|| {
        let language = language();
        if language.is_empty() {
            return HashMap::new();
        }
        let path = format!("{}/{language}.conf", locale_dir());
        match std::fs::read_to_string(&path) {
            Ok(contents) => parse_catalog(&contents),
            Err(_) => HashMap::new(),
        }
    })
}

/// Translate an English string with `catalog`, falling back to the English.
fn translate<'a>(catalog: &'a HashMap<String, String>, english: &'a str) -> &'a str {
    catalog.get(english).map(String::as_str).unwrap_or(english)
}

/// Translate an English string, falling back to the English itself.
pub fn t(english: &'static str) -> &'static str {
    translate(catalog(), english)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_catalogue_and_ignores_junk() {
        let map = parse_catalog(
            "# comment\n\nSIGN IN = Anmelden\n  PRESS ANY KEY = Taste drücken  \nempty =\nno equals sign here\n",
        );
        assert_eq!(map.get("SIGN IN").map(String::as_str), Some("Anmelden"));
        assert_eq!(
            map.get("PRESS ANY KEY").map(String::as_str),
            Some("Taste drücken")
        );
        assert_eq!(
            map.len(),
            2,
            "an empty translation must be dropped: {map:?}"
        );
    }

    #[test]
    fn turns_locales_into_a_language_name() {
        // Tested without touching the environment: the tests run in parallel
        // threads, where set_var races with any other lookup.
        let from = |values: &[&str]| language_from(values.iter().map(|v| (*v).to_owned()));
        assert_eq!(from(&["de_DE.UTF-8"]), "de_DE");
        assert_eq!(from(&["sr_RS@latin"]), "sr_RS");
        assert_eq!(
            from(&["", "  ", "ru_RU.UTF-8"]),
            "ru_RU",
            "blanks are skipped"
        );
        assert_eq!(from(&[]), "");
    }

    #[test]
    fn a_missing_or_partial_catalogue_falls_back_to_english() {
        let mut catalog = HashMap::new();
        assert_eq!(translate(&catalog, "SIGN IN"), "SIGN IN");
        assert_eq!(translate(&catalog, "PRESS ANY KEY"), "PRESS ANY KEY");
        catalog.insert("SIGN IN".to_owned(), "Anmelden".to_owned());
        assert_eq!(translate(&catalog, "SIGN IN"), "Anmelden");
        assert_eq!(translate(&catalog, "PRESS ANY KEY"), "PRESS ANY KEY");
    }
}
