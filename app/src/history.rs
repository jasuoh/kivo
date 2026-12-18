//! The local history (`browser_model::History`, decision 0006): opened from the profile and fed
//! from the webview events. Nothing leaves the machine.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use browser_model::{History, State};
use browser_webview::Event;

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
        History::default()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::apply_tab_event;
    use browser_model::Command;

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
}
