//! Remembers the last successful user and session between boots.
//!
//! Stored in `/var/lib/tdm/state` (owned by the greeter user, see
//! `data/tdm.tmpfiles`). Only a username and a session name are stored,
//! never any credentials.
//!
//! The file also records an *attempt* that greetd was about to start. If a
//! later greeter start still finds that attempt, the desktop never came up:
//! greetd restarted the greeter instead, so the login screen can say so.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_PATH: &str = "/var/lib/tdm/state";

/// Marker left next to the state file when greetd accepts a sign-in.
///
/// The supervisor (`data/tdm-session`) looks for it after the kiosk exits:
/// it means the login screen finished its job rather than crashed, so no
/// second greeter may be started on a seat greetd has already taken.
pub const HANDOVER_NAME: &str = "signed-in";

/// Where the handover marker sits for a given state file.
pub fn handover_path(state_path: &Path) -> PathBuf {
    state_path.with_file_name(HANDOVER_NAME)
}

/// greetd accepted the sign-in: leave the marker for the supervisor.
pub fn mark_signed_in(state_path: &Path) -> std::io::Result<()> {
    fs::write(handover_path(state_path), b"")
}

/// Whether the greeter that just exited had a sign-in accepted.
pub fn signed_in(state_path: &Path) -> bool {
    handover_path(state_path).exists()
}

/// Forget the marker, once the supervisor has acted on it.
pub fn clear_signed_in(state_path: &Path) {
    let _ = fs::remove_file(handover_path(state_path));
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub last_user: Option<String>,
    pub last_session: Option<String>,
    /// The user greetd was asked to start a desktop for, until it is confirmed.
    pub pending_user: Option<String>,
    /// The desktop that was being started, until it is confirmed.
    pub pending_session: Option<String>,
}

fn clean(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && value.len() <= 256 && !value.contains('\n')).then(|| value.to_owned())
}

impl State {
    pub fn parse(contents: &str) -> Self {
        let mut state = Self::default();
        for line in contents.lines() {
            if let Some((key, value)) = line.split_once('=') {
                match key.trim() {
                    "user" => state.last_user = clean(value),
                    "session" => state.last_session = clean(value),
                    "pending_user" => state.pending_user = clean(value),
                    "pending_session" => state.pending_session = clean(value),
                    _ => {}
                }
            }
        }
        state
    }

    pub fn serialize(&self) -> String {
        let mut out = String::new();
        if let Some(user) = &self.last_user {
            out.push_str(&format!("user={user}\n"));
        }
        if let Some(session) = &self.last_session {
            out.push_str(&format!("session={session}\n"));
        }
        if let Some(user) = &self.pending_user {
            out.push_str(&format!("pending_user={user}\n"));
        }
        if let Some(session) = &self.pending_session {
            out.push_str(&format!("pending_session={session}\n"));
        }
        out
    }

    /// greetd is about to start this desktop. Remember the attempt so that a
    /// greeter that comes back instead of a desktop can report it.
    pub fn begin_attempt(&mut self, user: &str, session: &str) {
        self.pending_user = clean(user);
        self.pending_session = clean(session);
    }

    /// The desktop started: the attempt becomes the last sign-in.
    pub fn confirm(&mut self) {
        if let Some(user) = self.pending_user.take() {
            self.last_user = Some(user);
        }
        if let Some(session) = self.pending_session.take() {
            self.last_session = Some(session);
        }
    }

    /// An attempt that was never confirmed, so its desktop did not start.
    /// Reported once, then forgotten, so the message does not repeat.
    pub fn take_failed(&mut self) -> Option<(String, String)> {
        match (self.pending_user.take(), self.pending_session.take()) {
            (Some(user), Some(session)) => Some((user, session)),
            _ => None,
        }
    }

    pub fn path() -> PathBuf {
        std::env::var_os("TDM_STATE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_PATH))
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .map(|c| Self::parse(&c))
            .unwrap_or_default()
    }

    /// Atomically write the state file (write temp file, then rename).
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("tmp");
        {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(self.serialize().as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let mut state = State::default();
        state.last_user = Some("tom".into());
        state.last_session = Some("Tom OS (Hyprland)".into());
        assert_eq!(State::parse(&state.serialize()), state);
    }

    #[test]
    fn saves_atomically() {
        let dir = std::env::temp_dir().join(format!("tdm-state-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state");
        let state = State {
            last_user: Some("tom".into()),
            ..State::default()
        };
        state.save_to(&path).unwrap();
        assert_eq!(State::load_from(&path), state);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_file_is_empty_state() {
        assert_eq!(
            State::load_from(Path::new("/nonexistent/tdm/state")),
            State::default()
        );
    }

    #[test]
    fn an_unconfirmed_attempt_is_reported_once() {
        let mut state = State::default();
        state.last_user = Some("tom".into());
        state.last_session = Some("i3".into());

        state.begin_attempt("tom", "Tom OS (Hyprland)");
        assert_eq!(
            state.take_failed(),
            Some(("tom".to_owned(), "Tom OS (Hyprland)".to_owned()))
        );
        assert_eq!(
            state.take_failed(),
            None,
            "the failure is reported only once"
        );
        // The last sign-in that did work is untouched.
        assert_eq!(state.last_session.as_deref(), Some("i3"));
    }

    #[test]
    fn a_confirmed_attempt_becomes_the_last_sign_in() {
        let mut state = State::default();
        state.begin_attempt("tom", "Tom OS (Hyprland)");
        state.confirm();
        assert_eq!(state.last_user.as_deref(), Some("tom"));
        assert_eq!(state.last_session.as_deref(), Some("Tom OS (Hyprland)"));
        assert_eq!(state.take_failed(), None);
    }

    #[test]
    fn an_attempt_survives_the_state_file() {
        let mut state = State::default();
        state.begin_attempt("tom", "i3");
        assert_eq!(State::parse(&state.serialize()), state);
        assert_eq!(
            State::parse(&state.serialize()).take_failed(),
            Some(("tom".to_owned(), "i3".to_owned()))
        );
    }

    #[test]
    fn the_handover_marker_sits_beside_the_state_file() {
        assert_eq!(
            handover_path(Path::new("/var/lib/tdm/state")),
            PathBuf::from("/var/lib/tdm/signed-in")
        );
    }

    #[test]
    fn a_sign_in_is_marked_and_can_be_cleared() {
        let dir = std::env::temp_dir().join(format!("tdm-handover-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let state = dir.join("state");
        assert!(!signed_in(&state), "a fresh login screen has no handover");
        mark_signed_in(&state).unwrap();
        assert!(signed_in(&state));
        clear_signed_in(&state);
        assert!(!signed_in(&state));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_empty_attempt_records_nothing() {
        let mut state = State::default();
        state.begin_attempt("", "");
        assert_eq!(state, State::default());
        assert_eq!(state.take_failed(), None);
    }
}
