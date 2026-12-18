//! Command bar logic without UI: which suggestions a query produces and which
//! `browser_model::Command` each one sends.

use browser_model::{Command, DEFAULT_SEARCH_URL, Icon, Split, State, resolve_input};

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
    Action,
}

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

/// The command for "New space": the next name, colour (from the theme's cycle) and icon.
pub fn new_space_command(state: &State, palette: &[String]) -> Command {
    let n = state.spaces.len();
    Command::NewSpace {
        name: format!("Space {}", n + 1),
        color: palette[n % palette.len()].clone(),
        icon: SPACE_ICONS[n % SPACE_ICONS.len()],
    }
}

/// The suggestions for `query`, best first, at most `limit`.
///
/// Order: what was typed (open it as a URL or search for it), matching open tabs of every
/// space, matching actions, then "Split with …" for the active space's other tabs when the
/// query starts with "split". An empty query lists the active space's tabs and all actions.
pub fn suggestions(
    query: &str,
    mode: BarMode,
    state: &State,
    palette: &[String],
    title_max_chars: usize,
    limit: usize,
) -> Vec<Suggestion> {
    let query = query.trim();
    let needle = query.to_lowercase();
    let mut out = Vec::new();

    if !query.is_empty() {
        let url = resolve_input(query);
        let (kind, label) = if url.starts_with(DEFAULT_SEARCH_URL) {
            (
                SuggestionKind::Search,
                format!(
                    "Search for \u{201c}{}\u{201d}",
                    plain(query, title_max_chars)
                ),
            )
        } else {
            (SuggestionKind::Open, plain(&url, title_max_chars))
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
    for tab in spaces.iter().flat_map(|s| s.pinned.iter().chain(&s.tabs)) {
        let matches = needle.is_empty()
            || tab.title.to_lowercase().contains(&needle)
            || tab.url.to_lowercase().contains(&needle);
        if matches {
            let title = plain(&tab.title, title_max_chars);
            out.push(Suggestion {
                kind: SuggestionKind::Tab,
                label: if title.is_empty() {
                    plain(&tab.url, title_max_chars)
                } else {
                    title
                },
                detail: plain(&tab.url, title_max_chars),
                command: Command::ActivateTab {
                    tab_id: tab.id.clone(),
                },
            });
        }
    }

    let has_tab = active.is_some_and(|s| s.active_tab_id.is_some());
    let split = active.and_then(|s| s.split.as_ref()).is_some();
    let actions = [
        ("New space", "", new_space_command(state, palette), true),
        (
            "Toggle compact mode",
            "Ctrl+S",
            Command::SetCompact {
                compact: !state.compact,
            },
            true,
        ),
        ("Open DevTools", "", Command::OpenDevTools, has_tab),
        (
            "Leave split view",
            "",
            Command::Split { split: None },
            split,
        ),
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

    if let Some(space) = active.filter(|_| !split)
        && let Some(current) = space.active_tab_id.as_deref()
        && let Some(rest) = split_query(&needle)
    {
        for tab in space.pinned.iter().chain(&space.tabs) {
            let matches = tab.id != current
                && (tab.title.to_lowercase().contains(rest)
                    || tab.url.to_lowercase().contains(rest));
            if matches {
                let title = plain(
                    if tab.title.is_empty() {
                        &tab.url
                    } else {
                        &tab.title
                    },
                    title_max_chars,
                );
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

    out.truncate(limit);
    out
}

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
    Some(rest.strip_prefix("with").unwrap_or(rest).trim())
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
    use browser_model::{Split, Tab};

    fn palette() -> Vec<String> {
        vec!["#4f9d8a".into(), "#d0894b".into()]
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
    fn matching_tabs_and_actions_follow_the_input() {
        let state = state_with_tabs();
        let s = suggestions("rust", BarMode::Navigate, &state, &palette(), 200, 8);
        assert_eq!(
            commands(&s)[1],
            Command::ActivateTab {
                tab_id: "https://rust-lang.org/".into()
            }
        );
        assert_eq!(s.len(), 2, "{s:?}");

        let s = suggestions("space", BarMode::Navigate, &state, &palette(), 200, 8);
        assert_eq!(s.last().unwrap().label, "New space");
    }

    #[test]
    fn empty_query_lists_tabs_and_actions() {
        let state = state_with_tabs();
        let s = suggestions("", BarMode::NewTab, &state, &palette(), 200, 8);
        let labels: Vec<_> = s.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Rust Programming Language",
                "Example Domain",
                "New space",
                "Toggle compact mode",
                "Open DevTools",
                "Allow protected content (DRM)"
            ]
        );
        let s = suggestions("", BarMode::NewTab, &state, &palette(), 200, 2);
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn protected_content_is_switched_on_and_off_in_the_command_bar() {
        let mut state = State::default();
        let s = suggestions("drm", BarMode::Navigate, &state, &palette(), 200, 8);
        assert_eq!(s.last().unwrap().label, "Allow protected content (DRM)");
        assert_eq!(
            s.last().unwrap().command,
            Command::SetProtectedContent { enabled: true }
        );
        state.protected_content = true;
        let s = suggestions("protected", BarMode::Navigate, &state, &palette(), 200, 8);
        assert_eq!(s.last().unwrap().label, "Turn off protected content (DRM)");
        assert_eq!(
            s.last().unwrap().command,
            Command::SetProtectedContent { enabled: false }
        );
    }

    #[test]
    fn devtools_needs_an_active_tab() {
        let s = suggestions(
            "devtools",
            BarMode::Navigate,
            &State::default(),
            &palette(),
            200,
            8,
        );
        assert!(s.iter().all(|s| s.command != Command::OpenDevTools));
    }

    #[test]
    fn compact_action_toggles() {
        let state = State {
            compact: true,
            ..State::default()
        };
        let s = suggestions("compact", BarMode::Navigate, &state, &palette(), 200, 8);
        assert_eq!(
            s.last().unwrap().command,
            Command::SetCompact { compact: false }
        );
    }

    #[test]
    fn split_with_lists_the_other_tabs_of_the_active_space() {
        let state = state_with_tabs();
        let s = suggestions("split", BarMode::Navigate, &state, &palette(), 200, 8);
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
            let s = suggestions(query, BarMode::Navigate, &state, &palette(), 200, 8);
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
            let s = suggestions(query, BarMode::Navigate, &state, &palette(), 200, 8);
            assert!(
                s.iter()
                    .all(|s| !matches!(s.command, Command::Split { .. })),
                "{query}"
            );
        }
        let s = suggestions("rust", BarMode::Navigate, &state, &palette(), 200, 8);
        assert!(
            s.iter()
                .all(|s| !matches!(s.command, Command::Split { .. }))
        );
        // Without an active tab there is nothing to split.
        let mut none = state_with_tabs();
        none.spaces[0].active_tab_id = None;
        let s = suggestions("split", BarMode::Navigate, &none, &palette(), 200, 8);
        assert!(
            s.iter()
                .all(|s| !matches!(s.command, Command::Split { .. }))
        );
    }

    #[test]
    fn leave_split_view_replaces_split_with_while_split() {
        let mut state = state_with_tabs();
        state.spaces[0].split = Some(Split {
            left: "https://example.com/".into(),
            right: "https://rust-lang.org/".into(),
            ratio: 0.5,
        });
        let s = suggestions("split", BarMode::Navigate, &state, &palette(), 200, 8);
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
            new_space_command(&state, &palette()),
            Command::NewSpace {
                name: "Space 2".into(),
                color: "#d0894b".into(),
                icon: Icon::Work
            }
        );
        state.apply(new_space_command(&state, &palette())).unwrap();
        assert_eq!(
            new_space_command(&state, &palette()),
            Command::NewSpace {
                name: "Space 3".into(),
                color: "#4f9d8a".into(),
                icon: Icon::Code
            }
        );
    }

    #[test]
    fn plain_strips_controls_bidi_and_caps_length() {
        assert_eq!(plain("a\u{202e}b\u{0007}c\n d", 100), "abc d");
        assert_eq!(plain("abcdef", 4), "abc\u{2026}");
        assert_eq!(plain("abcd", 4), "abcd");
    }
}
