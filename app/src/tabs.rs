//! Pure rules of the wiring: which tabs are visible and how page events change a tab.

use base64::Engine as _;
use browser_model::{State, loadable_url};
use browser_webview::Event;

/// The tabs whose pages are on screen: the active tab of the active space, or both tabs of its
/// split while the split is visible (`docs/contracts/bridge.md`, State).
pub fn visible_tabs(state: &State) -> Vec<String> {
    let Some(space) = state.spaces.iter().find(|s| s.id == state.active_space_id) else {
        return Vec::new();
    };
    let Some(active) = space.active_tab_id.clone() else {
        return Vec::new();
    };
    match &space.split {
        Some(split) if split.left == active || split.right == active => {
            vec![split.left.clone(), split.right.clone()]
        }
        _ => vec![active],
    }
}

/// Applies a page event about `tab_id` (address, title, favicon, loading) to the state.
/// Returns whether the state changed. Other events are handled by the caller.
pub fn apply_tab_event(state: &mut State, tab_id: &str, event: &Event) -> bool {
    let Some(tab) = state.tab_mut(tab_id) else {
        return false;
    };
    match event {
        // Trust: the address is always the committed URL, stored like typed input (WHATWG,
        // punycode hosts); anything that is not loadable (error pages) is not shown.
        Event::AddressChanged(url) => match loadable_url(url) {
            Some(url) => tab.url = url,
            None => return false,
        },
        // Already plain text and capped by the webview.
        Event::TitleChanged(title) => tab.title = title.clone(),
        Event::FaviconChanged(png) => tab.favicon = Some(favicon_data_url(png)),
        Event::LoadingChanged { loading, .. } => tab.loading = *loading,
        _ => return false,
    }
    true
}

/// A favicon's PNG bytes as the `data:` URL the model stores.
pub fn favicon_data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

/// A restored session as it starts: nothing is loading and nothing is blocked yet.
pub fn restored(mut state: State) -> State {
    for space in &mut state.spaces {
        for tab in space.pinned.iter_mut().chain(&mut space.tabs) {
            tab.loading = false;
        }
    }
    state.shield.blocked_on_active_tab = 0;
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use browser_model::{Command, Split};

    fn with_tabs(urls: &[&str]) -> (State, Vec<String>) {
        let mut state = State::default();
        for url in urls {
            state
                .apply(Command::NewTab {
                    input: Some((*url).into()),
                })
                .unwrap();
        }
        let ids = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
        (state, ids)
    }

    #[test]
    fn the_active_tab_is_visible_or_both_split_tabs() {
        assert!(visible_tabs(&State::default()).is_empty());
        let (mut state, ids) = with_tabs(&["a.example", "b.example", "c.example"]);
        assert_eq!(visible_tabs(&state), [ids[2].clone()]);
        let split = Split {
            left: ids[0].clone(),
            right: ids[1].clone(),
            ratio: 0.5,
        };
        state.apply(Command::Split { split: Some(split) }).unwrap();
        assert_eq!(
            visible_tabs(&state),
            [ids[2].clone()],
            "c is outside the split"
        );
        state
            .apply(Command::ActivateTab {
                tab_id: ids[1].clone(),
            })
            .unwrap();
        assert_eq!(visible_tabs(&state), [ids[0].clone(), ids[1].clone()]);
    }

    #[test]
    fn page_events_update_the_tab() {
        let (mut state, ids) = with_tabs(&["a.example"]);
        let id = &ids[0];
        let tab = |s: &State| s.spaces[0].tabs[0].clone();

        assert!(apply_tab_event(
            &mut state,
            id,
            &Event::TitleChanged("Hello".into())
        ));
        assert_eq!(tab(&state).title, "Hello");
        assert!(apply_tab_event(
            &mut state,
            id,
            &Event::LoadingChanged {
                loading: true,
                can_go_back: false,
                can_go_forward: false,
            }
        ));
        assert!(tab(&state).loading);
        assert!(apply_tab_event(
            &mut state,
            id,
            &Event::FaviconChanged(vec![1, 2, 3])
        ));
        assert_eq!(
            tab(&state).favicon.as_deref(),
            Some("data:image/png;base64,AQID")
        );
        assert!(!apply_tab_event(
            &mut state,
            "gone",
            &Event::TitleChanged("x".into())
        ));
        assert!(!apply_tab_event(
            &mut state,
            id,
            &Event::Tooltip("x".into())
        ));
    }

    #[test]
    fn the_address_is_the_committed_url_serialized_with_punycode_hosts() {
        let (mut state, ids) = with_tabs(&["a.example"]);
        let id = &ids[0];
        assert!(apply_tab_event(
            &mut state,
            id,
            &Event::AddressChanged("https://bücher.example/a".into())
        ));
        assert_eq!(
            state.spaces[0].tabs[0].url,
            "https://xn--bcher-kva.example/a"
        );
        // Error pages and other schemes never replace the address.
        for url in [
            "chrome-error://chromewebdata/",
            "data:text/html,x",
            "javascript:1",
        ] {
            assert!(!apply_tab_event(
                &mut state,
                id,
                &Event::AddressChanged(url.into())
            ));
        }
        assert_eq!(
            state.spaces[0].tabs[0].url,
            "https://xn--bcher-kva.example/a"
        );
    }

    #[test]
    fn a_restored_session_starts_idle() {
        let (mut state, _) = with_tabs(&["a.example"]);
        state.spaces[0].tabs[0].loading = true;
        state.shield.blocked_on_active_tab = 7;
        let state = restored(state);
        assert!(!state.spaces[0].tabs[0].loading);
        assert_eq!(state.shield.blocked_on_active_tab, 0);
    }
}
