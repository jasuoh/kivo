//! Command bar logic without UI: which suggestions a query produces and which
//! `suvo_model::Command` each one sends.

use std::collections::{HashMap, HashSet};

use suvo_model::{
    Command, HistoryMatch, HistoryRange, Icon, Space, Split, State, Tab, resolve_input,
};

/// Why the command bar was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarMode {
    /// Ctrl+L: the typed input replaces the active tab's page.
    Navigate,
    /// Ctrl+T: the typed input opens in a new tab.
    NewTab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionKind {
    Open,
    Search,
    Tab,
    Bookmark,
    History,
    Action,
}

impl SuggestionKind {
    /// What the row is, in words (shown next to tabs, bookmarks and history, and read out).
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Search => "Search",
            Self::Tab => "Tab",
            Self::Bookmark => "Bookmark",
            Self::History => "History",
            Self::Action => "Action",
        }
    }
}

/// At most this many bookmark rows, so actions still fit below them.
pub const BOOKMARK_ROWS: usize = 3;

/// At most this many history rows.
pub const HISTORY_ROWS: usize = 3;

/// One row of the command bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub kind: SuggestionKind,
    /// Plain text, already sanitized.
    pub label: String,
    /// Secondary plain text (URL of a tab, shortcut of an action).
    pub detail: String,
    pub command: Command,
}

const SPACE_ICONS: [Icon; 8] = [
    Icon::Home,
    Icon::Work,
    Icon::Code,
    Icon::Star,
    Icon::Heart,
    Icon::Book,
    Icon::Music,
    Icon::Globe,
];

/// The command for "New space": the next name, colour (from the theme's cycle) and icon, with
/// its own logins (`isolated`) or the shared ones.
pub fn new_space_command(state: &State, palette: &[String], isolated: bool) -> Command {
    let n = state.spaces.len();
    Command::NewSpace {
        name: format!("Space {}", n + 1),
        color: palette[n % palette.len()].clone(),
        icon: SPACE_ICONS[n % SPACE_ICONS.len()],
        isolated,
    }
}

/// Open tabs listed before the search row.
const NAMED_TAB_ROWS: usize = 3;

/// Whether a tab's title or host starts with `needle` (lower case). One letter is no name, and
/// neither is the address a tab without a title shows.
fn names_tab(needle: &str, title: &str, address: &str) -> bool {
    let host = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = host.strip_prefix("www.").unwrap_or(host);
    needle.chars().nth(1).is_some()
        && (host.starts_with(needle)
            || (title != address && title.to_lowercase().starts_with(needle)))
}

/// The suggestions for `query`, best first, at most `limit`.
///
/// Order: what was typed (open it as a URL or search for it; up to [`NAMED_TAB_ROWS`] other tabs
/// whose title or host starts with it come before a search), matching open tabs of every space, the active space's matching bookmarks, then `history` (the active space's matches,
/// best first), each URL once, then matching actions, then "Split with …" for the active
/// space's other tabs when the query starts with "split" (first if it starts with "split with").
/// An empty query lists the active
/// space's tabs and all actions. Bookmark and history rows only ever open their URL: page
/// titles are labels, never commands (Trust).
///
/// `filter_lists` is the detail of "Update filter lists" ([`crate::Chrome::set_filter_lists`]).
///
/// Tabs are listed and matched by what the sidebar shows for them ([`tab_label`],
/// [`shown_url`]; `openers` as there), and no row shows a URL's user info.
#[allow(clippy::too_many_arguments)]
pub fn suggestions(
    query: &str,
    mode: BarMode,
    state: &State,
    openers: &HashMap<String, String>,
    history: &[HistoryMatch],
    filter_lists: &str,
    palette: &[String],
    title_max_chars: usize,
    limit: usize,
) -> Vec<Suggestion> {
    let query = query.trim();
    let needle = query.to_lowercase();
    let mut out = Vec::new();

    if !query.is_empty() {
        let url = resolve_input(query, state.search_engine);
        let (kind, label) = if url == state.search_engine.search_url(query) {
            (
                SuggestionKind::Search,
                format!(
                    "Search for \u{201c}{}\u{201d}",
                    plain(query, title_max_chars)
                ),
            )
        } else {
            (
                SuggestionKind::Open,
                plain(&without_userinfo(&url), title_max_chars),
            )
        };
        let command = match mode {
            BarMode::Navigate => Command::Navigate {
                input: query.to_owned(),
            },
            BarMode::NewTab => Command::NewTab {
                input: Some(query.to_owned()),
            },
        };
        let detail = match mode {
            BarMode::Navigate => "Enter",
            BarMode::NewTab => "New tab",
        };
        out.push(Suggestion {
            kind,
            label,
            detail: detail.into(),
            command,
        });
    }

    let active = state.spaces.iter().find(|s| s.id == state.active_space_id);
    let spaces: Vec<_> = if query.is_empty() {
        active.into_iter().collect()
    } else {
        state.spaces.iter().collect()
    };
    let mut shown: HashSet<&str> = HashSet::new();
    for tab in spaces.iter().flat_map(|s| s.pinned.iter().chain(&s.tabs)) {
        let (label, address) = (tab_label(tab, openers), shown_url(tab, openers));
        let matches = needle.is_empty()
            || label.to_lowercase().contains(&needle)
            || address.to_lowercase().contains(&needle);
        if matches {
            shown.insert(&tab.url);
            let title = plain(&label, title_max_chars);
            out.push(Suggestion {
                kind: SuggestionKind::Tab,
                label: if title.is_empty() {
                    plain(&address, title_max_chars)
                } else {
                    title
                },
                detail: plain(&address, title_max_chars),
                command: Command::ActivateTab {
                    tab_id: tab.id.clone(),
                },
            });
        }
    }

    // Someone who types the start of a tab's name wants that tab, not a search for it. An address
    // stays first: it is what was asked for.
    if out
        .first()
        .is_some_and(|s| s.kind == SuggestionKind::Search)
    {
        let current = active.and_then(|s| s.active_tab_id.as_deref());
        let (mut named, mut rest): (Vec<_>, Vec<_>) = out.into_iter().partition(|s| {
            matches!(&s.command, Command::ActivateTab { tab_id } if Some(tab_id.as_str()) != current)
                && names_tab(&needle, &s.label, &s.detail)
        });
        let more = named.split_off(named.len().min(NAMED_TAB_ROWS));
        // Below the search row, as the other tabs.
        rest.splice(1..1, more);
        named.append(&mut rest);
        out = named;
    }

    if !needle.is_empty() {
        let open = |url: &str| match mode {
            BarMode::Navigate => Command::Navigate { input: url.into() },
            BarMode::NewTab => Command::NewTab {
                input: Some(url.into()),
            },
        };
        let marks = active
            .into_iter()
            .flat_map(|s| s.bookmarks.iter())
            .filter(|b| {
                b.title.to_lowercase().contains(&needle) || b.url.to_lowercase().contains(&needle)
            })
            .map(|b| (SuggestionKind::Bookmark, b.url.as_str(), b.title.as_str()));
        let visits = history
            .iter()
            .map(|h| (SuggestionKind::History, h.url.as_str(), h.title.as_str()));
        // The caps count rows shown: URLs already listed do not use them up.
        let (mut n_marks, mut n_visits) = (0, 0);
        for (kind, url, title) in marks.chain(visits) {
            let n = match kind {
                SuggestionKind::Bookmark => (&mut n_marks, BOOKMARK_ROWS),
                _ => (&mut n_visits, HISTORY_ROWS),
            };
            if *n.0 == n.1 || !shown.insert(url) {
                continue;
            }
            *n.0 += 1;
            let address = plain(&without_userinfo(url), title_max_chars);
            // An untitled page is recorded with its URL as the title.
            let title = if title == url {
                String::new()
            } else {
                plain(title, title_max_chars)
            };
            out.push(Suggestion {
                kind,
                label: if title.is_empty() {
                    address.clone()
                } else {
                    title
                },
                detail: address,
                command: open(url),
            });
        }
    }

    let active_tab = active.and_then(|s| {
        let id = s.active_tab_id.as_deref()?;
        s.pinned.iter().chain(&s.tabs).find(|t| t.id == id)
    });
    let has_tab = active_tab.is_some();
    // Bookmark and history actions only for typed input: the empty bar stays short.
    let typed = !needle.is_empty();
    let web_page = active_tab
        .filter(|t| typed && (t.url.starts_with("https://") || t.url.starts_with("http://")));
    let bookmarked = web_page.is_some_and(|t| state.is_bookmarked(&state.active_space_id, &t.url));
    let recording = active.is_none_or(|s| s.history);
    let split = active.and_then(|s| s.split.as_ref()).is_some();
    let clear = |range| Command::ClearHistory { range };
    let blocking = state.shield.enabled;
    let site = web_page.and_then(|t| suvo_model::shield_site(&t.url));
    let site_on = site
        .as_ref()
        .is_none_or(|s| !state.shield.off_sites.contains(s));
    let site_blocking = format!(
        "Turn {} blocking on {}",
        if site_on { "off" } else { "on" },
        plain(site.as_deref().unwrap_or_default(), title_max_chars),
    );
    let actions = [
        (
            "New space",
            "Its own logins",
            new_space_command(state, palette, true),
            true,
        ),
        (
            "New space with shared logins",
            "",
            new_space_command(state, palette, false),
            typed,
        ),
        (
            "Toggle compact mode",
            "Ctrl+S",
            Command::SetCompact {
                compact: !state.compact,
            },
            true,
        ),
        (
            "Reopen closed tab",
            "Ctrl+Shift+T",
            Command::ReopenTab,
            state
                .closed
                .iter()
                .any(|c| c.space_id == state.active_space_id),
        ),
        ("Print", "Ctrl+P", Command::Print, typed && has_tab),
        (
            "Open DevTools",
            "",
            Command::OpenDevTools,
            has_tab && state.developer_mode,
        ),
        (
            "Leave split view",
            "",
            Command::Split { split: None },
            split,
        ),
        (
            "Bookmark this tab",
            "Ctrl+D",
            Command::ToggleBookmark,
            web_page.is_some() && !bookmarked,
        ),
        (
            "Remove bookmark",
            "Ctrl+D",
            Command::ToggleBookmark,
            bookmarked,
        ),
        (
            "Turn history off for this space",
            "",
            Command::SetHistory { enabled: false },
            typed && recording,
        ),
        (
            "Turn history on for this space",
            "",
            Command::SetHistory { enabled: true },
            typed && !recording,
        ),
        (
            "Clear history of the last hour",
            "",
            clear(HistoryRange::LastHour),
            typed,
        ),
        (
            "Clear history of the last day",
            "",
            clear(HistoryRange::LastDay),
            typed,
        ),
        (
            "Clear all history of this space",
            "",
            clear(HistoryRange::All),
            typed,
        ),
        if state.glass {
            (
                "Turn off window transparency",
                "",
                Command::SetGlass { enabled: false },
                typed,
            )
        } else {
            (
                "Turn on window transparency",
                "",
                Command::SetGlass { enabled: true },
                typed,
            )
        },
        (
            "Clear cookies and site data of this space",
            "",
            Command::ClearSiteData {
                space_id: state.active_space_id.clone(),
            },
            typed,
        ),
        (
            "Delete this space",
            "",
            Command::DeleteSpace {
                space_id: state.active_space_id.clone(),
            },
            typed && state.spaces.len() > 1,
        ),
        ("Settings", "Ctrl+,", Command::OpenSettings, true),
        // The settings list the browsers it can come from (#101).
        (
            "Import bookmarks and history",
            "Settings",
            Command::OpenSettings,
            typed,
        ),
        (
            "Update filter lists",
            filter_lists,
            Command::UpdateFilterLists,
            typed,
        ),
        ("Open crash note", "", Command::OpenCrashNote, typed),
        (
            &site_blocking,
            "",
            Command::SetSiteShield {
                site: site.clone().unwrap_or_default(),
                enabled: !site_on,
            },
            blocking && site.is_some(),
        ),
        if blocking {
            (
                "Turn off blocking everywhere",
                "",
                Command::SetShield { enabled: false },
                typed,
            )
        } else {
            (
                "Turn on blocking",
                "",
                Command::SetShield { enabled: true },
                typed,
            )
        },
        if state.vim_mode {
            (
                "Turn off Vim mode",
                "",
                Command::SetVimMode { enabled: false },
                typed,
            )
        } else {
            (
                "Turn on Vim mode",
                "",
                Command::SetVimMode { enabled: true },
                typed,
            )
        },
        // The protected content setting (#89); takes effect at the next start.
        if state.protected_content {
            (
                "Turn off protected content (DRM)",
                "",
                Command::SetProtectedContent { enabled: false },
                true,
            )
        } else {
            (
                "Allow protected content (DRM)",
                "",
                Command::SetProtectedContent { enabled: true },
                true,
            )
        },
    ];
    for (label, detail, command, available) in actions {
        if available && label.to_lowercase().contains(&needle) {
            out.push(Suggestion {
                kind: SuggestionKind::Action,
                label: label.into(),
                detail: detail.into(),
                command,
            });
        }
    }

    if let Some(space) = active
        && let Some(current) = space.active_tab_id.as_deref()
        // A split view of two other tabs is not on screen: a new one takes its place.
        && !in_split(space, current)
        && let Some(rest) = split_query(&needle)
    {
        for tab in space.pinned.iter().chain(&space.tabs) {
            let label = tab_label(tab, openers);
            let matches = tab.id != current
                && (label.to_lowercase().contains(rest)
                    || shown_url(tab, openers).to_lowercase().contains(rest));
            if matches {
                let title = plain(&label, title_max_chars);
                out.push(Suggestion {
                    kind: SuggestionKind::Action,
                    label: format!("Split with {title}"),
                    detail: String::new(),
                    command: Command::Split {
                        split: Some(Split {
                            left: current.to_owned(),
                            right: tab.id.clone(),
                            ratio: 0.5,
                        }),
                    },
                });
            }
        }
    }

    // Asked for in full ([`SPLIT_WITH`]), the tabs to split with come before a search for it.
    // The search stays within reach.
    if needle == "split with" || needle.starts_with("split with ") {
        let (mut tabs, rest): (Vec<_>, Vec<_>) = out
            .into_iter()
            .partition(|s| matches!(s.command, Command::Split { split: Some(_) }));
        tabs.truncate(limit.saturating_sub(1));
        tabs.extend(rest);
        out = tabs;
    }

    // Enter runs the first row.
    let typed = [SuggestionKind::Open, SuggestionKind::Search];
    for row in out.iter_mut().skip(1).filter(|s| typed.contains(&s.kind)) {
        if row.detail == "Enter" {
            row.detail.clear();
        }
    }

    out.truncate(limit);
    out
}

/// What the split view button types into the command bar.
pub(crate) const SPLIT_WITH: &str = "Split with ";

/// For a lowercase query that asks for split view (at least "spl": "split", "split with ex",
/// "split ex"),
/// the words that filter the tabs; `None` for any other query.
fn split_query(needle: &str) -> Option<&str> {
    // "s" and "sp" match too much; "spl" is where the intent shows.
    if needle.len() < 3 {
        return None;
    }
    if "split with".starts_with(needle) {
        return Some("");
    }
    let rest = needle.strip_prefix("split")?;
    let rest = rest.trim_start();
    Some(rest.strip_prefix("with ").unwrap_or(rest).trim())
}

/// Whether the tab is one of the two in its space's split view, on screen or not.
pub(crate) fn in_split(space: &Space, tab_id: &str) -> bool {
    let split = space.split.as_ref();
    split.is_some_and(|s| s.left == tab_id || s.right == tab_id)
}

/// `url` without its user info (`https://bank@evil.example/` shows as
/// `https://evil.example/`), so it cannot pose as another site; unparsable text unchanged.
pub fn without_userinfo(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed) if !parsed.username().is_empty() || parsed.password().is_some() => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.into()
        }
        _ => url.to_owned(),
    }
}

/// The address a tab shows: the opener's origin for a popup that still shows the empty page its
/// opener can write (`openers`: tab id to origin), whatever it asked for; otherwise the tab's
/// URL without user info.
pub(crate) fn shown_url(tab: &Tab, openers: &HashMap<String, String>) -> String {
    match openers.get(&tab.id) {
        Some(origin) => origin.clone(),
        None => without_userinfo(&tab.url),
    }
}

/// A tab's label: its title, or its shown address while it has no title of its own. Such a
/// popup always shows its opener's origin: the opener writes its title too.
pub(crate) fn tab_label(tab: &Tab, openers: &HashMap<String, String>) -> String {
    if openers.contains_key(&tab.id) || tab.title.is_empty() || tab.title == tab.url {
        shown_url(tab, openers)
    } else {
        tab.title.clone()
    }
}

/// Page-supplied text made safe to show: control and bidi-override characters removed,
/// whitespace collapsed, and at most `max_chars` characters (with an ellipsis when cut).
pub fn plain(text: &str, max_chars: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !is_bidi_control(*c))
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let mut cut: String = collapsed
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect();
    cut.push('\u{2026}');
    cut
}

fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use suvo_model::Bookmark;

    fn palette() -> Vec<String> {
        vec!["#4f9d8a".into(), "#d0894b".into()]
    }

    /// [`super::suggestions`] without `about:blank` popups.
    fn suggestions(
        query: &str,
        mode: BarMode,
        state: &State,
        history: &[HistoryMatch],
        palette: &[String],
        title_max_chars: usize,
        limit: usize,
    ) -> Vec<Suggestion> {
        let none = HashMap::new();
        super::suggestions(
            query,
            mode,
            state,
            &none,
            history,
            "",
            palette,
            title_max_chars,
            limit,
        )
    }

    #[test]
    fn the_filter_lists_are_updated_from_the_command_bar() {
        let rows = |query| {
            super::suggestions(
                query,
                BarMode::Navigate,
                &State::default(),
                &HashMap::new(),
                &[],
                "Last updated 2026-12-20",
                &palette(),
                200,
                8,
            )
        };
        for query in ["update", "filter lists"] {
            let s = rows(query);
            let row = s.iter().find(|s| s.label == "Update filter lists");
            let row = row.unwrap_or_else(|| panic!("{query}: {s:?}"));
            assert_eq!(row.detail, "Last updated 2026-12-20");
            assert_eq!(row.command, Command::UpdateFilterLists);
        }
        assert!(
            commands(&rows(""))
                .iter()
                .all(|c| *c != Command::UpdateFilterLists),
            "the empty bar stays short"
        );
    }

    #[test]
    fn the_crash_note_opens_from_the_command_bar() {
        let has = |query| {
            commands(&suggestions(
                query,
                BarMode::Navigate,
                &State::default(),
                &[],
                &palette(),
                200,
                8,
            ))
            .contains(&Command::OpenCrashNote)
        };
        assert!(has("crash") && !has(""));
    }

    fn state_with_tabs() -> State {
        let mut state = State::default();
        for (url, title) in [
            ("https://rust-lang.org/", "Rust Programming Language"),
            ("https://example.com/", "Example Domain"),
        ] {
            state.spaces[0].tabs.push(Tab {
                id: url.into(),
                url: url.into(),
                title: title.into(),
                favicon: None,
                loading: false,
            });
        }
        state.spaces[0].active_tab_id = Some("https://example.com/".into());
        state
    }

    fn commands(s: &[Suggestion]) -> Vec<Command> {
        s.iter().map(|s| s.command.clone()).collect()
    }

    #[test]
    fn typed_url_navigates_in_navigate_mode() {
        let s = suggestions(
            "example.org",
            BarMode::Navigate,
            &State::default(),
            &[],
            &palette(),
            200,
            8,
        );
        assert_eq!(s[0].kind, SuggestionKind::Open);
        assert_eq!(s[0].label, "https://example.org/");
        assert_eq!(
            s[0].command,
            Command::Navigate {
                input: "example.org".into()
            }
        );
    }

    #[test]
    fn typed_words_search_in_a_new_tab_in_new_tab_mode() {
        let s = suggestions(
            "privacy browser",
            BarMode::NewTab,
            &State::default(),
            &[],
            &palette(),
            200,
            8,
        );
        assert_eq!(s[0].kind, SuggestionKind::Search);
        assert_eq!(s[0].label, "Search for \u{201c}privacy browser\u{201d}");
        assert_eq!(
            s[0].command,
            Command::NewTab {
                input: Some("privacy browser".into())
            }
        );
    }

    #[test]
    fn a_closed_tab_of_the_active_space_can_be_reopened() {
        let mut state = state_with_tabs();
        let offered = |state: &State| {
            let s = suggestions("reopen", BarMode::Navigate, state, &[], &palette(), 200, 8);
            s.into_iter().find(|s| s.command == Command::ReopenTab)
        };
        assert_eq!(offered(&state), None);
        let tab_id = "https://rust-lang.org/".into();
        state.apply(Command::CloseTab { tab_id }).unwrap();
        let row = offered(&state).unwrap();
        assert_eq!(
            (row.label.as_str(), row.detail.as_str()),
            ("Reopen closed tab", "Ctrl+Shift+T")
        );
        state.closed[0].space_id = "another".into();
        assert_eq!(offered(&state), None);
    }

    #[test]
    fn matching_tabs_and_actions_follow_the_input() {
        let state = state_with_tabs();
        let s = suggestions("rust", BarMode::Navigate, &state, &[], &palette(), 200, 8);
        assert_eq!(
            commands(&s)[0],
            Command::ActivateTab {
                tab_id: "https://rust-lang.org/".into()
            }
        );
        assert_eq!(s.len(), 2, "{s:?}");

        let s = suggestions("space", BarMode::Navigate, &state, &[], &palette(), 200, 8);
        assert!(s.iter().any(|s| s.label == "New space"), "{s:?}");
    }

    #[test]
    fn a_tab_named_by_the_input_comes_before_the_search() {
        // example.com is the active tab.
        let state = state_with_tabs();
        let first =
            |query: &str, mode| suggestions(query, mode, &state, &[], &palette(), 200, 8)[0].kind;
        for mode in [BarMode::Navigate, BarMode::NewTab] {
            for query in ["ru", "Rust", "rust prog", "rust-lang"] {
                assert_eq!(first(query, mode), SuggestionKind::Tab, "{query}");
            }
            // Inside the title, one letter, more than the title says, and the tab one is on.
            for query in ["program", "r", "rust async", "exam", "https"] {
                assert_eq!(first(query, mode), SuggestionKind::Search, "{query}");
            }
            // An address is what was asked for.
            assert_eq!(first("rust-lang.org", mode), SuggestionKind::Open);
        }
        let s = suggestions("rust", BarMode::Navigate, &state, &[], &palette(), 200, 8);
        assert_eq!(s[1].kind, SuggestionKind::Search, "one key further");
        // The scheme is no name of a tab without a title, its host is.
        let mut state = state_with_tabs();
        state.spaces[0].tabs[0].title = String::new();
        let first =
            |query| suggestions(query, BarMode::NewTab, &state, &[], &palette(), 200, 8)[0].kind;
        assert_eq!(first("https"), SuggestionKind::Search);
        assert_eq!(first("rust"), SuggestionKind::Tab);
    }

    #[test]
    fn at_most_three_tabs_come_before_the_search() {
        let mut state = state_with_tabs();
        for n in 1..=5 {
            let mut tab = state.spaces[0].tabs[0].clone();
            tab.id = format!("{n}");
            tab.title = format!("Notes {n}");
            state.spaces[0].tabs.push(tab);
        }
        let s = suggestions("notes", BarMode::NewTab, &state, &[], &palette(), 200, 8);
        let labels: Vec<_> = s.iter().map(|s| s.label.as_str()).collect();
        let search = "Search for \u{201c}notes\u{201d}";
        assert_eq!(
            labels,
            [
                "Notes 1", "Notes 2", "Notes 3", search, "Notes 4", "Notes 5"
            ]
        );
    }

    #[test]
    fn empty_query_lists_tabs_and_actions() {
        let state = state_with_tabs();
        let s = suggestions("", BarMode::NewTab, &state, &[], &palette(), 200, 8);
        let labels: Vec<_> = s.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Rust Programming Language",
                "Example Domain",
                "New space",
                "Toggle compact mode",
                "Settings",
                "Allow protected content (DRM)"
            ]
        );
        let s = suggestions("", BarMode::NewTab, &state, &[], &palette(), 200, 2);
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn vim_mode_is_switched_on_and_off_in_the_command_bar() {
        for (vim_mode, label) in [(false, "Turn on Vim mode"), (true, "Turn off Vim mode")] {
            let state = State {
                vim_mode,
                ..Default::default()
            };
            let s = suggestions("vim", BarMode::Navigate, &state, &[], &palette(), 200, 8);
            assert_eq!(s.last().unwrap().label, label);
            let enabled = !vim_mode;
            assert_eq!(s.last().unwrap().command, Command::SetVimMode { enabled });
        }
    }

    #[test]
    fn protected_content_is_switched_on_and_off_in_the_command_bar() {
        let mut state = State::default();
        let s = suggestions("drm", BarMode::Navigate, &state, &[], &palette(), 200, 8);
        assert_eq!(s.last().unwrap().label, "Allow protected content (DRM)");
        assert_eq!(
            s.last().unwrap().command,
            Command::SetProtectedContent { enabled: true }
        );
        state.protected_content = true;
        let s = suggestions(
            "protected",
            BarMode::Navigate,
            &state,
            &[],
            &palette(),
            200,
            8,
        );
        assert_eq!(s.last().unwrap().label, "Turn off protected content (DRM)");
        assert_eq!(
            s.last().unwrap().command,
            Command::SetProtectedContent { enabled: false }
        );
    }

    #[test]
    fn window_transparency_is_switched_in_the_command_bar() {
        let mut state = State::default();
        for (glass, label) in [
            (true, "Turn off window transparency"),
            (false, "Turn on window transparency"),
        ] {
            state.glass = glass;
            let s = suggestions(
                "transparency",
                BarMode::Navigate,
                &state,
                &[],
                &palette(),
                200,
                8,
            );
            assert_eq!(s.last().unwrap().label, label);
            assert_eq!(
                s.last().unwrap().command,
                Command::SetGlass { enabled: !glass }
            );
        }
    }

    #[test]
    fn devtools_need_developer_mode_and_an_active_tab() {
        let offered = |state: &State| {
            suggestions(
                "devtools",
                BarMode::Navigate,
                state,
                &[],
                &palette(),
                200,
                8,
            )
            .iter()
            .any(|s| s.command == Command::OpenDevTools)
        };
        let mut state = state_with_tabs();
        assert!(!offered(&state), "Everyday mode");
        state.developer_mode = true;
        assert!(offered(&state));
        let without_tab = State {
            developer_mode: true,
            ..State::default()
        };
        assert!(!offered(&without_tab));
    }

    #[test]
    fn a_search_row_names_a_search_only() {
        let kind = |query: &str, search_engine| {
            let state = State {
                search_engine,
                ..State::default()
            };
            suggestions(query, BarMode::Navigate, &state, &[], &palette(), 200, 8)[0].kind
        };
        for engine in suvo_model::SearchEngine::ALL {
            assert_eq!(kind("rust gpui", engine), SuggestionKind::Search);
            // The address of a search is an address.
            assert_eq!(kind(&engine.search_url("a"), engine), SuggestionKind::Open);
        }
    }

    #[test]
    fn compact_action_toggles() {
        let state = State {
            compact: true,
            ..State::default()
        };
        let s = suggestions(
            "compact",
            BarMode::Navigate,
            &state,
            &[],
            &palette(),
            200,
            8,
        );
        assert_eq!(
            s.last().unwrap().command,
            Command::SetCompact { compact: false }
        );
    }

    #[test]
    fn split_with_lists_the_other_tabs_of_the_active_space() {
        let state = state_with_tabs();
        let s = suggestions("split", BarMode::Navigate, &state, &[], &palette(), 200, 8);
        let split: Vec<_> = s.iter().filter(|s| s.label.starts_with("Split")).collect();
        assert_eq!(split.len(), 1, "{s:?}");
        assert_eq!(split[0].label, "Split with Rust Programming Language");
        assert_eq!(
            split[0].command,
            Command::Split {
                split: Some(Split {
                    left: "https://example.com/".into(),
                    right: "https://rust-lang.org/".into(),
                    ratio: 0.5,
                })
            }
        );
        // Words after "split" (or "split with") filter the tabs; the active tab never shows.
        for query in ["split with rust", "Split rust", "spl"] {
            let s = suggestions(query, BarMode::Navigate, &state, &[], &palette(), 200, 8);
            let n = s
                .iter()
                .filter(|s| matches!(s.command, Command::Split { .. }))
                .count();
            assert_eq!(n, 1, "{query}: {s:?}");
        }
        let s = suggestions(
            "split example",
            BarMode::Navigate,
            &state,
            &[],
            &palette(),
            200,
            8,
        );
        assert!(
            s.iter()
                .all(|s| !matches!(s.command, Command::Split { .. }))
        );
        // Too short, or other words: no split rows.
        for query in ["s", "sp"] {
            let s = suggestions(query, BarMode::Navigate, &state, &[], &palette(), 200, 8);
            assert!(
                s.iter()
                    .all(|s| !matches!(s.command, Command::Split { .. })),
                "{query}"
            );
        }
        let s = suggestions("rust", BarMode::Navigate, &state, &[], &palette(), 200, 8);
        assert!(
            s.iter()
                .all(|s| !matches!(s.command, Command::Split { .. }))
        );
        // Without an active tab there is nothing to split.
        let mut none = state_with_tabs();
        none.spaces[0].active_tab_id = None;
        let s = suggestions("split", BarMode::Navigate, &none, &[], &palette(), 200, 8);
        assert!(
            s.iter()
                .all(|s| !matches!(s.command, Command::Split { .. }))
        );
    }

    #[test]
    fn split_with_comes_first_and_leaves_the_search_in_reach() {
        let mut state = state_with_tabs();
        for n in 0..12 {
            let input = Some(format!("n{n}.example"));
            state.apply(Command::NewTab { input }).unwrap();
        }
        let rows = |q| suggestions(q, BarMode::Navigate, &state, &[], &palette(), 200, 8);
        let is_split = |s: &Suggestion| matches!(s.command, Command::Split { .. });
        let s = rows(SPLIT_WITH);
        assert_eq!(s.len(), 8);
        assert!(s[..7].iter().all(is_split) && s[7].kind == SuggestionKind::Search);
        assert_eq!(s[7].detail, "", "Enter runs the first row");
        assert!(is_split(&rows("split with n3")[0]));
        // A split view of two other tabs is not on screen: it does not matter.
        let mut hidden = state.clone();
        hidden.spaces[0].split = Some(Split {
            left: state.spaces[0].tabs[0].id.clone(),
            right: state.spaces[0].tabs[1].id.clone(),
            ratio: 0.5,
        });
        let s = suggestions(
            SPLIT_WITH,
            BarMode::Navigate,
            &hidden,
            &[],
            &palette(),
            200,
            8,
        );
        assert!(is_split(&s[0]) && s[0].label != "Leave split view");
        // Other words are a search.
        for query in ["split without n3", "split n3", "split"] {
            assert_eq!(rows(query)[0].kind, SuggestionKind::Search, "{query}");
        }
    }

    #[test]
    fn leave_split_view_replaces_split_with_while_split() {
        let mut state = state_with_tabs();
        state.spaces[0].split = Some(Split {
            left: "https://example.com/".into(),
            right: "https://rust-lang.org/".into(),
            ratio: 0.5,
        });
        let s = suggestions("split", BarMode::Navigate, &state, &[], &palette(), 200, 8);
        let split: Vec<_> = s
            .iter()
            .filter(|s| matches!(s.command, Command::Split { .. }))
            .collect();
        assert_eq!(split.len(), 1, "{s:?}");
        assert_eq!(split[0].label, "Leave split view");
        assert_eq!(split[0].command, Command::Split { split: None });
    }

    #[test]
    fn new_space_cycles_names_colours_and_icons() {
        let mut state = State::default();
        assert_eq!(
            new_space_command(&state, &palette(), true),
            Command::NewSpace {
                name: "Space 2".into(),
                color: "#d0894b".into(),
                icon: Icon::Work,
                isolated: true,
            }
        );
        state
            .apply(new_space_command(&state, &palette(), true))
            .unwrap();
        assert_eq!(
            new_space_command(&state, &palette(), true),
            Command::NewSpace {
                name: "Space 3".into(),
                color: "#4f9d8a".into(),
                icon: Icon::Code,
                isolated: true,
            }
        );
    }

    fn history(urls: &[(&str, &str)]) -> Vec<HistoryMatch> {
        urls.iter()
            .map(|(url, title)| HistoryMatch {
                url: (*url).into(),
                title: (*title).into(),
            })
            .collect()
    }

    fn bookmark(state: &mut State, url: &str, title: &str) {
        std::sync::Arc::make_mut(&mut state.spaces[0].bookmarks).push(Bookmark {
            id: format!("b-{url}"),
            url: url.into(),
            title: title.into(),
        });
    }

    #[test]
    fn ranks_open_tabs_then_bookmarks_then_history_without_duplicates() {
        let mut state = state_with_tabs();
        bookmark(&mut state, "https://docs.rs/", "Rust docs");
        bookmark(&mut state, "https://rust-lang.org/", "Rust (also open)");
        let found = history(&[
            ("https://rust-lang.org/", "Rust"),
            ("https://docs.rs/", "Rust docs"),
            ("https://crates.io/", "Rust crates"),
        ]);
        let s = suggestions(
            "rust",
            BarMode::Navigate,
            &state,
            &found,
            &palette(),
            200,
            8,
        );
        let rows: Vec<_> = s.iter().map(|s| (s.kind, s.detail.as_str())).collect();
        assert_eq!(
            rows[..4],
            [
                (SuggestionKind::Tab, "https://rust-lang.org/"),
                (SuggestionKind::Search, ""),
                (SuggestionKind::Bookmark, "https://docs.rs/"),
                (SuggestionKind::History, "https://crates.io/"),
            ],
            "{s:?}"
        );
        assert_eq!(s[2].label, "Rust docs");
        assert_eq!(
            s[2].command,
            Command::Navigate {
                input: "https://docs.rs/".into()
            }
        );
        let s = suggestions("rust", BarMode::NewTab, &state, &found, &palette(), 200, 8);
        assert_eq!(
            s[3].command,
            Command::NewTab {
                input: Some("https://crates.io/".into())
            }
        );
        assert_eq!(SuggestionKind::Bookmark.label(), "Bookmark");
        assert_eq!(SuggestionKind::History.label(), "History");
    }

    #[test]
    fn duplicates_do_not_use_up_the_history_rows() {
        let state = state_with_tabs();
        let found = history(&[
            ("https://rust-lang.org/", "Rust"),
            ("https://rust-lang.org/", "Rust again"),
            ("https://a.example/", "Rust a"),
            ("https://b.example/", "Rust b"),
            ("https://c.example/", "Rust c"),
            ("https://d.example/", "Rust d"),
        ]);
        let s = suggestions(
            "rust",
            BarMode::Navigate,
            &state,
            &found,
            &palette(),
            200,
            8,
        );
        let rows: Vec<_> = s
            .iter()
            .filter(|s| s.kind == SuggestionKind::History)
            .map(|s| s.detail.as_str())
            .collect();
        assert_eq!(
            rows,
            [
                "https://a.example/",
                "https://b.example/",
                "https://c.example/"
            ]
        );
    }

    #[test]
    fn bookmarks_and_history_wait_for_typed_input() {
        let mut state = state_with_tabs();
        bookmark(&mut state, "https://docs.rs/", "Rust docs");
        let found = history(&[("https://crates.io/", "Rust crates")]);
        let s = suggestions("", BarMode::NewTab, &state, &found, &palette(), 200, 8);
        assert!(
            s.iter()
                .all(|s| !matches!(s.kind, SuggestionKind::Bookmark | SuggestionKind::History)),
            "{s:?}"
        );
    }

    #[test]
    fn a_page_title_never_becomes_a_command() {
        let mut state = state_with_tabs();
        bookmark(&mut state, "https://evil.example/", "Open DevTools\u{202e}");
        let found = history(&[("https://evil2.example/", "Toggle compact mode")]);
        for query in ["devtools", "compact"] {
            let s = suggestions(query, BarMode::Navigate, &state, &found, &palette(), 200, 8);
            for row in s.iter().filter(|s| s.kind != SuggestionKind::Action) {
                assert!(
                    matches!(row.command, Command::Navigate { .. }),
                    "{query}: {row:?}"
                );
            }
        }
        let s = suggestions(
            "devtools",
            BarMode::Navigate,
            &state,
            &found,
            &palette(),
            200,
            8,
        );
        let mark = s
            .iter()
            .find(|s| s.kind == SuggestionKind::Bookmark)
            .unwrap();
        assert_eq!(mark.label, "Open DevTools", "plain text, bidi removed");
    }

    #[test]
    fn no_row_shows_user_info() {
        const SPOOF: &str = "https://bank.example:pw@evil.example/";
        let mut state = state_with_tabs();
        for tab in &mut state.spaces[0].tabs {
            tab.url = SPOOF.into();
            tab.title = SPOOF.into();
        }
        let found = history(&[("https://bank.example:pw@evil.example/h", "")]);
        bookmark(&mut state, "https://bank.example:pw@evil.example/b", "");
        for query in ["", "evil", "split", SPOOF] {
            let s = suggestions(
                query,
                BarMode::Navigate,
                &state,
                &found,
                &palette(),
                200,
                20,
            );
            assert!(s.iter().any(|s| s.label.contains("evil.example")), "{s:?}");
            for row in s {
                assert!(!row.label.contains("bank.example"), "{query}: {row:?}");
                assert!(!row.detail.contains("bank.example"), "{query}: {row:?}");
            }
        }
        // The command still opens the stored URL.
        let s = suggestions(
            "evil",
            BarMode::Navigate,
            &state,
            &found,
            &palette(),
            200,
            20,
        );
        let mark = s.iter().find(|s| s.kind == SuggestionKind::Bookmark);
        assert_eq!(
            mark.unwrap().command,
            Command::Navigate {
                input: "https://bank.example:pw@evil.example/b".into()
            }
        );
    }

    #[test]
    fn an_about_blank_popup_is_listed_by_its_openers_origin() {
        let mut state = state_with_tabs();
        let popup = &mut state.spaces[0].tabs[0];
        // It asked for another page, but still shows what its opener wrote.
        popup.url = "https://bank.example/login".into();
        popup.title = "Sign in to your bank".into();
        let openers = HashMap::from([(popup.id.clone(), "https://opener.example".to_owned())]);
        let rows = |query: &str| {
            super::suggestions(
                query,
                BarMode::Navigate,
                &state,
                &openers,
                &[],
                "",
                &palette(),
                200,
                20,
            )
        };
        let tab = rows("opener")
            .into_iter()
            .find(|s| s.kind == SuggestionKind::Tab);
        let tab = tab.expect("found by its opener");
        assert_eq!(tab.label, "https://opener.example");
        assert_eq!(tab.detail, "https://opener.example");
        for query in ["", "split", "sign in"] {
            assert!(
                rows(query)
                    .iter()
                    .all(|s| !s.label.contains("your bank") && !s.detail.contains("your bank")),
                "{query}"
            );
        }
        assert!(
            rows("split")
                .iter()
                .any(|s| s.label == "Split with https://opener.example")
        );
    }

    #[test]
    fn bookmark_and_history_actions() {
        let import = || {
            (
                "Import bookmarks and history".to_string(),
                Command::OpenSettings,
            )
        };
        let mut state = state_with_tabs();
        let labels = |state: &State, q: &str| -> Vec<(String, Command)> {
            suggestions(q, BarMode::Navigate, state, &[], &palette(), 200, 8)
                .into_iter()
                .filter(|s| s.kind == SuggestionKind::Action)
                .map(|s| (s.label, s.command))
                .collect()
        };
        assert_eq!(
            labels(&state, "bookmark"),
            [
                ("Bookmark this tab".to_string(), Command::ToggleBookmark),
                import()
            ]
        );
        bookmark(&mut state, "https://example.com/", "Example Domain");
        assert_eq!(
            labels(&state, "bookmark"),
            [
                ("Remove bookmark".to_string(), Command::ToggleBookmark),
                import()
            ]
        );
        assert_eq!(
            labels(&state, "history"),
            [
                (
                    "Turn history off for this space".to_string(),
                    Command::SetHistory { enabled: false }
                ),
                (
                    "Clear history of the last hour".to_string(),
                    Command::ClearHistory {
                        range: HistoryRange::LastHour
                    }
                ),
                (
                    "Clear history of the last day".to_string(),
                    Command::ClearHistory {
                        range: HistoryRange::LastDay
                    }
                ),
                (
                    "Clear all history of this space".to_string(),
                    Command::ClearHistory {
                        range: HistoryRange::All
                    }
                ),
                import(),
            ]
        );
        state.spaces[0].history = false;
        assert_eq!(
            labels(&state, "turn history")[0],
            (
                "Turn history on for this space".to_string(),
                Command::SetHistory { enabled: true }
            )
        );
        // No web page in the active tab: nothing to bookmark.
        state.spaces[0].active_tab_id = None;
        assert_eq!(labels(&state, "bookmark"), [import()]);
    }

    #[test]
    fn plain_strips_controls_bidi_and_caps_length() {
        assert_eq!(plain("a\u{202e}b\u{0007}c\n d", 100), "abc d");
        assert_eq!(plain("abcdef", 4), "abc\u{2026}");
        assert_eq!(plain("abcd", 4), "abcd");
    }
}
