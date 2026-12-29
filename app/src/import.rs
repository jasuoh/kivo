//! Importing the bookmarks and the history of another browser on this machine (#101): where to
//! look, and what the user is told. `crates/import` reads the files.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use suvo_import::{Profile, Source};
use suvo_model::{Added, Command, Effect, History, MAX_BOOKMARKS, MAX_HISTORY_VISITS, State};

/// In the profile, for the time of an import: copies of the other browser's databases.
const SCRATCH_DIR: &str = "import-copy";

#[derive(Clone)]
pub struct Importer {
    /// The home and the configuration folder; `None` without an absolute `HOME`.
    folders: Option<(PathBuf, PathBuf)>,
    scratch: PathBuf,
}

impl Importer {
    /// Deletes copies that a crash left in the profile `root`: call it only in the one instance
    /// that runs on that profile.
    pub fn new(home: Option<OsString>, config_home: Option<OsString>, root: &Path) -> Self {
        let absolute = |dir: Option<OsString>| dir.map(PathBuf::from).filter(|d| d.is_absolute());
        let folders = absolute(home).map(|home| {
            let config = absolute(config_home).unwrap_or_else(|| home.join(".config"));
            (home, config)
        });
        let scratch = root.join(SCRATCH_DIR);
        let importer = Self { folders, scratch };
        importer.delete_copies();
        importer
    }

    /// Also when the browser quits: an import that still runs ends without its files.
    pub fn delete_copies(&self) {
        match std::fs::remove_dir_all(&self.scratch) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                eprintln!("app: cannot remove {}: {e}", self.scratch.display());
            }
            _ => {}
        }
    }

    /// Blocks on the disk, like [`Importer::read`]: not for the interface's thread.
    pub fn sources(&self) -> Vec<Source> {
        match &self.folders {
            Some((home, config)) => suvo_import::sources(home, config),
            None => Vec::new(),
        }
    }

    pub fn read(&self, source: &Source, history: bool, now: u64) -> Profile {
        suvo_import::read(source, &self.scratch, history, now)
    }
}

/// An import that runs.
pub struct Running {
    pub browser: String,
    pub space_id: String,
    /// The space kept a history at the start; otherwise none is read.
    pub history: bool,
    /// The user cleared the history meanwhile: what was read before must not come after that.
    pub cleared: bool,
}

impl Running {
    /// Notes a command the user gave while the import runs.
    pub fn on_effect(&mut self, command: &Command, effect: &Effect) {
        self.cleared |= match effect {
            Effect::ClearHistory { space_id, .. } => *space_id == self.space_id,
            _ => *command == Command::ClearBrowsingData,
        };
    }
}

/// Adds what `profile` holds to the space, and says what came of it. The space, and whether it
/// keeps a history, may have changed since the import began.
pub fn merge(
    state: &mut State,
    history: &mut History,
    running: &Running,
    profile: Profile,
    now: u64,
) -> String {
    let (browser, space_id) = (&running.browser, &*running.space_id);
    let Some(space) = state.spaces.iter().find(|s| s.id == space_id) else {
        return "Nothing was imported: the space is gone.".into();
    };
    let (name, records) = (space.name.clone(), space.history && running.history);
    let mut problems = Vec::new();
    let bookmarks = match profile.bookmarks {
        Ok(bookmarks) => state
            .import_bookmarks(space_id, bookmarks)
            .unwrap_or_default(),
        Err(error) => {
            eprintln!("app: cannot read the bookmarks of {browser}: {error}");
            problems.push("The bookmarks could not be read.");
            Added::default()
        }
    };
    let visits = match profile.visits {
        _ if running.cleared => {
            problems.push("The history was cleared meanwhile, so none was added.");
            Added::default()
        }
        _ if !records => {
            problems.push("History was off for this space, so none was added.");
            Added::default()
        }
        Ok(visits) => history
            .import(space_id, visits, now)
            .unwrap_or_else(|error| {
                eprintln!("app: cannot write the imported history: {error}");
                problems.push("The history could not be saved.");
                Added::default()
            }),
        Err(error) => {
            eprintln!("app: cannot read the history of {browser}: {error}");
            problems.push("The history could not be read.");
            Added::default()
        }
    };
    let mut parts = Vec::new();
    match counts(bookmarks.added, visits.added) {
        Some(added) => parts.push(format!("Imported {added} from {browser} into {name}.")),
        None if problems.is_empty() => parts.push(format!("Nothing new in {browser}.")),
        None => {}
    }
    if let Some(known) = counts(bookmarks.known, visits.known) {
        parts.push(format!("Already there: {known}."));
    }
    if let Some(left_out) = counts(bookmarks.over_limit, visits.over_limit) {
        parts.push(format!(
            "Left out: {left_out}, because Suvo keeps at most {} bookmarks in a space and {} \
             visits.",
            grouped(MAX_BOOKMARKS),
            grouped(MAX_HISTORY_VISITS)
        ));
    }
    parts.extend(problems.into_iter().map(str::to_owned));
    parts.join(" ")
}

/// "1 bookmark and 2,345 visits"; `None` for nothing.
fn counts(bookmarks: usize, visits: usize) -> Option<String> {
    let count = |n: usize, one: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        _ => Some(format!("{} {one}s", grouped(n))),
    };
    let words: Vec<_> = [count(bookmarks, "bookmark"), count(visits, "visit")]
        .into_iter()
        .flatten()
        .collect();
    (!words.is_empty()).then(|| words.join(" and "))
}

/// With a comma between thousands.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use suvo_model::{HistoryRange, ImportedBookmark, ImportedVisit};

    const NOW: u64 = 1_800_000_000;

    fn profile(bookmarks: usize, visits: u64) -> Profile {
        let url = |i: u64| format!("https://site{i}.example/");
        Profile {
            bookmarks: Ok((0..bookmarks as u64)
                .map(|i| ImportedBookmark {
                    url: url(i),
                    title: String::new(),
                })
                .collect()),
            visits: Ok((0..visits)
                .map(|i| ImportedVisit {
                    url: url(i),
                    title: String::new(),
                    at: NOW - i,
                })
                .collect()),
        }
    }

    fn running(browser: &str, space_id: &str) -> Running {
        Running {
            browser: browser.into(),
            space_id: space_id.into(),
            history: true,
            cleared: false,
        }
    }

    fn failed() -> suvo_import::Error {
        std::io::Error::other("damaged").into()
    }

    #[test]
    fn the_summary_says_what_was_imported() {
        let (mut state, mut history) = (State::default(), History::default());
        let space = state.active_space_id.clone();
        let firefox = running("Firefox", &space);
        let mut run = |profile| merge(&mut state, &mut history, &firefox, profile, NOW);
        assert_eq!(
            run(profile(1, 1234)),
            "Imported 1 bookmark and 1,234 visits from Firefox into Personal."
        );
        assert_eq!(
            run(profile(3, 1234)),
            "Imported 2 bookmarks from Firefox into Personal. Already there: 1 bookmark and \
             1,234 visits."
        );
        assert_eq!(run(profile(0, 0)), "Nothing new in Firefox.");
        assert_eq!(
            run(profile(3, 0)),
            "Nothing new in Firefox. Already there: 3 bookmarks."
        );
        assert_eq!(
            run(profile(MAX_BOOKMARKS + 1, 0)),
            "Imported 9,997 bookmarks from Firefox into Personal. Already there: 3 bookmarks. \
             Left out: 1 bookmark, because Suvo keeps at most 10,000 bookmarks in a space and \
             20,000 visits."
        );
        assert_eq!(history.len(), 1234);
    }

    #[test]
    fn the_summary_names_what_failed() {
        let (mut state, mut history) = (State::default(), History::default());
        let space = state.active_space_id.clone();
        let brave = running("Brave", &space);
        let mut run = |profile| merge(&mut state, &mut history, &brave, profile, NOW);
        let half = Profile {
            visits: Err(failed()),
            ..profile(2, 0)
        };
        assert_eq!(
            run(half),
            "Imported 2 bookmarks from Brave into Personal. The history could not be read."
        );
        let none = Profile {
            bookmarks: Err(failed()),
            visits: Err(failed()),
        };
        assert_eq!(
            run(none),
            "The bookmarks could not be read. The history could not be read."
        );
    }

    #[test]
    fn a_space_without_history_or_a_deleted_one_gets_none() {
        let (mut state, mut history) = (State::default(), History::default());
        let space = state.active_space_id.clone();
        let set = |state: &mut State, enabled| {
            state.apply(Command::SetHistory { enabled }).unwrap();
        };
        let off = " History was off for this space, so none was added.";
        // Turned off while the import ran: the visits were read already.
        set(&mut state, false);
        let brave = running("Brave", &space);
        let text = merge(&mut state, &mut history, &brave, profile(1, 1), NOW);
        assert_eq!(
            text,
            format!("Imported 1 bookmark from Brave into Personal.{off}")
        );
        // Turned on while it ran: they were not read.
        set(&mut state, true);
        let brave = Running {
            history: false,
            ..brave
        };
        let text = merge(&mut state, &mut history, &brave, profile(2, 0), NOW);
        assert!(text.ends_with(off), "{text}");
        let gone = running("Brave", "gone");
        let text = merge(&mut state, &mut history, &gone, profile(1, 1), NOW);
        assert_eq!(text, "Nothing was imported: the space is gone.");
        assert!(history.is_empty());
    }

    #[test]
    fn a_history_cleared_during_the_import_stays_cleared() {
        let (mut state, mut history) = (State::default(), History::default());
        let space = state.active_space_id.clone();
        let clear = Command::ClearHistory {
            range: HistoryRange::LastHour,
        };
        for (command, space, cleared) in [
            (clear.clone(), &*space, true),
            (Command::ClearBrowsingData, &*space, true),
            // The history of another space, or something else.
            (clear, "other", false),
            (Command::SetCompact { compact: true }, &*space, false),
        ] {
            let mut run = running("Brave", space);
            let effect = state.apply(command.clone()).unwrap();
            run.on_effect(&command, &effect);
            assert_eq!(run.cleared, cleared, "{command:?}");
        }
        let run = Running {
            cleared: true,
            ..running("Brave", &space)
        };
        let text = merge(&mut state, &mut history, &run, profile(1, 1), NOW);
        assert_eq!(
            text,
            "Imported 1 bookmark from Brave into Personal. The history was cleared meanwhile, so \
             none was added."
        );
        assert!(history.is_empty());
    }

    #[test]
    fn leftover_copies_are_deleted_at_the_start() {
        let root = std::env::temp_dir().join(format!("app-import-{}", std::process::id()));
        let scratch = root.join(SCRATCH_DIR);
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::write(scratch.join("copy.sqlite"), "").unwrap();
        std::fs::write(root.join("session.json"), "{}").unwrap();
        let importer = Importer::new(Some("relative".into()), None, &root);
        assert!(!scratch.exists() && root.join("session.json").exists());
        assert!(importer.sources().is_empty(), "no home, nothing to find");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
