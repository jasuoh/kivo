//! Pure rules of the wiring: which tabs are visible and how page events change a tab.

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use browser_chrome::{DialogKind as ChromeDialogKind, DialogRequest};
use browser_model::{Command, Effect, State, loadable_url, origin};
use browser_webview::{DialogKind, Event};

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
        // A new origin drops the old one's favicon: the new site's may never come (404, a
        // format CEF cannot draw), and the old icon must not stay next to another site.
        Event::AddressChanged(url) => match loadable_url(url) {
            Some(url) => {
                if origin(&url) != origin(&tab.url) {
                    tab.favicon = None;
                }
                tab.url = url;
            }
            None => return false,
        },
        // Already plain text and capped by the webview.
        Event::TitleChanged(title) => tab.title = title.clone(),
        // A download that finishes after the tab moved on to another site is dropped.
        Event::FaviconChanged { png, page_url } => {
            if origin(page_url) != origin(&tab.url) {
                return false;
            }
            tab.favicon = Some(favicon_data_url(png));
        }
        Event::LoadingChanged { loading, .. } => tab.loading = *loading,
        _ => return false,
    }
    true
}

/// What the chrome needs to draw a page's JavaScript dialog. Both URLs come from CEF, never
/// from page text and never from the model's `tab.url` (a typed navigation sets that to the
/// target before the page that asks has left): `frame_url` is the frame that asked, shown as
/// its origin; `page_url` is the main frame's URL, the key of counts and blocks. "Leave site?"
/// without a frame URL shows `page_url`; any other dialog without one a neutral label.
pub fn dialog_request(
    kind: DialogKind,
    frame_url: &str,
    page_url: &str,
    message: &str,
    default_prompt: &str,
) -> DialogRequest {
    let kind = match kind {
        DialogKind::Alert => ChromeDialogKind::Alert,
        DialogKind::Confirm => ChromeDialogKind::Confirm,
        DialogKind::Prompt => ChromeDialogKind::Prompt,
        DialogKind::BeforeUnload { reload } => ChromeDialogKind::Leave { reload },
    };
    let url = match kind {
        ChromeDialogKind::Leave { .. } if frame_url.is_empty() => page_url,
        _ => frame_url,
    };
    DialogRequest {
        kind,
        url: url.to_owned(),
        page_url: page_url.to_owned(),
        message: message.to_owned(),
        default_prompt: default_prompt.to_owned(),
    }
}

/// Drops the entries of tabs that are no longer in `state` (closed, or moved out by a
/// restore). For pending dialogs, dropping one cancels it.
pub fn retain_open_tabs<T>(map: &mut HashMap<String, T>, state: &State) {
    map.retain(|id, _| {
        state
            .spaces
            .iter()
            .any(|s| s.pinned.iter().chain(&s.tabs).any(|t| &t.id == id))
    });
}

/// A favicon's PNG bytes as the `data:` URL the model stores.
pub fn favicon_data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

/// Whether a page's own close (`window.close()`) closes `tab_id`: only a tab that still exists
/// and that a page opened (`opened_by_page`); typed and restored tabs stay open.
pub fn page_may_close(state: &State, opened_by_page: &HashSet<String>, tab_id: &str) -> bool {
    opened_by_page.contains(tab_id)
        && state
            .spaces
            .iter()
            .any(|s| s.pinned.iter().chain(&s.tabs).any(|t| t.id == tab_id))
}

/// The visible tabs whose page is fullscreen, and what the chrome's notice must do compared
/// with `before` (the last result): `Some(true)` when a fullscreen page came on screen (a page
/// entered fullscreen, or a tab still fullscreen became visible again), `Some(false)` when none
/// is left on screen, `None` otherwise (bridge.md, Trust: "Fullscreen shows a visible notice").
pub fn fullscreen_on_screen(
    visible: &[String],
    fullscreen: &HashSet<String>,
    before: &[String],
) -> (Vec<String>, Option<bool>) {
    let now: Vec<String> = visible
        .iter()
        .filter(|id| fullscreen.contains(*id))
        .cloned()
        .collect();
    let change = if now.iter().any(|id| !before.contains(id)) {
        Some(true)
    } else if now.is_empty() && !before.is_empty() {
        Some(false)
    } else {
        None
    };
    (now, change)
}

/// The visible tabs that need a webview: no page yet and a browser that did not die. A tab
/// whose browser died stays without a page until a user action revives it ([`revived_tab`]), so
/// a page that gets its browser destroyed can never drive a create/destroy loop (Trust: web
/// pages never control the browser).
pub fn tabs_to_open(
    visible: &[String],
    has_page: impl Fn(&str) -> bool,
    dead: &HashSet<String>,
) -> Vec<String> {
    visible
        .iter()
        .filter(|id| !has_page(id) && !dead.contains(*id))
        .cloned()
        .collect()
}

/// The tab a user action asks to show again after its browser died: activating it, reloading,
/// going back or forward in it, or loading a URL into it (Enter in the command bar).
pub fn revived_tab(command: &Command, effect: &Effect) -> Option<String> {
    if let Command::ActivateTab { tab_id } = command {
        return Some(tab_id.clone());
    }
    match effect {
        Effect::Load { tab_id, .. }
        | Effect::Reload { tab_id }
        | Effect::GoBack { tab_id }
        | Effect::GoForward { tab_id } => Some(tab_id.clone()),
        _ => None,
    }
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
    use browser_model::Split;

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
            &Event::FaviconChanged {
                png: vec![1, 2, 3],
                page_url: "https://a.example/".into(),
            }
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
    fn a_new_site_drops_the_old_sites_favicon() {
        let (mut state, ids) = with_tabs(&["https://bank.example/"]);
        let id = &ids[0];
        let favicon = |state: &State| state.spaces[0].tabs[0].favicon.clone();
        apply_tab_event(
            &mut state,
            id,
            &Event::FaviconChanged {
                png: vec![1, 2, 3],
                page_url: "https://bank.example/".into(),
            },
        );
        // Same origin (another page, a fragment): the icon stays until a new one arrives.
        for url in [
            "https://bank.example/login",
            "https://bank.example/login#top",
        ] {
            apply_tab_event(&mut state, id, &Event::AddressChanged(url.into()));
            assert!(favicon(&state).is_some(), "{url}");
        }
        // Another origin: its icon may never come (404, a format CEF cannot draw), so the
        // bank's icon must not stay next to it.
        for url in [
            "https://evil.example/",
            "http://bank.example/",
            "https://bank.example:8443/",
            "https://bank.example@evil.example/",
            "http://bank.example@evil.example/",
            "about:blank",
        ] {
            let page_url = state.spaces[0].tabs[0].url.clone();
            assert!(apply_tab_event(
                &mut state,
                id,
                &Event::FaviconChanged {
                    png: vec![1, 2, 3],
                    page_url,
                }
            ));
            apply_tab_event(&mut state, id, &Event::AddressChanged(url.into()));
            assert_eq!(favicon(&state), None, "{url}");
        }
    }

    #[test]
    fn a_late_favicon_of_the_previous_site_is_ignored() {
        let (mut state, ids) = with_tabs(&["https://bank.example/"]);
        let id = &ids[0];
        apply_tab_event(
            &mut state,
            id,
            &Event::AddressChanged("https://evil.example/".into()),
        );
        // The bank's favicon download finishes only now.
        assert!(!apply_tab_event(
            &mut state,
            id,
            &Event::FaviconChanged {
                png: vec![1, 2, 3],
                page_url: "https://bank.example/".into(),
            }
        ));
        assert_eq!(state.spaces[0].tabs[0].favicon, None);
        assert!(apply_tab_event(
            &mut state,
            id,
            &Event::FaviconChanged {
                png: vec![1, 2, 3],
                page_url: "https://evil.example/other".into(),
            }
        ));
        assert!(state.spaces[0].tabs[0].favicon.is_some());
    }

    #[test]
    fn a_page_closes_only_a_tab_a_page_opened() {
        let (mut state, ids) = with_tabs(&["a.example"]);
        let typed = ids[0].clone();
        let opened = state
            .open_page_tab(&typed, "https://b.example/", false)
            .unwrap();
        let by_page = HashSet::from([opened.clone()]);
        assert!(
            !page_may_close(&state, &by_page, &typed),
            "typed tab survives"
        );
        assert!(
            page_may_close(&state, &by_page, &opened),
            "page-opened tab closes"
        );
        // A restored tab: same id, but no page opened it in this run.
        let restored_state = restored(state.clone());
        assert!(!page_may_close(&restored_state, &HashSet::new(), &opened));
        // A tab that is already gone.
        state
            .apply(Command::CloseTab {
                tab_id: opened.clone(),
            })
            .unwrap();
        assert!(!page_may_close(&state, &by_page, &opened));
    }

    #[test]
    fn the_fullscreen_notice_follows_the_pages_on_screen() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let fullscreen = HashSet::from(["a".to_string(), "c".to_string()]);
        // a goes fullscreen while on screen: notice.
        assert_eq!(
            fullscreen_on_screen(&ids(&["a"]), &fullscreen, &[]),
            (ids(&["a"]), Some(true))
        );
        // Nothing changed: no new notice.
        assert_eq!(
            fullscreen_on_screen(&ids(&["a"]), &fullscreen, &ids(&["a"])),
            (ids(&["a"]), None)
        );
        // Switched to b (not fullscreen): the notice goes.
        assert_eq!(
            fullscreen_on_screen(&ids(&["b"]), &fullscreen, &ids(&["a"])),
            (ids(&[]), Some(false))
        );
        // Back to a, still fullscreen: the notice shows again.
        assert_eq!(
            fullscreen_on_screen(&ids(&["a"]), &fullscreen, &[]),
            (ids(&["a"]), Some(true))
        );
        // From a straight to c, also fullscreen: c gets its own notice.
        assert_eq!(
            fullscreen_on_screen(&ids(&["c"]), &fullscreen, &ids(&["a"])),
            (ids(&["c"]), Some(true))
        );
        // Split view a | b, then a leaves fullscreen: nothing on screen is fullscreen.
        assert_eq!(
            fullscreen_on_screen(&ids(&["a", "b"]), &HashSet::new(), &ids(&["a"])),
            (ids(&[]), Some(false))
        );
        // Nothing fullscreen before or after: nothing to tell the chrome.
        assert_eq!(
            fullscreen_on_screen(&ids(&["b"]), &fullscreen, &[]),
            (ids(&[]), None)
        );
    }

    #[test]
    fn only_a_user_action_revives_a_tab_whose_browser_died() {
        let id = || "t1".to_string();
        let revived = |command: Command, effect: Effect| revived_tab(&command, &effect);
        assert_eq!(
            revived(Command::ActivateTab { tab_id: id() }, Effect::SendState),
            Some(id())
        );
        assert_eq!(
            revived(Command::Reload, Effect::Reload { tab_id: id() }),
            Some(id())
        );
        assert_eq!(
            revived(Command::GoBack, Effect::GoBack { tab_id: id() }),
            Some(id())
        );
        assert_eq!(
            revived(Command::GoForward, Effect::GoForward { tab_id: id() }),
            Some(id())
        );
        assert_eq!(
            revived(
                Command::Navigate {
                    input: "a.example".into()
                },
                Effect::Load {
                    tab_id: id(),
                    url: "https://a.example/".into()
                }
            ),
            Some(id())
        );
        // Not user actions on that tab: layout, state-only changes, DevTools.
        assert_eq!(
            revived(
                Command::ContentBounds {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0
                },
                Effect::ContentBounds {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0
                }
            ),
            None
        );
        assert_eq!(
            revived(Command::SetCompact { compact: true }, Effect::SendState),
            None
        );
        assert_eq!(
            revived(Command::OpenDevTools, Effect::OpenDevTools { tab_id: id() }),
            None
        );
    }

    #[test]
    fn visible_tabs_without_a_page_open_unless_their_browser_died() {
        let visible = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let has_page = HashSet::from(["a".to_string()]);
        let dead = HashSet::from(["b".to_string()]);
        assert_eq!(
            tabs_to_open(&visible, |id| has_page.contains(id), &dead),
            ["c".to_string()]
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

    #[test]
    fn dialogs_show_the_frame_origin_or_the_tab_address() {
        let alert = dialog_request(
            DialogKind::Prompt,
            "https://frame.example/x",
            "https://tab.example/",
            "Name?",
            "Ada",
        );
        assert_eq!(
            alert,
            DialogRequest {
                kind: ChromeDialogKind::Prompt,
                url: "https://frame.example/x".into(),
                page_url: "https://tab.example/".into(),
                message: "Name?".into(),
                default_prompt: "Ada".into(),
            }
        );
        let leave = dialog_request(
            DialogKind::BeforeUnload { reload: true },
            "",
            "https://tab.example/",
            "",
            "",
        );
        assert_eq!(leave.kind, ChromeDialogKind::Leave { reload: true });
        assert_eq!(leave.url, "https://tab.example/");
    }

    #[test]
    fn a_dialog_without_a_frame_url_shows_no_tab_address_unless_leave_site() {
        for kind in [DialogKind::Alert, DialogKind::Confirm, DialogKind::Prompt] {
            let request = dialog_request(kind, "", "https://tab.example/", "x", "");
            assert_eq!(
                request.url, "",
                "{kind:?}: the chrome shows a neutral label"
            );
            assert_eq!(request.page_url, "https://tab.example/");
        }
    }

    #[test]
    fn pending_dialogs_of_tabs_no_longer_in_the_state_are_dropped() {
        let (state, ids) = with_tabs(&["a.example", "b.example"]);
        let mut pending: HashMap<String, u32> =
            HashMap::from([(ids[0].clone(), 1), ("gone".to_owned(), 2)]);
        retain_open_tabs(&mut pending, &state);
        assert_eq!(pending, HashMap::from([(ids[0].clone(), 1)]));
    }

    #[test]
    fn leave_site_shows_and_keys_on_the_page_that_asks_not_the_typed_target() {
        // On a.example the user types b.example: the model already shows the target...
        let (mut state, ids) = with_tabs(&["a.example"]);
        state
            .apply(Command::Navigate {
                input: "b.example".into(),
            })
            .unwrap();
        assert_eq!(state.tab_mut(&ids[0]).unwrap().url, "https://b.example/");
        // ...but a.example's beforeunload asks: CEF reports its main frame URL.
        let leave = dialog_request(
            DialogKind::BeforeUnload { reload: false },
            "",
            "https://a.example/",
            "",
            "",
        );
        assert_eq!(leave.url, "https://a.example/");
        assert_eq!(leave.page_url, "https://a.example/");
    }
}
