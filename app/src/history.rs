//! The local history (`kivo_model::History`, decision 0006): opened from the profile and fed
//! from the webview events. Nothing leaves the machine.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use kivo_model::{Command, Effect, History, State};
use kivo_webview::Event;

/// Seconds since the Unix epoch (0 if the clock is before it).
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Reads the profile's history. If it cannot be read (permissions, I/O), the file is kept as it
/// is and this run records in memory only.
pub fn open(path: &Path) -> History {
    History::open(path, now()).unwrap_or_else(|error| {
        eprintln!(
            "app: cannot read the history {}: {error}; it is kept unchanged and this run \
             records in memory only",
            path.display()
        );
        History::unreadable()
    })
}

/// Records what a page event means for the history, after `state` took the event: a committed
/// main-frame URL is a visit (the model refuses anything but `http(s)` and spaces with history
/// off), a title names the latest visit of the tab's URL.
pub fn on_page_event(history: &mut History, state: &State, tab_id: &str, event: &Event, now: u64) {
    let result = match event {
        Event::AddressChanged(_) => history.record(state, tab_id, now),
        Event::TitleChanged(_) => history.retitle(state, tab_id),
        _ => Ok(()),
    };
    if let Err(error) = result {
        eprintln!("app: cannot write the history: {error}");
    }
}

/// Deletes what a user command asks to delete, once `State::apply` accepted it: the
/// `ClearHistory` effect deletes its space's visits since `range.since(now)`, and deleting a
/// space (`DeleteSpace`, effect `Closed`) deletes all of its visits, `ClearBrowsingData` those of
/// all spaces. An error means the visits are still in the file and come back at the next start:
/// the user must know.
pub fn on_effect(
    history: &mut History,
    command: &Command,
    effect: &Effect,
    now: u64,
) -> std::io::Result<()> {
    match (command, effect) {
        (_, Effect::ClearHistory { space_id, range }) => history.clear(space_id, range.since(now)),
        (Command::DeleteSpace { space_id }, Effect::Closed { .. }) => history.clear(space_id, None),
        (Command::ClearBrowsingData, _) => history.clear_all(),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::apply_tab_event;
    use kivo_model::{Command, HistoryRange};

    fn page(state: &mut State, history: &mut History, tab: &str, event: Event) {
        if apply_tab_event(state, tab, &event) {
            on_page_event(history, state, tab, &event, 1_800_000_000);
        }
    }

    #[test]
    fn commits_and_titles_become_visits_error_pages_do_not() {
        let mut state = State::default();
        state
            .apply(Command::NewTab {
                input: Some("example.org".into()),
            })
            .unwrap();
        let tab = state.spaces[0].tabs[0].id.clone();
        let mut history = History::default();
        page(
            &mut state,
            &mut history,
            &tab,
            Event::AddressChanged("https://example.org/".into()),
        );
        page(
            &mut state,
            &mut history,
            &tab,
            Event::TitleChanged("Example".into()),
        );
        page(
            &mut state,
            &mut history,
            &tab,
            Event::AddressChanged("chrome-error://chromewebdata/".into()),
        );
        assert_eq!(history.len(), 1);
        let found = history.search(&state.active_space_id, "example", 1_800_000_000, 5);
        assert_eq!(found[0].title, "Example");
    }

    /// A state with two spaces, one tab each, and a history with visits of both: an old and a
    /// recent one in the first, one in the second.
    fn two_spaces() -> (State, History, String, String) {
        let mut state = State::default();
        let first = state.active_space_id.clone();
        state
            .apply(Command::NewTab {
                input: Some("https://old.example/".into()),
            })
            .unwrap();
        let tab = state.spaces[0].tabs[0].id.clone();
        let mut history = History::default();
        history.record(&state, &tab, NOW - 7200).unwrap();
        state.tab_mut(&tab).unwrap().url = "https://new.example/".into();
        history.record(&state, &tab, NOW - 60).unwrap();
        state
            .apply(Command::NewSpace {
                name: "Work".into(),
                color: "#112233".into(),
                icon: kivo_model::Icon::Work,
                isolated: false,
            })
            .unwrap();
        let second = state.active_space_id.clone();
        state
            .apply(Command::NewTab {
                input: Some("https://work.example/".into()),
            })
            .unwrap();
        let work_tab = state.spaces[1].tabs[0].id.clone();
        history.record(&state, &work_tab, NOW - 60).unwrap();
        (state, history, first, second)
    }

    const NOW: u64 = 1_800_000_000;

    fn run(history: &mut History, state: &mut State, command: Command) {
        let effect = state.apply(command.clone()).unwrap();
        on_effect(history, &command, &effect, NOW).unwrap();
    }

    #[test]
    fn a_history_that_cannot_be_deleted_from_disk_is_reported() {
        let dir = std::env::temp_dir().join(format!("app-history-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut history = History::open(&dir.join("history.jsonl"), NOW).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let mut state = State::default();
        let mut clear = |history: &mut History, command: Command| {
            let effect = state.apply(command.clone()).unwrap();
            on_effect(history, &command, &effect, NOW)
        };
        let range = HistoryRange::All;
        assert!(clear(&mut history, Command::ClearBrowsingData).is_err());
        // Nothing is left in memory, but the file still has it.
        assert!(clear(&mut history, Command::ClearHistory { range }).is_err());
        std::fs::create_dir_all(&dir).unwrap();
        assert!(clear(&mut history, Command::ClearHistory { range }).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
        let mut unread = History::unreadable();
        assert!(clear(&mut unread, Command::ClearHistory { range }).is_err());
    }

    #[test]
    fn clear_history_deletes_the_range_of_the_active_space() {
        let (mut state, mut history, first, second) = two_spaces();
        state
            .apply(Command::ActivateSpace {
                space_id: first.clone(),
            })
            .unwrap();
        run(
            &mut history,
            &mut state,
            Command::ClearHistory {
                range: HistoryRange::LastHour,
            },
        );
        assert_eq!(history.len(), 2);
        assert_eq!(
            history.search(&first, "example", NOW, 5).len(),
            1,
            "old kept"
        );
        assert_eq!(history.search(&second, "work", NOW, 5).len(), 1);
        run(
            &mut history,
            &mut state,
            Command::ClearHistory {
                range: HistoryRange::All,
            },
        );
        assert!(history.search(&first, "example", NOW, 5).is_empty());
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn clearing_all_data_deletes_every_visit() {
        let (mut state, mut history, _, second) = two_spaces();
        // Also the visits of a space the session no longer names.
        state.spaces.retain(|s| s.id != second);
        state.active_space_id = state.spaces[0].id.clone();
        run(&mut history, &mut state, Command::ClearBrowsingData);
        assert!(history.is_empty());
    }

    #[test]
    fn deleting_a_space_deletes_its_history_and_only_that() {
        let (mut state, mut history, first, second) = two_spaces();
        let tab = state.spaces[1].tabs[0].id.clone();
        run(&mut history, &mut state, Command::CloseTab { tab_id: tab });
        assert_eq!(history.len(), 3, "closing a tab keeps its history");
        run(
            &mut history,
            &mut state,
            Command::DeleteSpace {
                space_id: second.clone(),
            },
        );
        assert!(history.search(&second, "work", NOW, 5).is_empty());
        assert_eq!(history.search(&first, "example", NOW, 5).len(), 2);
    }
}
