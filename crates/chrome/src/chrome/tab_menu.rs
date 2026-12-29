//! The menu of a tab in the sidebar (right click, menu key, Shift+F10). Unlike a page's menu it has
//! the keyboard focus: nothing typed while it is open reaches a page.

use super::*;

#[derive(Clone, Debug, PartialEq)]
enum Choice {
    Run(Command),
    Copy(String),
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    label: String,
    /// Entries of one group stand together; a line separates the groups.
    group: u8,
    choice: Choice,
}

pub(super) struct TabMenu {
    tab_id: String,
    /// The pointer, or the lower left corner of the tab, in the window.
    at: gpui::Point<Pixels>,
    entries: Vec<Entry>,
    selected: Option<usize>,
    focus: FocusHandle,
    pub(super) return_focus: Option<FocusHandle>,
    /// The active tab and the split the entries were made for.
    made_for: (Option<String>, Option<Split>),
}

/// What can be done with `tab` of the active space.
fn entries(state: &State, tab: &Tab) -> Vec<Entry> {
    let space = active_space(state);
    let pinned = space.pinned.iter().any(|t| t.id == tab.id);
    let move_to = |space: &Space, pinned: bool| {
        Choice::Run(Command::MoveTab {
            tab_id: tab.id.clone(),
            to_space_id: space.id.clone(),
            index: if pinned {
                space.pinned.len()
            } else {
                space.tabs.len()
            },
            pinned,
        })
    };
    let entry = |group, label: &str, choice| Entry {
        label: label.to_owned(),
        group,
        choice,
    };
    let pin = if pinned { "Unpin tab" } else { "Pin tab" };
    let mut out = vec![entry(0, pin, move_to(space, !pinned))];
    match &space.active_tab_id {
        _ if palette::in_split(space, &tab.id) => {
            let leave = Choice::Run(Command::Split { split: None });
            out.push(entry(0, "Leave split view", leave));
        }
        // A split view of two other tabs is not on screen: this one takes its place.
        Some(active) if *active != tab.id && !palette::in_split(space, active) => {
            let split = Some(Split {
                left: active.clone(),
                right: tab.id.clone(),
                ratio: 0.5,
            });
            let open = Choice::Run(Command::Split { split });
            out.push(entry(0, "Open in split view", open));
        }
        _ => {}
    }
    // Its own address, also where the sidebar shows the opener's.
    if tab.url != "about:blank" {
        let copy = Choice::Copy(without_userinfo(&tab.url));
        out.push(entry(1, "Copy address", copy));
    }
    for other in state.spaces.iter().filter(|s| s.id != space.id) {
        let label = format!("Move to \u{201c}{}\u{201d}", plain(&other.name, 60));
        out.push(entry(2, &label, move_to(other, false)));
    }
    let tab_id = tab.id.clone();
    let close = Choice::Run(Command::CloseTab { tab_id });
    out.push(entry(3, "Close tab", close));
    out
}

impl Chrome {
    pub(super) fn open_tab_menu(
        &mut self,
        tab_id: &str,
        at: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirm.is_some() || self.bar.is_some() {
            return;
        }
        let space = active_space(&self.state);
        let Some(tab) = space
            .pinned
            .iter()
            .chain(&space.tabs)
            .find(|t| t.id == tab_id)
        else {
            return;
        };
        let focus = cx.focus_handle();
        self.tab_menu = Some(TabMenu {
            tab_id: tab_id.to_owned(),
            at,
            entries: entries(&self.state, tab),
            selected: None,
            focus: focus.clone(),
            return_focus: window.focused(cx),
            made_for: (space.active_tab_id.clone(), space.split.clone()),
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the menu if the tabs it was made for are gone or others in `state`. Returns whether it
    /// did: the app then rests the focus ([`Chrome::rest_focus`]).
    pub fn close_stale_tab_menu(&mut self, state: &State, cx: &mut Context<Self>) -> bool {
        let space = active_space(state);
        let stale = |menu: &mut TabMenu| {
            let (active, split) = &menu.made_for;
            let mut tabs = space.pinned.iter().chain(&space.tabs);
            !tabs.any(|t| t.id == menu.tab_id)
                || *active != space.active_tab_id
                || *split != space.split
        };
        let closed = self.tab_menu.take_if(stale).is_some();
        if closed {
            self.prompts.wait_again();
            cx.notify();
        }
        closed
    }

    /// Every frame: what else took the keyboard keeps it.
    pub(super) fn close_covered_tab_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.tab_menu else { return };
        if self.confirm.is_some() || self.bar.is_some() || !menu.focus.is_focused(window) {
            self.finish_tab_menu(None, window, cx);
        }
    }

    /// Closes the menu of a tab and the panel of a space, before the app carries out what the user
    /// asked for elsewhere.
    pub fn close_menus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_tab_menu(None, window, cx);
        self.close_space_panel(window, cx);
    }

    pub(super) fn finish_tab_menu(
        &mut self,
        chosen: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut menu) = self.tab_menu.take() else {
            return;
        };
        // A prompt may have appeared beneath the menu.
        self.prompts.wait_again();
        if menu.focus.is_focused(window) {
            window.focus(menu.return_focus.as_ref().unwrap_or(&self.focus), cx);
        }
        match chosen.map(|i| menu.entries.swap_remove(i).choice) {
            Some(Choice::Run(command)) => self.send(command, cx),
            Some(Choice::Copy(text)) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                self.show_error("Address copied.", cx);
            }
            None => {}
        }
        cx.notify();
    }

    /// Keys while the menu is open. Returns whether the key was used: a shortcut closes the menu
    /// and goes on.
    pub(super) fn on_tab_menu_key(
        &mut self,
        k: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = &mut self.tab_menu else {
            return false;
        };
        match menu_key(k, menu.selected, menu.entries.len()) {
            MenuKey::Shortcut => {
                self.finish_tab_menu(None, window, cx);
                return false;
            }
            MenuKey::Close => self.finish_tab_menu(None, window, cx),
            MenuKey::Choose(i) => self.finish_tab_menu(Some(i), window, cx),
            MenuKey::Select(i) => {
                menu.selected = Some(i);
                cx.notify();
            }
            MenuKey::Other => {}
        }
        true
    }

    pub(super) fn tab_menu_view(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.tab_menu.as_ref()?;
        let rows = menu.entries.iter().map(|e| (e.label.clone(), e.group));
        let scrim = self.menu_view(
            "tab-menu",
            "Tab menu",
            menu.at,
            rows.collect(),
            menu.selected,
            |this, i| {
                if let Some(menu) = &mut this.tab_menu {
                    menu.selected = Some(i);
                }
            },
            Self::finish_tab_menu,
            Some(&menu.focus),
            cx,
        );
        Some(scrim.into_any_element())
    }
}
