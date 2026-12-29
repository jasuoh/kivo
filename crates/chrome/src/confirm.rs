//! The question the chrome asks before a command that reloads a page with other logins or
//! deletes data (#10). Text only; `chrome.rs` draws it over the whole window.

use suvo_model::{Command, Space, State};

use crate::palette::plain;

/// Our own text; only space names are the user's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    pub message: String,
    /// The label of the button that runs the command.
    pub accept: &'static str,
}

/// What to ask before `command` runs; `None` runs it at once.
pub fn question(state: &State, command: &Command) -> Option<Question> {
    let find = |id: &str| state.spaces.iter().find(|s| s.id == id);
    match command {
        Command::MoveTab {
            tab_id,
            to_space_id,
            ..
        } => {
            state.space_of(tab_id)?;
            let to = find(to_space_id)?;
            if state.storage_of_tab(tab_id) == state.storage_of_space(to) {
                return None;
            }
            let to = quoted(to);
            Some(Question {
                title: format!("Move this tab to {to}?"),
                message: format!(
                    "The page reloads with the logins of {to}. What you typed on it is lost."
                ),
                accept: "Move and reload",
            })
        }
        Command::ClearSiteData { space_id } => {
            let space = find(space_id)?;
            let others = sharing(state, space);
            Some(Question {
                title: format!("Clear cookies and site data of {}?", quoted(space)),
                message: if others.is_empty() {
                    "You are logged out of every site in this space, and its open tabs reload."
                        .into()
                } else {
                    format!(
                        "This space shares its logins with {}. You are logged out of every site \
                         in all of them, and their open tabs reload.",
                        others.join(", ")
                    )
                },
                accept: "Clear data",
            })
        }
        Command::ClearBrowsingData => Some(Question {
            title: "Clear the data of all spaces?".into(),
            message: "This deletes the history, cookies and site data of every space. You are \
                      logged out of every site, all open tabs reload, and ads and trackers are \
                      blocked again on the sites where you turned that off."
                .into(),
            accept: "Clear data",
        }),
        Command::DeleteSpace { space_id } => {
            let space = find(space_id).filter(|_| state.spaces.len() > 1)?;
            let tabs = match space.pinned.len() + space.tabs.len() {
                1 => "1 tab".to_owned(),
                n => format!("{n} tabs"),
            };
            Some(Question {
                title: format!("Delete {}?", quoted(space)),
                message: if sharing(state, space).is_empty() {
                    format!("This deletes its {tabs}, bookmarks, history, logins and site data.")
                } else {
                    format!(
                        "This deletes its {tabs}, bookmarks and history. The other spaces keep \
                         the shared logins."
                    )
                },
                accept: "Delete space",
            })
        }
        _ => None,
    }
}

fn quoted(space: &Space) -> String {
    format!("\u{201c}{}\u{201d}", plain(&space.name, 60))
}

/// The other spaces that use the same logins as `space`.
fn sharing(state: &State, space: &Space) -> Vec<String> {
    state
        .spaces
        .iter()
        .filter(|s| s.id != space.id && state.storage_of_space(s) == state.storage_of_space(space))
        .map(quoted)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use suvo_model::Icon;

    /// Personal and Family share their logins, Work has its own; one tab in Personal.
    fn state() -> State {
        let mut state = State::default();
        state.apply(Command::NewTab { input: None }).unwrap();
        for (name, isolated) in [("Family", false), ("Work", true)] {
            state
                .apply(Command::NewSpace {
                    name: name.into(),
                    color: "#123456".into(),
                    icon: Icon::Work,
                    isolated,
                })
                .unwrap();
        }
        state
    }

    fn move_to(state: &State, space: usize) -> Command {
        Command::MoveTab {
            tab_id: state.spaces[0].tabs[0].id.clone(),
            to_space_id: state.spaces[space].id.clone(),
            index: 0,
            pinned: false,
        }
    }

    fn message(state: &State, command: Command) -> String {
        question(state, &command).expect("a question").message
    }

    #[test]
    fn moving_a_tab_asks_only_when_the_logins_differ() {
        let state = state();
        assert_eq!(question(&state, &move_to(&state, 0)), None);
        assert_eq!(question(&state, &move_to(&state, 1)), None);
        let asked = question(&state, &move_to(&state, 2)).unwrap();
        assert_eq!(asked.title, "Move this tab to \u{201c}Work\u{201d}?");
        assert_eq!(asked.accept, "Move and reload");
    }

    #[test]
    fn deleting_data_names_the_spaces_that_share_it() {
        let state = state();
        let clear = |i: usize| Command::ClearSiteData {
            space_id: state.spaces[i].id.clone(),
        };
        let delete = |i: usize| Command::DeleteSpace {
            space_id: state.spaces[i].id.clone(),
        };
        assert!(message(&state, clear(0)).contains("\u{201c}Family\u{201d}"));
        assert!(!message(&state, clear(2)).contains("Family"));
        assert!(message(&state, delete(0)).contains("keep the shared logins"));
        assert!(message(&state, delete(0)).contains("1 tab,"));
        assert!(message(&state, delete(2)).contains("logins"));
        // The last shared space takes the shared logins with it.
        let mut one = state.clone();
        one.apply(delete(1)).unwrap();
        assert!(!message(&one, delete(0)).contains("keep"));
        assert!(message(&state, Command::ClearBrowsingData).contains("every space"));
        // Commands that lose nothing never ask, nor does one that will fail.
        assert_eq!(question(&state, &Command::Reload), None);
        let gone = Command::DeleteSpace {
            space_id: "gone".into(),
        };
        assert_eq!(question(&state, &gone), None);
        assert_eq!(
            question(
                &State::default(),
                &Command::DeleteSpace {
                    space_id: State::default().active_space_id
                }
            ),
            None
        );
    }
}
