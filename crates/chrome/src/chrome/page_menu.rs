//! The context menu of a page (right click). The app decides what it offers
//! ([`Chrome::open_page_menu`]) and carries out the answer ([`PageMenuReply`]). The page keeps the
//! keyboard focus, as with a menu of the system: while the menu is open the chrome takes every key
//! before the page sees it, so there is no focus to give back.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageMenuAction {
    OpenLink,
    CopyLink,
    OpenImage,
    CopyImage,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Search,
    Back,
    Forward,
    Reload,
    Inspect,
}

impl PageMenuAction {
    /// Entries of one group stand together; a line separates the groups.
    fn group(self) -> u8 {
        match self {
            Self::OpenLink | Self::CopyLink => 0,
            Self::OpenImage | Self::CopyImage => 1,
            Self::Cut | Self::Copy | Self::Paste | Self::SelectAll | Self::Search => 2,
            Self::Back | Self::Forward | Self::Reload => 3,
            Self::Inspect => 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageMenuItem {
    pub action: PageMenuAction,
    /// Plain text; what comes from the page is already cleaned and short.
    pub label: String,
}

/// The menu of `tab_id`'s page closed: with the entry the user chose, or without one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageMenuReply {
    pub tab_id: String,
    pub action: Option<PageMenuAction>,
}

impl EventEmitter<PageMenuReply> for Chrome {}

pub(super) struct PageMenu {
    tab_id: String,
    /// The pointer, in the window.
    at: gpui::Point<Pixels>,
    items: Vec<PageMenuItem>,
    selected: Option<usize>,
}

pub(super) enum MenuKey {
    /// Not the menu's: close it and let the key go on.
    Shortcut,
    Close,
    Choose(usize),
    Select(usize),
    /// Swallowed.
    Other,
}

/// What a key does in an open menu of `count` entries.
pub(super) fn menu_key(k: &gpui::Keystroke, selected: Option<usize>, count: usize) -> MenuKey {
    let m = &k.modifiers;
    if m.control || m.alt || m.platform || k.key == "f12" {
        return MenuKey::Shortcut;
    }
    let back = k.key == "up" || (k.key == "tab" && m.shift);
    match k.key.as_str() {
        "escape" => MenuKey::Close,
        "enter" | "space" => selected.map_or(MenuKey::Other, MenuKey::Choose),
        "up" | "down" | "tab" => MenuKey::Select(match (selected, back) {
            (None, false) => 0,
            (None, true) => count - 1,
            (Some(i), false) => (i + 1) % count,
            (Some(i), true) => (i + count - 1) % count,
        }),
        _ => MenuKey::Other,
    }
}

impl Chrome {
    /// Opens the menu of `tab_id`'s page at `at` (window coordinates). Returns whether it did: not
    /// over a dialog, a question or another overlay of the chrome.
    pub fn open_page_menu(
        &mut self,
        tab_id: &str,
        at: gpui::Point<Pixels>,
        items: Vec<PageMenuItem>,
        cx: &mut Context<Self>,
    ) -> bool {
        if items.is_empty() || self.page_menu.is_some() || !self.page_menu_allowed(tab_id) {
            return false;
        }
        self.page_menu = Some(PageMenu {
            tab_id: tab_id.to_owned(),
            at,
            items,
            selected: None,
        });
        cx.notify();
        true
    }

    /// Closes the menu of `tab_id`'s page, if it is open: what it was opened on is gone.
    pub fn close_page_menu(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if self.page_menu.as_ref().is_some_and(|m| m.tab_id == tab_id) {
            self.finish_page_menu(None, cx);
        }
    }

    /// Whether nothing else of the chrome is open that the menu would cover or take keys from.
    fn page_menu_allowed(&self, tab_id: &str) -> bool {
        let visible = visible_tab_ids(&self.state);
        visible.iter().any(|id| id == tab_id)
            && !visible.iter().any(|id| self.dialog_ui.contains_key(id))
            && self.confirm.is_none()
            && self.settings.is_none()
            && self.bar.is_none()
            && self.vim_help.is_none()
            && self.tab_menu.is_none()
            && self.space_panel.is_none()
    }

    /// Every frame: a dialog, another overlay or another tab closes the menu.
    pub(super) fn close_stale_page_menu(&mut self, cx: &mut Context<Self>) {
        let stale = |m: &PageMenu| !self.page_menu_allowed(&m.tab_id);
        if self.page_menu.as_ref().is_some_and(stale) {
            self.finish_page_menu(None, cx);
        }
    }

    pub(super) fn finish_page_menu(
        &mut self,
        action: Option<PageMenuAction>,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.page_menu.take() else {
            return;
        };
        // The prompt may have appeared beneath the menu.
        self.prompts.wait_again();
        cx.emit(PageMenuReply {
            tab_id: menu.tab_id,
            action,
        });
        cx.notify();
    }

    /// Keys while the menu is open. Returns whether the key was used: a shortcut closes the menu
    /// and goes on.
    pub(super) fn on_page_menu_key(&mut self, k: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(menu) = &mut self.page_menu else {
            return false;
        };
        match menu_key(k, menu.selected, menu.items.len()) {
            MenuKey::Shortcut => {
                self.finish_page_menu(None, cx);
                return false;
            }
            MenuKey::Close => self.finish_page_menu(None, cx),
            MenuKey::Choose(i) => {
                let action = menu.items[i].action;
                self.finish_page_menu(Some(action), cx);
            }
            MenuKey::Select(i) => {
                menu.selected = Some(i);
                cx.notify();
            }
            MenuKey::Other => {}
        }
        true
    }

    pub(super) fn page_menu_view(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.page_menu.as_ref()?;
        let rows = menu
            .items
            .iter()
            .map(|i| (i.label.clone(), i.action.group()));
        let scrim = self.menu_view(
            "page-menu",
            "Page menu",
            menu.at,
            rows.collect(),
            menu.selected,
            |this, i| {
                if let Some(menu) = &mut this.page_menu {
                    menu.selected = Some(i);
                }
            },
            |this, chosen, _, cx| {
                let action = this
                    .page_menu
                    .as_ref()
                    .zip(chosen)
                    .map(|(m, i)| m.items[i].action);
                this.finish_page_menu(action, cx);
            },
            None,
            cx,
        );
        Some(scrim.into_any_element())
    }

    /// A menu over the whole window: the first click anywhere else only closes it. `rows` are
    /// labels with their group; `finish` gets the row the user chose, or none.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn menu_view(
        &self,
        id: &'static str,
        label: &'static str,
        at: gpui::Point<Pixels>,
        rows: Vec<(String, u8)>,
        chosen: Option<usize>,
        select: fn(&mut Self, usize),
        finish: fn(&mut Self, Option<usize>, &mut Window, &mut Context<Self>),
        focus: Option<&FocusHandle>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = &self.theme;
        let look = self.look();
        let mut list = div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Menu)
            .when_some(focus, |d, focus| d.track_focus(focus))
            .aria_label(label)
            .min_w(px(t.size.sidebar_width))
            .max_w(px(t.size.command_bar_width * 0.75))
            .flex()
            .flex_col()
            .p(px(6.))
            .rounded(px(t.radius.overlay))
            .bg(t.color.overlay)
            .border_1()
            .border_color(look.line)
            .shadow(vec![BoxShadow {
                color: t.color.shadow.into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(px(t.font.row))
            // The focus stays where it is, and the scrim beneath does not close the menu.
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });
        let mut last = None;
        for (i, (label, group)) in rows.into_iter().enumerate() {
            let selected = chosen == Some(i);
            if last.replace(group).is_some_and(|last| last != group) {
                list = list.child(div().h(px(1.)).flex_none().my(px(4.)).bg(look.line));
            }
            list = list.child(
                div()
                    .id((id, i))
                    .debug_selector(move || format!("{id}-{i}"))
                    .role(Role::MenuItem)
                    .aria_selected(selected)
                    .aria_label(label.clone())
                    .h(px(t.size.icon_button))
                    .flex_none()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(t.radius.small))
                    .text_color(if selected { look.ink } else { look.ink_2 })
                    .when(selected, |d| d.bg(look.active))
                    // One highlight for pointer and arrow keys.
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            select(this, i);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        finish(this, Some(i), window, cx);
                    }))
                    .child(div().truncate().child(label)),
            );
        }

        div()
            .id("menu-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_any_mouse_down(cx.listener(move |this, _, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                finish(this, None, window, cx);
            }))
            .on_scroll(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                finish(this, None, window, cx);
            }))
            .child(gpui::anchored().position(at).child(list))
    }
}
