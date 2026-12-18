//! The session file: which state the app starts with and when it is written.

use std::path::PathBuf;

use browser_model::State;

use crate::tabs::restored;

/// The profile's `session.json` and what was last written to it.
pub struct Session {
    path: PathBuf,
    /// The state as last read or written, without volatile fields. `None`: the file could not
    /// be read, so it is never overwritten in this run.
    saved: Option<State>,
}

impl Session {
    /// Reads the session at `path`. A missing or corrupt file starts the default state (see
    /// `State::load`). Any other read error (permissions, I/O) starts the default state too
    /// but keeps the file as it is: nothing is written to it in this run.
    pub fn open(path: PathBuf) -> (Session, State) {
        // A file that is unreadable or corrupt may hold an Allow for protected content (#89):
        // read raw first, so dropping it is never silent.
        let raw = std::fs::read_to_string(&path).ok();
        let (session, state) = Self::read(path);
        if protected_content_lost(raw.as_deref(), &state) {
            eprintln!(
                "app: warning: the session file allowed protected content but could not be \
                 read; protected content stays off this run (allow it again in the command bar)"
            );
        }
        (session, state)
    }

    fn read(path: PathBuf) -> (Session, State) {
        match State::load(&path) {
            Ok(state) => {
                let state = restored(state);
                let saved = Some(state.clone());
                (Session { path, saved }, state)
            }
            Err(error) => {
                eprintln!(
                    "app: cannot read the session {}: {error}; it is kept unchanged and this \
                     run is not saved",
                    path.display()
                );
                let saved = None;
                (Session { path, saved }, State::default())
            }
        }
    }

    /// Whether `state` differs from the file in anything that is saved (not the loading
    /// indicators or the blocked count).
    pub fn changed(&self, state: &State) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|saved| *saved != restored(state.clone()))
    }

    /// Writes `state` if it changed.
    pub fn save(&mut self, state: &State) {
        if !self.changed(state) {
            return;
        }
        let state = restored(state.clone());
        match state.save(&self.path) {
            Ok(()) => self.saved = Some(state),
            Err(error) => eprintln!("app: cannot save the session: {error}"),
        }
    }
}

/// Whether the raw session file allowed protected content (`"protectedContent": true`) but
/// the state read from it does not: the file could not be parsed.
fn protected_content_lost(raw: Option<&str>, state: &State) -> bool {
    let stored = raw.is_some_and(|raw| {
        raw.match_indices("\"protectedContent\"").any(|(i, key)| {
            let rest = raw[i + key.len()..].trim_start();
            rest.strip_prefix(':')
                .is_some_and(|v| v.trim_start().starts_with("true"))
        })
    });
    stored && !state.protected_content
}

#[cfg(test)]
mod tests {
    use super::*;
    use browser_model::Command;
    use std::fs;

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("app-session-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn new_tab(state: &mut State, input: &str) {
        state
            .apply(Command::NewTab {
                input: Some(input.into()),
            })
            .unwrap();
    }

    #[test]
    fn a_change_is_written_and_read_back() {
        let dir = temp("roundtrip");
        let path = dir.0.join("session.json");
        let (mut session, mut state) = Session::open(path.clone());
        assert!(!session.changed(&state));
        new_tab(&mut state, "a.example");
        assert!(session.changed(&state));
        session.save(&state);
        assert!(!session.changed(&state));
        let (_, read) = Session::open(path);
        assert_eq!(read, state);
    }

    #[test]
    fn loading_and_blocked_counts_are_not_changes() {
        let dir = temp("volatile");
        let path = dir.0.join("session.json");
        let (mut session, mut state) = Session::open(path.clone());
        new_tab(&mut state, "a.example");
        session.save(&state);
        let written = fs::metadata(&path).unwrap().modified().unwrap();
        state.spaces[0].tabs[0].loading = true;
        state.shield.blocked_on_active_tab = 4;
        assert!(!session.changed(&state));
        session.save(&state);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), written);
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("\"loading\": true"), "{text}");
    }

    #[test]
    fn a_lost_protected_content_allow_is_noticed() {
        let on = State {
            protected_content: true,
            ..State::default()
        };
        let off = State::default();
        // A corrupt file that allowed it, read as the default state.
        let corrupt = "{ \"protectedContent\" : true, ";
        assert!(protected_content_lost(Some(corrupt), &off));
        // Read fine, or never allowed, or no file: nothing lost.
        assert!(!protected_content_lost(
            Some("{\"protectedContent\": true}"),
            &on
        ));
        assert!(!protected_content_lost(
            Some("{\"protectedContent\": false"),
            &off
        ));
        assert!(!protected_content_lost(Some("{\"compact\": true"), &off));
        assert!(!protected_content_lost(None, &off));
    }

    #[test]
    fn a_session_that_cannot_be_read_is_never_overwritten() {
        let dir = temp("unreadable");
        // Reading a directory fails with an error that is neither "missing" nor "corrupt".
        let path = dir.0.join("session.json");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("keep"), "x").unwrap();
        let (mut session, mut state) = Session::open(path.clone());
        assert!(
            state.spaces[0].tabs.is_empty(),
            "starts with the default state"
        );
        new_tab(&mut state, "a.example");
        assert!(!session.changed(&state));
        session.save(&state);
        assert!(path.is_dir());
        assert_eq!(fs::read_to_string(path.join("keep")).unwrap(), "x");
    }
}
