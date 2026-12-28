//! What the chrome shows of Vim mode: the mode in the corner of the page's card, and the list of
//! keys. The keys themselves are handled by the webview, which only gets them while its page has
//! the keyboard focus.

use super::*;

/// The keys of the mode, as the help shows them.
const KEYS: [(&str, &str); 20] = [
    ("j  k  h  l", "Scroll down, up, left, right"),
    ("d  u", "Half a page down, up"),
    ("gg  G", "Top, bottom of the page"),
    (
        "f",
        "Show a label on every link, button and field; type it to click",
    ),
    ("F", "The same, but a link opens in a new tab"),
    ("/", "Find in page"),
    ("n  N", "Next, previous match"),
    ("J  K", "Previous, next tab"),
    ("H  L", "Back, forward"),
    ("r", "Reload"),
    ("x", "Close tab"),
    ("X", "Reopen the last closed tab"),
    ("t", "New tab"),
    ("yy", "Copy the page's address"),
    ("o  :", "Open the command bar"),
    ("i", "Insert mode: every key goes to the page"),
    ("Esc", "Leave insert mode"),
    ("?", "Show these keys"),
    ("Ctrl+F", "Find in page, in both modes"),
    ("Ctrl+L", "Open the command bar, in both modes"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VimLabel {
    Normal,
    Insert,
}

/// The label of something clickable in the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub label: String,
    /// How many of its letters are typed.
    pub typed: usize,
    /// Its corner, in logical pixels of the page.
    pub x: i32,
    pub y: i32,
}

/// The open list of keys.
pub(super) struct VimHelp {
    /// The tab it was opened over.
    tab_id: Option<String>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
}

impl Chrome {
    /// The mode of `tab_id`'s page; a page starts in normal mode.
    pub fn set_vim_label(&mut self, tab_id: &str, mode: VimLabel, cx: &mut Context<Self>) {
        match mode {
            VimLabel::Normal => self.vim_insert.remove(tab_id),
            VimLabel::Insert => self.vim_insert.insert(tab_id.to_owned()),
        };
        cx.notify();
    }

    /// The mode on screen: the active tab's, while Vim mode is on and the tab has a page.
    pub fn vim_label(&self) -> Option<VimLabel> {
        let tab = active_tab(&self.state).filter(|t| self.views.contains_key(&t.id))?;
        self.state
            .vim_mode
            .then(|| match self.vim_insert.contains(&tab.id) {
                true => VimLabel::Insert,
                false => VimLabel::Normal,
            })
    }

    /// The label for `tab_id`'s slot, if it is the active tab's. It takes no clicks from the page.
    pub(super) fn vim_label_view(&self, tab_id: &str) -> Option<gpui::AnyElement> {
        active_tab(&self.state).filter(|t| t.id == tab_id)?;
        let text = match self.vim_label()? {
            VimLabel::Normal => "Normal",
            VimLabel::Insert => "Insert",
        };
        let t = &self.theme;
        let look = self.look();
        let label = div()
            .id("vim-label")
            .debug_selector(|| "vim-label".into())
            .role(Role::Status)
            .aria_label(format!("Vim mode: {text}"))
            .absolute()
            .bottom(px(8.))
            .left(px(8.))
            .px(px(8.))
            .py(px(2.))
            .rounded(px(t.radius.small))
            .bg(t.color.overlay)
            .border_1()
            .border_color(look.line)
            .text_size(px(t.font.small))
            .text_color(look.ink_2)
            .child(text);
        Some(label.into_any_element())
    }

    /// Shows link hints over the page of `tab_id`; none removes them.
    pub fn set_hints(&mut self, tab_id: &str, hints: Vec<Hint>, cx: &mut Context<Self>) {
        if hints.is_empty() {
            self.hints.remove(tab_id);
        } else {
            self.hints.insert(tab_id.to_owned(), hints);
        }
        cx.notify();
    }

    /// The hints, clipped to the slot of `tab_id`. They take no clicks from the page.
    pub(super) fn hints_view(&self, tab_id: &str) -> Option<gpui::AnyElement> {
        let hints = self.hints.get(tab_id)?;
        let t = &self.theme;
        let look = self.look();
        let label = |hint: &Hint| {
            let (typed, rest) = hint.label.split_at(hint.typed.min(hint.label.len()));
            let selector = format!("hint-{}", hint.label);
            div()
                .debug_selector(|| selector)
                .absolute()
                .left(px(hint.x as f32))
                .top(px(hint.y as f32))
                .flex()
                .px(px(3.))
                .rounded(px(t.radius.small))
                .bg(t.color.overlay)
                .border_1()
                .border_color(look.line)
                .text_size(px(t.font.small))
                .font_weight(FontWeight::MEDIUM)
                .text_color(look.ink)
                .child(div().text_color(look.ink_3).child(typed.to_uppercase()))
                .child(rest.to_uppercase())
        };
        let layer = div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .children(hints.iter().map(label));
        Some(layer.into_any_element())
    }

    /// Shows the keys of Vim mode over the page until Escape, `?` or a click beside them.
    pub fn show_vim_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_help.is_some() {
            return;
        }
        let help = VimHelp {
            tab_id: active_tab(&self.state).map(|t| t.id.clone()),
            focus: cx.focus_handle(),
            return_focus: window.focused(cx),
        };
        window.focus(&help.focus, cx);
        self.vim_help = Some(help);
        cx.notify();
    }

    /// Closes the help if `state` shows another tab than the one it was opened over. Returns
    /// whether it did: the app then gives the keyboard focus to the tab on screen.
    pub fn close_stale_vim_help(&mut self, state: &State, cx: &mut Context<Self>) -> bool {
        let tab_id = active_tab(state).map(|t| &t.id);
        let stale = |help: &mut VimHelp| help.tab_id.as_ref() != tab_id;
        let closed = self.vim_help.take_if(stale).is_some();
        if closed {
            cx.notify();
        }
        closed
    }

    fn close_vim_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(help) = self.vim_help.take() else {
            return;
        };
        window.focus(help.return_focus.as_ref().unwrap_or(&self.focus), cx);
        // The page may have asked something meanwhile.
        if let Some(tab) = active_tab(&self.state).map(|t| t.id.clone()) {
            self.focus_dialog_of(&tab, cx);
        }
        cx.notify();
    }

    /// Keys while the help is open. Returns whether the key was used: a shortcut closes the help
    /// and goes on.
    pub(super) fn on_vim_help_key(
        &mut self,
        k: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.vim_help.is_none() {
            return false;
        }
        let m = &k.modifiers;
        let shortcut = m.control || m.alt || m.platform || k.key == "f12";
        let question = k.key == "?" || k.key_char.as_deref() == Some("?");
        if shortcut || question || k.key == "escape" {
            self.close_vim_help(window, cx);
        }
        !shortcut
    }

    pub(super) fn vim_help_view(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let help = self.vim_help.as_ref()?;
        let t = &self.theme;
        let look = self.look();
        let row = |(keys, what): (&'static str, &'static str)| {
            div()
                .id(keys)
                .role(Role::ListItem)
                .aria_label(format!("{keys}: {what}"))
                .flex()
                .gap(px(16.))
                .child(
                    div()
                        .w(px(96.))
                        .flex_none()
                        .text_color(look.ink)
                        .child(keys),
                )
                .child(div().text_color(look.ink_2).child(what))
        };
        let panel = div()
            .id("vim-help")
            .debug_selector(|| "vim-help".into())
            .track_focus(&help.focus)
            .role(Role::Dialog)
            .aria_label("Vim mode keys")
            .occlude()
            .w(px(t.size.command_bar_width))
            .max_w_full()
            .max_h_full()
            .overflow_y_scroll()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .rounded(px(t.radius.overlay))
            .bg(t.color.overlay)
            .border_1()
            .border_color(look.line)
            .text_size(px(t.font.row))
            .text_color(look.ink)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_none()
                    .pb(px(6.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Vim mode keys"),
            )
            .children(KEYS.map(row));
        Some(
            div()
                .id("vim-help-scrim")
                .absolute()
                .inset_0()
                .occlude()
                .bg(t.color.scrim)
                .rounded(px(t.radius.card))
                .flex()
                .items_center()
                .justify_center()
                .p(px(16.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_vim_help(window, cx);
                        // Or the click's own focus change would follow.
                        window.prevent_default();
                    }),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_help_lists_every_key_of_the_mode() {
        let listed: Vec<&str> = KEYS
            .iter()
            .flat_map(|(keys, _)| keys.split_whitespace())
            .collect();
        for key in "j k h l d u gg G f F / n N J K H L r x t X yy o : i Esc ?".split(' ') {
            assert!(listed.contains(&key), "{key}");
        }
    }
}
