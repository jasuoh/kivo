//! The session file: which state the app starts with and when it is written.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use suvo_model::{Loaded, Repair, State};

use crate::tabs::restored;

/// The profile's `session.json` (with the bookmarks next to it) and what was last written to it.
pub struct Session {
    files: Arc<Mutex<Files>>,
    /// What [`Session::save_later`] wrote last, or will write; without volatile fields. `None`: the
    /// files could not be read, so they are never overwritten in this run.
    saved: Option<State>,
    /// The state the next write takes. A write that comes too late finds none.
    next: Arc<Mutex<Option<State>>>,
    /// What the files need before the first write ([`Session::repair`]).
    repair: Option<Repair>,
    /// What the user must know about reading the files; shown once.
    notice: Option<String>,
}

const NOT_READ: &str = "Your tabs and bookmarks could not be read. Nothing is saved until Suvo can read \
                        them again.";
const NOT_SAVED: &str =
    "Suvo cannot write to its profile folder. Tabs and bookmarks are not saved.";

/// Held while the files are written: one write at a time.
struct Files {
    path: PathBuf,
    /// The state the files hold.
    written: Option<State>,
    /// A write failed: they may hold a part of it.
    partly: bool,
}

impl Files {
    /// Writes `state` if the files hold another one. Returns whether they hold it now.
    fn write(&mut self, state: State) -> bool {
        let Some(written) = &self.written else {
            return false;
        };
        if *written == state && !self.partly {
            return true;
        }
        let result = state
            .save(&self.path, (!self.partly).then_some(written))
            .and_then(|()| state.forget_deleted_spaces(&self.path, written));
        self.partly = result.is_err();
        match result {
            Ok(()) => self.written = Some(state),
            Err(error) => eprintln!("app: cannot save the session: {error}"),
        }
        !self.partly
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    /// Reads the session at `path`. A missing or corrupt file starts the default state, and what
    /// cannot be read of one is left out (see `State::load`). Any other read error (permissions,
    /// I/O) starts the default state too but keeps the files as they are: nothing is written to
    /// them in this run. Only reads: a second launch gets this far too.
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
        let (state, saved, repair, notice) = match State::load(&path) {
            Ok(Loaded {
                state,
                damaged,
                repair,
            }) => {
                let state = restored(state);
                let notice = damaged.then(|| {
                    "Some saved tabs, bookmarks or settings do not fit this version and were left \
                     out. The old file is kept in the profile folder."
                        .to_owned()
                });
                (state.clone(), Some(state), Some(repair), notice)
            }
            Err(error) => {
                eprintln!(
                    "app: cannot read the session {}: {error}; it is kept unchanged and this \
                     run is not saved",
                    path.display()
                );
                (State::default(), None, None, Some(NOT_READ.into()))
            }
        };
        let session = Session {
            files: Arc::new(Mutex::new(Files {
                path,
                written: saved.clone(),
                partly: false,
            })),
            saved,
            next: Arc::default(),
            repair,
            notice,
        };
        (session, state)
    }

    /// Brings the files in order, once this is the browser that has the profile and before the first
    /// write. If that fails, they stay as they are and nothing is written in this run.
    pub fn repair(&mut self) {
        let Some(repair) = self.repair.take() else {
            return;
        };
        let mut files = lock(&self.files);
        let Some(state) = &files.written else {
            return;
        };
        if let Err(error) = repair.run(state, &files.path) {
            eprintln!("app: cannot repair the session: {error}; this run is not saved");
            files.written = None;
            self.saved = None;
            self.notice = Some(NOT_SAVED.into());
        }
    }

    /// What the user must know about reading the files, the first time it is asked.
    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    /// One more thing to say with [`Session::take_notice`].
    pub fn add_notice(&mut self, notice: String) {
        self.notice = Some(match self.notice.take() {
            Some(before) => format!("{before} {notice}"),
            None => notice,
        });
    }

    /// Whether `state` differs from the file in anything that is saved (not the loading
    /// indicators or the blocked count).
    pub fn changed(&self, state: &State) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|saved| *saved != restored(state.clone()))
    }

    /// The write of `state`, to run on another thread: it waits for the disk. It returns what to
    /// give to [`Session::saved`], `None` if nothing was written.
    pub fn save_later(&self, state: &State) -> impl FnOnce() -> Option<State> + Send + use<> {
        *lock(&self.next) = Some(restored(state.clone()));
        let (files, next) = (self.files.clone(), self.next.clone());
        move || {
            let mut files = lock(&files);
            let state = lock(&next).take()?;
            files.write(state.clone()).then_some(state)
        }
    }

    /// The write [`Session::save_later`] prepared is done.
    pub fn saved(&mut self, state: State) {
        self.saved = Some(state);
    }

    /// Writes `state` now if it changed, after a write that still runs and instead of one that has
    /// not begun.
    pub fn save(&mut self, state: &State) {
        let state = restored(state.clone());
        let mut files = lock(&self.files);
        *lock(&self.next) = None;
        if files.write(state.clone()) {
            self.saved = Some(state);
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
    use std::fs;
    use suvo_model::Command;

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
    fn a_late_write_never_replaces_a_newer_one() {
        let dir = temp("late");
        let path = dir.0.join("session.json");
        let (mut session, mut state) = Session::open(path.clone());
        new_tab(&mut state, "a.example");
        let first = session.save_later(&state);
        let written = first().expect("written");
        session.saved(written);
        assert!(!session.changed(&state));

        new_tab(&mut state, "b.example");
        let late = session.save_later(&state);
        new_tab(&mut state, "c.example");
        // The browser quits before the other thread gets to it.
        session.save(&state);
        assert_eq!(late(), None);
        let (_, read) = Session::open(path);
        assert_eq!(read.spaces[0].tabs.len(), 3);
    }

    #[test]
    fn a_write_that_ran_is_undone_by_going_back() {
        let dir = temp("back");
        let path = dir.0.join("session.json");
        let (mut session, state) = Session::open(path.clone());
        session.save(&state);
        let mut other = state.clone();
        new_tab(&mut other, "a.example");
        // Written, but the browser did not hear of it yet.
        session.save_later(&other)().expect("written");
        session.save(&state);
        let (_, read) = Session::open(path);
        assert!(read.spaces[0].tabs.is_empty());
    }

    #[test]
    fn a_failed_write_is_tried_again() {
        let dir = temp("failed");
        let path = dir.0.join("session.json");
        let (session, mut state) = Session::open(path);
        new_tab(&mut state, "a.example");
        fs::remove_dir_all(&dir.0).unwrap();
        assert_eq!(session.save_later(&state)(), None);
        assert!(session.changed(&state));
        fs::create_dir_all(&dir.0).unwrap();
        assert!(session.save_later(&state)().is_some());
    }

    #[test]
    fn a_bookmark_removed_after_a_half_failed_write_stays_removed() {
        let dir = temp("half");
        let path = dir.0.join("session.json");
        let (mut session, mut state) = Session::open(path.clone());
        session.repair();
        new_tab(&mut state, "https://a.example/");
        session.save(&state);
        let before = state.clone();
        state.apply(Command::ToggleBookmark).unwrap();
        // The bookmarks are written, the session cannot be.
        fs::create_dir(dir.0.join("session.json.tmp")).unwrap();
        session.save(&state);
        assert!(session.changed(&state));
        assert!(dir.0.join("bookmarks.json").exists());
        fs::remove_dir(dir.0.join("session.json.tmp")).unwrap();
        session.save(&before);
        let (_, read) = Session::open(path);
        assert!(read.spaces[0].bookmarks.is_empty());
    }

    #[test]
    fn a_failed_write_costs_no_backup() {
        let dir = temp("backup");
        let path = dir.0.join("session.json");
        fs::write(dir.0.join("bookmarks.json"), "damaged").unwrap();
        let (mut session, mut state) = Session::open(path.clone());
        session.repair();
        let tmp = dir.0.join("session.json.tmp");
        fs::create_dir(&tmp).unwrap();
        new_tab(&mut state, "https://a.example/");
        session.save(&state);
        fs::remove_dir(&tmp).unwrap();
        session.save(&state);
        assert!(path.exists());
        let backup = fs::read_to_string(dir.0.join("bookmarks.json.bak")).unwrap();
        assert_eq!(backup, "damaged");
    }

    #[test]
    fn a_profile_that_cannot_be_repaired_is_left_alone() {
        let dir = temp("no-repair");
        let path = dir.0.join("session.json");
        fs::write(&path, "{ broken").unwrap();
        fs::create_dir(dir.0.join("session.json.bak.tmp")).unwrap();
        let (mut session, mut state) = Session::open(path.clone());
        session.repair();
        assert_eq!(session.take_notice().as_deref(), Some(NOT_SAVED));
        new_tab(&mut state, "https://a.example/");
        assert!(!session.changed(&state));
        session.save(&state);
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ broken");
    }

    #[test]
    fn quitting_during_a_write_ends_with_the_newest_state() {
        let dir = temp("quit");
        let path = dir.0.join("session.json");
        let (mut session, mut state) = Session::open(path.clone());
        for n in 0..50 {
            new_tab(&mut state, &format!("a{n}.example"));
            let write = session.save_later(&state);
            let writing = std::thread::spawn(write);
            new_tab(&mut state, &format!("b{n}.example"));
            session.save(&state);
            writing.join().unwrap();
            let (_, read) = Session::open(path.clone());
            assert_eq!(read, state);
        }
    }

    #[test]
    fn a_second_launch_changes_nothing() {
        let dir = temp("second");
        let path = dir.0.join("session.json");
        fs::write(&path, "{ broken").unwrap();
        drop(Session::open(path.clone()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ broken");
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
        let (mut session, _) = Session::open(path.clone());
        session.repair();
        assert!(!path.exists() && dir.0.join("session.json.bak").exists());
        // Quit before the first save: the next start still says it.
        assert!(Session::open(path).0.take_notice().is_some());
    }

    #[test]
    fn the_user_hears_once_that_something_was_unreadable() {
        let dir = temp("notice");
        let path = dir.0.join("session.json");
        assert_eq!(Session::open(path.clone()).0.take_notice(), None);
        fs::write(&path, "{ broken").unwrap();
        let (mut session, _) = Session::open(path);
        session.add_notice("And this.".into());
        assert!(session.take_notice().unwrap().ends_with(" And this."));
        assert_eq!(session.take_notice(), None);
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
