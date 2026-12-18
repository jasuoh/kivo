//! The window's root view: owns the `State` (single source of truth), the chrome and one
//! webview per open tab. Chrome commands go through `State::apply` and their `Effect`s run on
//! the webviews; webview events update the model; every change re-renders the chrome and saves
//! the session (debounced). Contract: `docs/contracts/bridge.md`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use browser_chrome::{Chrome, DialogReply, ExitFullscreen, ProtectedContentReply, Theme};
use browser_model::{Command, Effect, ProtectedContentPrompts, State};
use browser_webview::{Event, JsDialog, WebView};
use gpui::{
    AnyView, Context, Entity, Focusable as _, IntoElement, Render, Subscription, Window, div,
    prelude::*,
};

use crate::session::Session;
use crate::tabs::{
    apply_tab_event, dialog_request, fullscreen_on_screen, page_may_close, retain_open_tabs,
    revived_tab, tabs_to_open, visible_tabs,
};

/// How long the session waits for more changes before it is written.
const SAVE_DELAY: Duration = Duration::from_millis(500);

struct Page {
    view: Entity<WebView>,
    _events: Subscription,
}

pub struct Browser {
    state: State,
    chrome: Entity<Chrome>,
    /// One webview per tab that has been shown (or opened by a page), by tab id. A tab gets its
    /// webview when it first becomes visible, so a restored session loads only what is shown.
    pages: HashMap<String, Page>,
    /// Requests the shield blocked on each tab's current page.
    blocked: HashMap<String, u32>,
    /// Tabs a page opened (popup or link opened in a new tab): only these may close themselves.
    opened_by_page: HashSet<String>,
    /// Tabs whose browser died without the app closing it: no new webview until a user action
    /// ([`revived_tab`]).
    dead: HashSet<String>,
    /// Tabs whose page is fullscreen (hidden tabs stay fullscreen until they leave it).
    fullscreen: HashSet<String>,
    /// The visible fullscreen tabs at the last `sync`: a tab that joins them gets the notice.
    fullscreen_shown: Vec<String>,
    /// The JavaScript dialog each tab's page waits on; the chrome draws it. Dropping one
    /// unanswered cancels it.
    dialogs: HashMap<String, JsDialog>,
    /// "Play protected content on <origin>?" prompts and the page loads that asked (#89).
    protected: ProtectedContentPrompts,
    shield_enabled: bool,
    session: Session,
    save_generation: u64,
    _subscriptions: [Subscription; 5],
}

impl Browser {
    /// Builds the chrome for `state` and subscribes to its commands. Call inside the window's
    /// build closure: the first frame already reports `ContentBounds`.
    pub fn new(
        state: State,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let chrome = cx.new(|cx| Chrome::new(state.clone(), Theme::default(), window, cx));
        let commands =
            cx.subscribe_in(&chrome, window, |this, _, command: &Command, window, cx| {
                this.on_command(command.clone(), window, cx)
            });
        // Escape while a page is fullscreen, whatever has focus (Trust).
        let exit_fullscreen = cx.subscribe(&chrome, |this, _, _: &ExitFullscreen, cx| {
            for id in visible_tabs(&this.state) {
                if this.fullscreen.contains(&id) {
                    this.with_page(&id, cx, |p| p.exit_fullscreen());
                }
            }
        });
        // The user answered a page's dialog in the chrome.
        let replies = cx.subscribe_in(
            &chrome,
            window,
            |this, _, reply: &DialogReply, window, cx| {
                if let Some(dialog) = this.dialogs.remove(&reply.tab_id) {
                    if reply.accept {
                        dialog.accept(&reply.input);
                    } else {
                        dialog.cancel();
                    }
                }
                if visible_tabs(&this.state).contains(&reply.tab_id) {
                    this.focus_tab(&reply.tab_id, window, cx);
                }
            },
        );
        // The user answered "Play protected content?": Allow turns the setting on (it takes
        // effect at the next start); the asking page gets the normal EME failure either way.
        let protected = cx.subscribe_in(
            &chrome,
            window,
            |this, _, reply: &ProtectedContentReply, window, cx| {
                this.protected.answer(&reply.tab_id);
                if reply.allow {
                    this.on_command(Command::SetProtectedContent { enabled: true }, window, cx);
                } else {
                    this.sync(window, cx);
                }
            },
        );
        // The last changes are written on quit, without waiting for the debounce. Closing the
        // window releases this view before the app quits: `Drop` writes them then.
        let quit = cx.on_app_quit(|this, _| {
            this.save_now();
            async {}
        });
        browser_webview::set_shield_enabled(state.shield.enabled);
        let mut this = Self {
            shield_enabled: state.shield.enabled,
            state,
            chrome,
            pages: HashMap::new(),
            blocked: HashMap::new(),
            opened_by_page: HashSet::new(),
            dead: HashSet::new(),
            fullscreen: HashSet::new(),
            fullscreen_shown: Vec::new(),
            dialogs: HashMap::new(),
            protected: ProtectedContentPrompts::default(),
            session,
            save_generation: 0,
            _subscriptions: [commands, exit_fullscreen, replies, protected, quit],
        };
        this.sync(window, cx);
        this
    }

    /// Applies a chrome command and executes its effect.
    pub fn on_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let user_command = command.clone();
        let effect = match self.state.apply(command) {
            Ok(effect) => effect,
            Err(error) => {
                self.chrome
                    .update(cx, |chrome, cx| chrome.show_error(error.to_string(), cx));
                return;
            }
        };
        if let Some(tab_id) = revived_tab(&user_command, &effect) {
            // A user action on a tab whose browser died: `sync` (or `Load`) gives it a new one.
            self.dead.remove(&tab_id);
        }
        // A user navigation in a tab whose page waits on a dialog cancels the dialog first:
        // the page cannot hold its tab (the navigation would wait on the dialog otherwise).
        if let Effect::Load { tab_id, .. }
        | Effect::GoBack { tab_id }
        | Effect::GoForward { tab_id }
        | Effect::Reload { tab_id } = &effect
        {
            self.dismiss_dialog(tab_id, cx);
        }
        match effect {
            Effect::SendState => {}
            // The webviews sit in the chrome's content slots; GPUI lays them out there.
            Effect::ContentBounds { .. } => return,
            Effect::Load { tab_id, url } => {
                let loaded = self
                    .pages
                    .get(&tab_id)
                    .is_some_and(|page| page.view.read(cx).page().load(&url));
                if !loaded {
                    // New tab, or CEF has not created the browser yet: a fresh webview.
                    self.pages.remove(&tab_id);
                    self.open_page(&tab_id, &url, window, cx);
                }
                self.focus_tab(&tab_id, window, cx);
            }
            Effect::Closed { tab_ids } => {
                for id in tab_ids {
                    // Dropping the webview closes its browser.
                    self.pages.remove(&id);
                    self.forget(&id, cx);
                }
            }
            Effect::GoBack { tab_id } => self.with_page(&tab_id, cx, |p| p.go_back()),
            Effect::GoForward { tab_id } => self.with_page(&tab_id, cx, |p| p.go_forward()),
            Effect::Reload { tab_id } => self.with_page(&tab_id, cx, |p| p.reload()),
            Effect::OpenDevTools { tab_id } => self.with_page(&tab_id, cx, |p| p.open_dev_tools()),
        }
        self.sync(window, cx);
    }

    fn with_page(&self, tab_id: &str, cx: &Context<Self>, f: impl FnOnce(&browser_webview::Page)) {
        if let Some(page) = self.pages.get(tab_id) {
            f(page.view.read(cx).page());
        }
    }

    fn open_page(&mut self, tab_id: &str, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| WebView::new(url, window, cx));
        self.adopt(tab_id, view, window, cx);
    }

    fn adopt(
        &mut self,
        tab_id: &str,
        view: Entity<WebView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = tab_id.to_owned();
        let events = cx.subscribe_in(&view, window, move |this, _, event: &Event, window, cx| {
            this.on_page_event(&id, event, window, cx)
        });
        self.pages.insert(
            tab_id.to_owned(),
            Page {
                view,
                _events: events,
            },
        );
    }

    /// A webview event about `tab_id`: untrusted page data, already cleaned by the webview.
    fn on_page_event(
        &mut self,
        tab_id: &str,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            Event::Popup {
                popup,
                url,
                opener_url,
            } => {
                // Opened after a user gesture (the webview checked it) with its own CEF browser.
                match self.state.open_page_tab(tab_id, url, true) {
                    Some(new_id) => match popup.adopt() {
                        Some(page) => {
                            if url == "about:blank" {
                                // Its opener can write it: show the opener's origin (Spoofing).
                                self.chrome.update(cx, |chrome, cx| {
                                    chrome.set_opener(&new_id, opener_url, cx)
                                });
                            }
                            let view = cx.new(|cx| WebView::from_page(page, window, cx));
                            self.adopt(&new_id, view, window, cx);
                            self.opened_by_page.insert(new_id.clone());
                            self.focus_tab(&new_id, window, cx);
                        }
                        None => {
                            let _ = self.state.apply(Command::CloseTab { tab_id: new_id });
                        }
                    },
                    None => popup.close(),
                }
            }
            Event::OpenInNewTab(url) => {
                if let Some(new_id) = self.state.open_page_tab(tab_id, url, false) {
                    let url = url.clone();
                    self.open_page(&new_id, &url, window, cx);
                    self.with_page(&new_id, cx, |p| p.set_opened_by_page());
                    self.opened_by_page.insert(new_id);
                }
            }
            Event::BlockedCount(count) => {
                self.blocked.insert(tab_id.to_owned(), *count);
            }
            Event::FullscreenChanged(on) => {
                // `sync` shows or hides the notice for the tabs on screen.
                if *on {
                    self.fullscreen.insert(tab_id.to_owned());
                } else {
                    self.fullscreen.remove(tab_id);
                }
            }
            Event::Dialog(dialog) => {
                // Drawn by the chrome over this tab only (bridge.md, Trust: Prompts); the page
                // waits, everything else stays usable. A page the user blocked is answered now.
                // Both URLs come from CEF: `tab.url` may already be a typed target that the
                // asking page (a "Leave site?") has not left yet.
                let request = dialog_request(
                    dialog.kind,
                    &dialog.origin,
                    &dialog.page_url,
                    &dialog.message,
                    &dialog.default_prompt,
                );
                let id = tab_id.to_owned();
                // Focus moves to the dialog only from its own page (the chrome also keeps it
                // when the tab's previous dialog had it): a page never takes keys elsewhere.
                let page_focused = self
                    .pages
                    .get(tab_id)
                    .is_some_and(|p| p.view.focus_handle(cx).is_focused(window));
                let answer = self.chrome.update(cx, |chrome, cx| {
                    chrome.show_dialog(&id, request, page_focused, window, cx)
                });
                match answer {
                    Some(true) => dialog.accept(""),
                    Some(false) => dialog.cancel(),
                    // Replaces (and so cancels) an older dialog of the tab, as the chrome does.
                    None => {
                        self.dialogs.insert(id, dialog.clone());
                    }
                }
                return;
            }
            Event::DialogReset => {
                self.dismiss_dialog(tab_id, cx);
                return;
            }
            Event::Closed => {
                // The page closed itself (`window.close()`). The webview refuses that for tabs
                // no page opened; the rule holds here too (bridge.md, Trust).
                if !page_may_close(&self.state, &self.opened_by_page, tab_id) {
                    // Not after a refused `window.close()`: `do_close` cancels that and CEF keeps
                    // the browser (checked live, #68). Only reached when CEF destroyed the browser
                    // on its own. Drop the dead webview; the tab shows the placeholder until a
                    // user action revives it, never automatically (no create/destroy loop).
                    self.pages.remove(tab_id);
                    self.forget(tab_id, cx);
                    self.dead.insert(tab_id.to_owned());
                    self.sync(window, cx);
                    return;
                }
                self.on_command(
                    Command::CloseTab {
                        tab_id: tab_id.to_owned(),
                    },
                    window,
                    cx,
                );
                return;
            }
            Event::ProtectedContentRequested { page_url, load } => {
                // At most one prompt per page load; none once allowed (#89).
                if !self
                    .protected
                    .request(self.state.protected_content, tab_id, *load, page_url)
                {
                    return;
                }
            }
            Event::Tooltip(_) | Event::StatusMessage(_) => return,
            event => {
                if let Event::AddressChanged(url) = event {
                    self.protected.navigated(tab_id, url);
                }
                if !apply_tab_event(&mut self.state, tab_id, event) {
                    return;
                }
            }
        }
        self.sync(window, cx);
    }

    /// Cancels the tab's pending dialog, if any (dropping it answers Cancel / Stay), and hides
    /// it in the chrome.
    fn dismiss_dialog(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if self.dialogs.remove(tab_id).is_some() {
            let id = tab_id.to_owned();
            self.chrome
                .update(cx, |chrome, cx| chrome.close_dialog(&id, cx));
        }
    }

    /// Drops what the browser knew about a tab's page (its webview is gone).
    fn forget(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        self.dismiss_dialog(tab_id, cx);
        self.protected.forget(tab_id);
        self.blocked.remove(tab_id);
        self.opened_by_page.remove(tab_id);
        self.fullscreen.remove(tab_id);
        self.dead.remove(tab_id);
    }

    /// Gives keyboard focus to the tab's webview (after it was opened or loaded), or to its
    /// open dialog.
    fn focus_tab(&self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A page waiting on its dialog: the dialog takes the focus (keys must reach it).
        let id = tab_id.to_owned();
        if self.dialogs.contains_key(tab_id)
            && self
                .chrome
                .update(cx, |chrome, cx| chrome.focus_dialog_of(&id, cx))
        {
            return;
        }
        if let Some(page) = self.pages.get(tab_id) {
            window.focus(&page.view.focus_handle(cx), cx);
        }
    }

    /// After every change: webviews for the visible tabs, the shield, the chrome, focus and the
    /// session.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A dialog whose tab is gone is cancelled (dropping it answers Cancel / Stay).
        retain_open_tabs(&mut self.dialogs, &self.state);
        let visible = visible_tabs(&self.state);
        for id in tabs_to_open(&visible, |id| self.pages.contains_key(id), &self.dead) {
            if let Some(url) = self.state.tab_mut(&id).map(|t| t.url.clone()) {
                self.open_page(&id, &url, window, cx);
            }
        }
        // Hidden pages stop painting and see `visibilityState` "hidden".
        for (id, page) in &self.pages {
            page.view.read(cx).page().set_hidden(!visible.contains(id));
        }
        // A hidden page never keeps keyboard focus.
        let hidden_focused = self
            .pages
            .iter()
            .any(|(id, p)| !visible.contains(id) && p.view.focus_handle(cx).is_focused(window));
        if hidden_focused {
            match visible.iter().find(|id| self.state_active(id)) {
                Some(id) => self.focus_tab(&id.clone(), window, cx),
                None => window.focus(&self.chrome.focus_handle(cx), cx),
            }
        }

        let (shown, notice) =
            fullscreen_on_screen(&visible, &self.fullscreen, &self.fullscreen_shown);
        self.fullscreen_shown = shown;
        if let Some(on) = notice {
            self.chrome
                .update(cx, |chrome, cx| chrome.set_fullscreen(on, cx));
        }

        if self.state.shield.enabled != self.shield_enabled {
            self.shield_enabled = self.state.shield.enabled;
            browser_webview::set_shield_enabled(self.shield_enabled);
        }
        let active = visible.iter().find(|id| self.state_active(id)).cloned();
        self.state.shield.blocked_on_active_tab = active
            .and_then(|id| self.blocked.get(&id).copied())
            .unwrap_or(0);

        let views: HashMap<String, AnyView> = self
            .pages
            .iter()
            .map(|(id, p)| (id.clone(), p.view.clone().into()))
            .collect();
        if self.state.protected_content {
            self.protected.close_all();
        }
        let prompts = self.protected.open().clone();
        let state = self.state.clone();
        self.chrome.update(cx, |chrome, cx| {
            chrome.set_views(views, cx);
            chrome.set_protected_content_prompts(prompts, cx);
            if chrome.state() != &state {
                chrome.set_state(state, cx);
            }
        });
        self.schedule_save(cx);
    }

    fn state_active(&self, tab_id: &str) -> bool {
        self.state
            .spaces
            .iter()
            .find(|s| s.id == self.state.active_space_id)
            .and_then(|s| s.active_tab_id.as_deref())
            == Some(tab_id)
    }

    /// Writes the session once no change came for [`SAVE_DELAY`].
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if !self.session.changed(&self.state) {
            return;
        }
        self.save_generation += 1;
        let generation = self.save_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, _| {
                if this.save_generation == generation {
                    this.save_now();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Writes the session now if it changed (on quit and when the window closes).
    fn save_now(&mut self) {
        self.session.save(&self.state);
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.save_now();
    }
}

impl Render for Browser {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.chrome.clone())
    }
}
