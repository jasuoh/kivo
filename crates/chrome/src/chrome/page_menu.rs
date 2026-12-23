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
        if let Some((_, _, since)) = &mut self.protected_shown {
            *since = Instant::now();
        }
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
        let m = &k.modifiers;
        if m.control || m.alt || m.platform || k.key == "f12" {
            self.finish_page_menu(None, cx);
            return false;
        }
        let count = menu.items.len();
        let back = k.key == "up" || (k.key == "tab" && m.shift);
        match k.key.as_str() {
            "escape" => self.finish_page_menu(None, cx),
            "enter" | "space" => {
                if let Some(i) = menu.selected {
                    let action = menu.items[i].action;
                    self.finish_page_menu(Some(action), cx);
                }
            }
            "up" | "down" | "tab" => {
                menu.selected = Some(match (menu.selected, back) {
                    (None, false) => 0,
                    (None, true) => count - 1,
                    (Some(i), false) => (i + 1) % count,
                    (Some(i), true) => (i + count - 1) % count,
                });
                cx.notify();
            }
            _ => {}
        }
        true
    }

    /// The menu over the whole window: the first click anywhere else only closes it.
    pub(super) fn page_menu_view(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.page_menu.as_ref()?;
        let t = &self.theme;
        let look = self.look();
        let mut list = div()
            .id("page-menu")
            .debug_selector(|| "page-menu".into())
            .role(Role::Menu)
            .aria_label("Page menu")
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
            // The page keeps the focus, and the scrim beneath does not close the menu.
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });
        for (i, item) in menu.items.iter().enumerate() {
            let selected = menu.selected == Some(i);
            let action = item.action;
            if i > 0 && menu.items[i - 1].action.group() != action.group() {
                list = list.child(div().h(px(1.)).flex_none().my(px(4.)).bg(look.line));
            }
            list = list.child(
                div()
                    .id(("page-menu-item", i))
                    .debug_selector(move || format!("page-menu-{i}"))
                    .role(Role::MenuItem)
                    .aria_selected(selected)
                    .aria_label(item.label.clone())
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
                        if let Some(menu) = this.page_menu.as_mut().filter(|_| *over) {
                            menu.selected = Some(i);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.finish_page_menu(Some(action), cx);
                    }))
                    .child(div().truncate().child(item.label.clone())),
            );
        }
        Some(
            div()
                .id("page-menu-scrim")
                .absolute()
                .inset_0()
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.finish_page_menu(None, cx);
                }))
                .on_scroll(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.finish_page_menu(None, cx);
                }))
                .child(gpui::anchored().position(menu.at).child(list))
                .into_any_element(),
        )
    }
}
