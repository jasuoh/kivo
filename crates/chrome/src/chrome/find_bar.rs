//! Find in page: a small bar over the page of the tab it belongs to. The chrome only asks
//! ([`FindAction`]); the webview searches and answers with counts ([`Chrome::set_find_result`]).

use super::*;

/// The user searches in the page of `tab_id`, or closed the find bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindAction {
    pub tab_id: String,
    pub kind: FindKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindKind {
    /// A new text, or with `step` the next (or previous) match of the same one. An empty text ends
    /// the search.
    Search {
        text: String,
        forward: bool,
        step: bool,
    },
    Close,
}

impl EventEmitter<FindAction> for Chrome {}

/// A tab's search. The text stays after closing, for the next Ctrl+F in this tab; it is never
/// saved and goes away with the tab.
pub(super) struct Find {
    open: bool,
    pub(super) input: Entity<TextInput>,
    close: FocusHandle,
    /// Matches and which one is current, once the page answered.
    result: Option<(u32, u32)>,
    _changed: Subscription,
}

impl Chrome {
    /// Opens the find bar of the active tab, or goes back to the one with the keyboard focus.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.find_focused(window, cx).map(str::to_owned);
        if let Some(tab_id) = focused.or_else(|| active_tab(&self.state).map(|t| t.id.clone())) {
            self.open_find_in(&tab_id, window, cx);
        }
    }

    /// Opens the find bar of `tab_id` and puts the keyboard focus into it. Nothing happens while
    /// its page is not on screen or its dialog waits.
    pub fn open_find_in(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let tab_id = tab_id.to_owned();
        if !visible_tab_ids(&self.state).contains(&tab_id)
            || self.settings.is_some()
            || self.confirm.is_some()
            || self.dialog_ui.contains_key(&tab_id)
        {
            return;
        }
        self.close_command_bar(window, cx);
        if !self.finds.contains_key(&tab_id) {
            let find = self.new_find(&tab_id, cx);
            self.finds.insert(tab_id.clone(), find);
        }
        let Some(find) = self.finds.get_mut(&tab_id) else {
            return;
        };
        let reopened = !std::mem::replace(&mut find.open, true);
        let input = find.input.clone();
        // The space, or its colour, may be another one than last time.
        let colors = input_colors(&self.theme, &active_space(&self.state).color);
        input.update(cx, |input, _| input.colors = colors);
        // The next key replaces the old text; until then a reopened bar shows its matches again.
        let text = input.read(cx).text().to_owned();
        if reopened && !text.is_empty() {
            input.update(cx, |input, cx| input.set_text(text, cx));
        } else {
            input.update(cx, |input, cx| input.select_everything(cx));
        }
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    fn new_find(&self, tab_id: &str, cx: &mut Context<Self>) -> Find {
        let colors = input_colors(&self.theme, &active_space(&self.state).color);
        let input = cx.new(|cx| {
            TextInput::new("Find in page", colors, cx)
                .labelled("Find in page")
                .key_shortcuts("Ctrl+F")
        });
        let id = tab_id.to_owned();
        let changed = cx.subscribe(&input, move |this: &mut Self, input, _: &Changed, cx| {
            let text = input.read(cx).text().to_owned();
            if let Some(find) = this.finds.get_mut(&id) {
                find.result = None;
            }
            this.emit_search(&id, text, true, false, cx);
        });
        Find {
            open: false,
            input,
            close: cx.focus_handle().tab_stop(true),
            result: None,
            _changed: changed,
        }
    }

    fn emit_search(
        &mut self,
        tab_id: &str,
        text: String,
        forward: bool,
        step: bool,
        cx: &mut Context<Self>,
    ) {
        cx.emit(FindAction {
            tab_id: tab_id.to_owned(),
            kind: FindKind::Search {
                text,
                forward,
                step,
            },
        });
        cx.notify();
    }

    /// Goes to the next or previous match of the last search in `tab_id`, also with the bar
    /// closed. Without a search nothing happens.
    pub fn find_step(&mut self, tab_id: &str, forward: bool, cx: &mut Context<Self>) {
        let Some(find) = self.finds.get(tab_id) else {
            return;
        };
        let text = find.input.read(cx).text().to_owned();
        if !text.is_empty() {
            self.emit_search(tab_id, text, forward, true, cx);
        }
    }

    /// Clearing history or browsing data clears the search texts too.
    pub(super) fn forget_after(&mut self, command: &Command, cx: &mut Context<Self>) {
        if matches!(
            command,
            Command::ClearBrowsingData | Command::ClearHistory { .. }
        ) {
            for find in self.finds.values() {
                // An open bar's search ends with it (`Changed`).
                find.input.update(cx, |input, cx| input.set_text("", cx));
            }
        }
    }

    /// How many matches the page of `tab_id` has and which one is current (from 1).
    pub fn set_find_result(
        &mut self,
        tab_id: &str,
        count: u32,
        active: u32,
        cx: &mut Context<Self>,
    ) {
        if let Some(find) = self.finds.get_mut(tab_id) {
            find.result = Some((count, active));
            cx.notify();
        }
    }

    /// The page the matches were in is gone (another document, no page). The bar and its text
    /// stay: a page that navigates by itself must not take the keys the user is typing here.
    pub fn clear_find_result(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(find) = self.finds.get_mut(tab_id) {
            find.result = None;
            cx.notify();
        }
    }

    /// What the bar of `tab_id` says about the matches; `None` without a search or an answer.
    pub fn find_status(&self, tab_id: &str, cx: &App) -> Option<String> {
        let find = self.finds.get(tab_id)?;
        if find.input.read(cx).text().is_empty() {
            return None;
        }
        Some(match find.result? {
            (0, _) => "No matches".into(),
            (count, active) => format!("{active} of {count}"),
        })
    }

    /// The tab whose find bar has the keyboard focus. The app moves the focus on when it hides
    /// that tab.
    pub fn find_focused(&self, window: &Window, cx: &App) -> Option<&str> {
        self.finds
            .iter()
            .find(|(_, f)| {
                f.input.focus_handle(cx).is_focused(window) || f.close.is_focused(window)
            })
            .map(|(id, _)| id.as_str())
    }

    /// Every frame: a field that is not on screen gets no keys, and without a focused element no
    /// shortcut would arrive.
    pub(super) fn release_hidden_find(&self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = visible_tab_ids(&self.state);
        let hidden = self
            .find_focused(window, cx)
            .is_some_and(|id| !self.is_find_shown(id) || !visible.iter().any(|v| v == id));
        if hidden {
            window.focus(&self.focus, cx);
        }
    }

    /// Enter, Shift+Enter, Tab and Escape while the find bar has the focus. Returns whether the key
    /// was used.
    pub(super) fn on_find_key(
        &mut self,
        k: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = &k.modifiers;
        if m.control || m.alt || m.platform {
            return false;
        }
        let Some(tab_id) = self.find_focused(window, cx).map(str::to_owned) else {
            return false;
        };
        let find = &self.finds[&tab_id];
        let on_close = find.close.is_focused(window);
        match k.key.as_str() {
            // The button's own Enter.
            "enter" if on_close => return false,
            "enter" => self.find_step(&tab_id, !m.shift, cx),
            // Tab stays in the bar, in both directions: it has two stops.
            "tab" if on_close => window.focus(&find.input.focus_handle(cx), cx),
            "tab" => window.focus(&find.close.clone(), cx),
            "escape" => self.close_find(&tab_id, window, cx),
            _ => return false,
        }
        true
    }

    fn close_find(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = self.finds.get_mut(tab_id) else {
            return;
        };
        find.open = false;
        find.result = None;
        // The app moves the focus on to the page.
        window.focus(&self.focus, cx);
        cx.emit(FindAction {
            tab_id: tab_id.to_owned(),
            kind: FindKind::Close,
        });
        cx.notify();
    }

    /// Whether the find bar of `tab_id` is drawn. Not under a dialog of the tab: what the user types
    /// for a sign-in must never end up in this field.
    fn is_find_shown(&self, tab_id: &str) -> bool {
        self.finds.get(tab_id).is_some_and(|f| f.open) && !self.dialog_ui.contains_key(tab_id)
    }

    /// The find bar of `tab_id`, at the top right of its slot.
    pub(super) fn find_overlay(
        &self,
        tab_id: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let find = self
            .finds
            .get(tab_id)
            .filter(|_| self.is_find_shown(tab_id))?;
        let t = &self.theme;
        let look = self.look();
        let status = self.find_status(tab_id, cx).unwrap_or_default();
        let id = tab_id.to_owned();
        let inactive = active_tab(&self.state).is_none_or(|t| t.id != tab_id);
        let clicked = id.clone();
        let close = div()
            .id("find-close")
            .track_focus(&find.close)
            .debug_selector(|| "find-close".into())
            .role(Role::Button)
            .aria_label("Close find bar")
            .tooltip(tooltip("Close find bar (Escape)", t))
            .size(px(t.size.icon_button))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(t.radius.small))
            .hover(move |s| s.bg(look.hover))
            .active(move |s| s.bg(look.active))
            .border(px(look.ring_width))
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.ring))
            .on_click(cx.listener(move |this, _, window, cx| this.close_find(&id, window, cx)))
            .child(
                svg()
                    .path("icons/close.svg")
                    .size(px(t.size.icon))
                    .text_color(look.ink_2),
            );
        let bar = div()
            .id("find-bar")
            .debug_selector(|| "find-bar".into())
            .absolute()
            .top(px(8.))
            .right(px(8.))
            .occlude()
            // In split view a click on the inactive half's bar activates its tab and moves the
            // focus there, like a click on its page.
            .capture_any_mouse_down(cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                if inactive && e.button == MouseButton::Left {
                    if let Some(find) = this.finds.get(&clicked) {
                        window.focus(&find.input.focus_handle(cx), cx);
                    }
                    let tab_id = clicked.clone();
                    this.send(Command::ActivateTab { tab_id }, cx);
                }
            }))
            .role(Role::Search)
            .aria_label("Find in page")
            .w(px(t.size.command_bar_width * 0.6))
            .max_w(relative(0.9))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(12.))
            .pr(px(4.))
            .py(px(4.))
            .rounded(px(t.radius.overlay))
            .bg(t.color.overlay)
            .border_1()
            .border_color(look.line)
            .text_size(px(t.font.row))
            .text_color(look.ink)
            .child(div().flex_1().min_w_0().child(find.input.clone()))
            .child(
                div()
                    .id("find-status")
                    .role(Role::Status)
                    .aria_label(status.clone())
                    .flex_none()
                    .text_size(px(t.font.small))
                    .text_color(look.ink_3)
                    .child(status),
            )
            .child(close);
        Some(bar.into_any_element())
    }
}
