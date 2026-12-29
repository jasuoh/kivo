//! The window's root view: owns the `State` (single source of truth), the chrome and one
//! webview per open tab. Chrome commands go through `State::apply` and their `Effect`s run on
//! the webviews; webview events update the model; every change re-renders the chrome and saves
//! the session (shortly after a change). Contract: `docs/contracts/bridge.md`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyView, App, ClipboardItem, Context, DispatchPhase, Entity, Focusable as _, IntoElement,
    MouseButton, MouseUpEvent, Render, Subscription, Task, Window, canvas, div, prelude::*, px,
};
use suvo_chrome::{
    BarMode, Chrome, DeviceReply, DialogReply, DialogRequest, DownloadAction, ExitFullscreen,
    FindAction, FindKind, Hint, ListImportSources, NotificationReply, PageMenuAction,
    PageMenuReply, ProtectedContentReply, Theme, VimLabel, without_userinfo,
};
use suvo_model::downloads::Downloads;
use suvo_model::{
    Command, Decision, DevicePrompts, Devices, Effect, History, ProtectedContentPrompts, State,
    Zoom,
};
use suvo_webview::policy::DropRefused;
use suvo_webview::{
    ContextMenu, DeviceRequest, DownloadEvent, Edit, Event, FileChooser, JsDialog,
    NotificationRequest, PageShortcut, PrintRequest, Printed, SignIn, VimAction, VimMode, WebView,
};

use crate::filters::FilterLists;
use crate::import::{Importer, Running};
use crate::menu::menu_items;
use crate::session::Session;
use crate::tabs::{
    ClickShows, Keep, blocked_storage_notice, changes_storage, close_page_opened_tab,
    devices_in_use, dialog_request, discard_threshold, discarded_tabs, ends_download_page,
    fullscreen_on_screen, images_to_release, navigation_pending, notification_click,
    opened_only_to_download, opener_is_open, page_may_close, page_urls, record_page_event,
    record_shown, reopen_url, retain_open_tabs, revived_tab, session_state, should_discard,
    show_committed_url, shows_openers_page, sign_in_outdated, sign_in_request, space_keeps_storage,
    tabs_to_open, tabs_with_new_storage, track_hidden, upload_label, visible_tabs,
};

/// How long after a change the session is written, together with the changes until then.
const SAVE_DELAY: Duration = Duration::from_millis(500);

/// The longest pause between two checks for hidden pages to discard.
const DISCARD_CHECK_MAX: Duration = Duration::from_secs(30);

/// How often the age of the running build is checked (#29).
const BUILD_AGE_CHECK: Duration = Duration::from_secs(24 * 60 * 60);

const NO_FILE_DIALOG: &str =
    "The file dialog could not be opened. Suvo needs xdg-desktop-portal for it.";

/// How often to ask for new versions, and how long to wait after a failure (say, no network yet).
const VERSION_CHECK: Duration = Duration::from_secs(24 * 60 * 60);
const VERSION_RETRY: Duration = Duration::from_secs(60 * 60);

struct Page {
    view: Entity<WebView>,
    _events: Subscription,
}

/// What a page waits on.
enum Dialog {
    Js(JsDialog),
    /// Requests that one sign-in answers ([`SignIn::same_question`]); never empty.
    SignIn(Vec<SignIn>),
}

/// The page of a closed tab whose download still runs ([`Browser::close_download_tab`]).
struct DownloadPage {
    /// The tab whose page opened it.
    opener: String,
    space_id: String,
    storage: Option<String>,
    /// Dropping it closes the browser, which cancels the download.
    _view: Entity<WebView>,
    _events: Subscription,
}

/// A page being printed: Chromium writes it, then the system's dialog is open.
struct Printing {
    tab_id: String,
    dialog: bool,
}

pub struct Browser {
    state: State,
    chrome: Entity<Chrome>,
    /// One webview per tab that has been shown (or opened by a page), by tab id. A tab gets its
    /// webview when it first becomes visible, so a restored session loads only what is shown.
    /// A page hidden for longer than `discard_after` is dropped (discarded); showing its tab
    /// again opens a new one at the tab's last committed URL.
    pages: HashMap<String, Page>,
    /// When each hidden page was hidden.
    hidden_since: HashMap<String, Instant>,
    /// The `SUVO_DISCARD_AFTER_SECS` setting; zero turns discarding off.
    discard_after: Duration,
    /// Requests the shield blocked on each tab's current page.
    blocked: HashMap<String, u32>,
    /// Tabs a page opened (popup or link opened in a new tab): only these may close themselves.
    /// Values: the tab whose page opened it, shown again when it closes itself.
    opened_by_page: HashMap<String, String>,
    /// The last tab a page opened itself, and when.
    last_popup: Option<(String, Instant)>,
    /// The URL of what each tab's page shows ([`page_urls`]).
    shown_urls: HashMap<String, String>,
    /// The last URL each tab's page committed in this run: a discarded tab reopens there.
    committed: HashMap<String, String>,
    /// Tabs whose browser died without the app closing it: no new webview until a user action
    /// ([`revived_tab`]).
    dead: HashSet<String>,
    /// Tabs whose page is fullscreen (hidden tabs stay fullscreen until they leave it).
    fullscreen: HashSet<String>,
    /// The visible fullscreen tabs at the last `sync`: a tab that joins them gets the notice.
    fullscreen_shown: Vec<String>,
    /// The dialog each tab's page waits on; the chrome draws it. Dropping one unanswered
    /// cancels it.
    dialogs: HashMap<String, Dialog>,
    /// The open context menu and the tab whose page it belongs to.
    menu: Option<(String, ContextMenu)>,
    /// "Play protected content on <origin>?" prompts and the page loads that asked (#89).
    protected: ProtectedContentPrompts,
    /// Who may use the camera and the microphone, and the open prompts about it (#150).
    devices: DevicePrompts,
    /// The requests that wait for the tab's prompt. Dropping one refuses it.
    device_requests: HashMap<String, Vec<DeviceRequest>>,
    /// The page's open request to show notifications, by tab (#150). Dropping it refuses it.
    notification_requests: HashMap<String, NotificationRequest>,
    /// The tabs where the user closed that prompt without an answer: not again until the page goes.
    notifications_dismissed: HashSet<String>,
    /// The tabs whose page uses the camera or the microphone now.
    devices_in_use: HashMap<String, Devices>,
    shield_enabled: bool,
    /// [`suvo_model::ShieldState::off_sites`] as the pages use them.
    shield_off_sites: Vec<String>,
    session: Session,
    /// The local history; the chrome's command bar searches it.
    history: Rc<RefCell<History>>,
    /// A write of the session is due ([`SAVE_DELAY`]).
    save_scheduled: bool,
    /// The open system file dialog, one at a time: the tab whose page asked, and where the choice
    /// goes (`None` once that page is gone).
    choosing: Option<(String, Option<FileChooser>)>,
    /// The system's dialog for the folder of an extension is open.
    choosing_extension: bool,
    /// What is being printed, until the print dialog is closed.
    printing: Option<Printing>,
    /// This run's downloads (in memory only), shown in the sidebar.
    downloads: Downloads,
    /// The pages of tabs that a page opened only to download, by download id: the tab is gone,
    /// its browser stays until the download ends, because it would take the download with it.
    download_pages: HashMap<u32, DownloadPage>,
    filter_lists: FilterLists,
    /// The day the filter lists in use were downloaded, if known.
    filters_date: Option<String>,
    /// "Update filter lists" is running: a second one is refused (#82).
    updating_filters: bool,
    importer: Importer,
    /// The profiles of other browsers the settings show (#101).
    import_sources: Vec<suvo_import::Source>,
    /// The import that runs: a second one is refused.
    importing: Option<Running>,
    /// Asks for new versions while the user wants that; dropping it stops a running request.
    version_check: Option<Task<()>>,
    _subscriptions: [Subscription; 11],
}

/// Whether the file dialog is Plasma's ([`upload_label`]).
fn on_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|names| names.split(':').any(|n| n == "KDE"))
}

impl Browser {
    /// Builds the chrome for `state` and subscribes to its commands. Call inside the window's
    /// build closure: the first frame already reports `ContentBounds`.
    pub fn new(
        state: State,
        session: Session,
        history: History,
        (filter_lists, filters_date): (FilterLists, Option<String>),
        importer: Importer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let history = Rc::new(RefCell::new(history));
        let chrome = cx.new(|cx| {
            let mut chrome = Chrome::new(state.clone(), Theme::default(), window, cx);
            chrome.set_history(history.clone());
            chrome
        });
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
                match this.dialogs.remove(&reply.tab_id) {
                    Some(Dialog::Js(dialog)) if reply.accept => dialog.accept(&reply.input),
                    Some(Dialog::SignIn(requests)) if reply.accept => {
                        for request in requests {
                            request.accept(&reply.input, &reply.password);
                        }
                    }
                    // Dropping it cancels.
                    _ => {}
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
                this.protected.answer(&reply.tab_id, reply.allow);
                if reply.allow {
                    this.on_command(Command::SetProtectedContent { enabled: true }, window, cx);
                } else {
                    this.sync(window, cx);
                }
            },
        );
        let devices = cx.subscribe_in(
            &chrome,
            window,
            |this, _, reply: &DeviceReply, window, cx| {
                this.on_device_reply(reply, window, cx);
            },
        );
        let notifications = cx.subscribe_in(
            &chrome,
            window,
            |this, _, reply: &NotificationReply, window, cx| {
                this.on_notification_reply(reply, window, cx);
            },
        );
        // The user acted on a download in the sidebar.
        let download_actions =
            cx.subscribe(
                &chrome,
                |this, _, action: &DownloadAction, _| match *action {
                    DownloadAction::Cancel(id) => suvo_webview::cancel_download(id),
                    DownloadAction::Open(id) => this
                        .downloads
                        .get(id)
                        .map(crate::downloads::open)
                        .unwrap_or_default(),
                    DownloadAction::ShowInFolder(id) => this
                        .downloads
                        .get(id)
                        .map(crate::downloads::show_in_folder)
                        .unwrap_or_default(),
                },
            );
        // The user searches in a page, or closed its find bar.
        let find = cx.subscribe_in(
            &chrome,
            window,
            |this, _, action: &FindAction, window, cx| match &action.kind {
                FindKind::Search {
                    text,
                    forward,
                    step,
                } => this.with_page(&action.tab_id, cx, |p| p.find(text, *forward, *step)),
                FindKind::Close => {
                    this.with_page(&action.tab_id, cx, |p| p.stop_finding());
                    if visible_tabs(&this.state).contains(&action.tab_id) {
                        this.focus_tab(&action.tab_id, window, cx);
                    }
                }
            },
        );
        // The context menu of a page closed.
        let menu = cx.subscribe_in(
            &chrome,
            window,
            |this, _, reply: &PageMenuReply, window, cx| {
                if let Some(page) = this.pages.get(&reply.tab_id) {
                    page.view
                        .update(cx, |view, cx| view.set_menu_open(false, cx));
                }
                let menu = this.menu.take().filter(|(tab, _)| *tab == reply.tab_id);
                if let (Some((tab_id, menu)), Some(action)) = (menu, reply.action) {
                    this.on_menu_action(&tab_id, &menu, action, window, cx);
                }
            },
        );
        let import_sources = cx.subscribe(&chrome, |this, _, _: &ListImportSources, cx| {
            this.list_import_sources(cx);
        });
        // The last changes are written on quit, without waiting for [`SAVE_DELAY`]. Closing the
        // window releases this view before the app quits: `Drop` writes them then.
        let quit = cx.on_app_quit(|this, _| {
            this.save_now();
            async {}
        });
        suvo_webview::set_shield_enabled(state.shield.enabled);
        suvo_webview::set_shield_off_sites(&state.shield.off_sites);
        let mut this = Self {
            shield_off_sites: state.shield.off_sites.clone(),
            shield_enabled: state.shield.enabled,
            state,
            chrome,
            pages: HashMap::new(),
            hidden_since: HashMap::new(),
            discard_after: discard_threshold(std::env::var_os("SUVO_DISCARD_AFTER_SECS")),
            blocked: HashMap::new(),
            opened_by_page: HashMap::new(),
            last_popup: None,
            shown_urls: HashMap::new(),
            committed: HashMap::new(),
            dead: HashSet::new(),
            fullscreen: HashSet::new(),
            fullscreen_shown: Vec::new(),
            dialogs: HashMap::new(),
            menu: None,
            protected: ProtectedContentPrompts::default(),
            devices: DevicePrompts::default(),
            device_requests: HashMap::new(),
            notification_requests: HashMap::new(),
            notifications_dismissed: HashSet::new(),
            devices_in_use: HashMap::new(),
            session,
            history,
            save_scheduled: false,
            choosing: None,
            choosing_extension: false,
            printing: None,
            downloads: Downloads::default(),
            download_pages: HashMap::new(),
            filter_lists,
            filters_date,
            updating_filters: false,
            importer,
            import_sources: Vec::new(),
            importing: None,
            version_check: None,
            _subscriptions: [
                commands,
                exit_fullscreen,
                replies,
                protected,
                devices,
                notifications,
                download_actions,
                find,
                menu,
                import_sources,
                quit,
            ],
        };
        this.sync(window, cx);
        this.show_filter_lists(cx);
        if this.state.onboarding {
            this.list_import_sources(cx);
        }
        this.start_discard_timer(window, cx);
        this.start_build_age_check(cx);
        this.listen_for_relaunches(window, cx);
        this.listen_for_downloads(window, cx);
        this
    }

    /// Turns downloads on (into the XDG download folder) and keeps the sidebar's panel current.
    /// Without an absolute `HOME` downloads stay refused.
    fn listen_for_downloads(&self, window: &Window, cx: &mut Context<Self>) {
        let dir = crate::downloads::dir(
            std::env::var_os("HOME"),
            std::env::var_os("XDG_CONFIG_HOME"),
        );
        let Some(mut events) = dir.and_then(suvo_webview::enable_downloads) else {
            eprintln!("suvo: downloads off (no HOME, or enabled twice)");
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                let updated =
                    this.update_in(cx, |this, window, cx| this.on_download(event, window, cx));
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_download(&mut self, event: DownloadEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            DownloadEvent::Started { download, browser } => {
                self.close_download_tab(download.id, browser, window, cx);
                self.downloads.start(download);
            }
            DownloadEvent::Updated { id, state } => {
                if state.is_finished() {
                    self.download_pages.remove(&id);
                }
                self.downloads.update(id, state);
            }
            DownloadEvent::Moved { id, path } => self.downloads.moved(id, path),
            DownloadEvent::Blocked { origin } => {
                let notice = format!("Blocked a download from {origin}");
                self.chrome
                    .update(cx, |chrome, cx| chrome.show_error(notice, cx));
                return;
            }
        }
        let items = self.downloads.items().to_vec();
        self.chrome
            .update(cx, |chrome, cx| chrome.set_downloads(items, cx));
    }

    /// Closes the empty tab of a link that opened a new tab only to download (`target="_blank"`):
    /// its page never commits. The user would close it, and the download with it.
    fn close_download_tab(
        &mut self,
        download: u32,
        browser: Option<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self
            .pages
            .iter()
            .find(|(_, p)| browser.is_some() && p.view.read(cx).page().id() == browser)
            .map(|(id, _)| id.clone())
            .filter(|id| {
                opened_only_to_download(&self.state, &self.committed, &self.opened_by_page, id)
            })
        else {
            return;
        };
        if let (Some(page), Some(space)) = (self.pages.get(&tab_id), self.state.space_of(&tab_id)) {
            let view = page.view.clone();
            view.read(cx).page().set_hidden(true);
            // Its opener can still navigate or script it: it ends with the first event that shows
            // it does more, and at the latest with its opener's tab (`sync`).
            let events = cx.subscribe(&view, move |this, _, event: &Event, _| {
                if ends_download_page(event) {
                    this.download_pages.remove(&download);
                }
            });
            let page = DownloadPage {
                opener: self
                    .opened_by_page
                    .get(&tab_id)
                    .cloned()
                    .unwrap_or_default(),
                space_id: space.id.clone(),
                storage: self.state.storage_of_space(space).map(str::to_owned),
                _view: view,
                _events: events,
            };
            self.download_pages.insert(download, page);
        }
        self.close_page_tab(&tab_id, window, cx);
        self.sync(window, cx);
    }

    /// Closes a tab a page opened; its opener is shown again, not the neighbour (which may be
    /// discarded), and takes the keyboard focus if the tab had it.
    fn close_page_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let had_focus = self.pages.get(tab_id).is_some_and(|p| {
            let page = p.view.focus_handle(cx);
            self.chrome.read(cx).has_focus(&page, window)
        }) || self.chrome.read(cx).is_dialog_focused(tab_id, window, cx);
        // Of this tab, or of one that stops being shown with it.
        let sign_in_had_focus = self.sign_in_focused(window, cx);
        let opener = self.opened_by_page.get(tab_id).cloned();
        if let Ok(Effect::Closed { tab_ids }) =
            close_page_opened_tab(&mut self.state, tab_id, opener.as_deref())
        {
            for id in tab_ids {
                self.pages.remove(&id);
                self.forget(&id, cx);
            }
        }
        self.sync(window, cx);
        // The page shown now may have closed this one to get the rest of a password, itself or in
        // a dialog of its own: it takes only the focus that the closed page had.
        if sign_in_had_focus && !self.sign_in_focused(window, cx) {
            self.rest_focus(window, cx);
        } else if had_focus
            && !sign_in_had_focus
            // `sync` closed a tab's menu or a space's panel: no page gets the keys meant for it.
            && !self.chrome.read(cx).is_focus_resting(window)
        {
            self.focus_active(window, cx);
        } else {
            self.chrome
                .update(cx, |chrome, _| chrome.keep_focus_from_dialogs());
        }
    }

    /// A later launch on the same profile (#107): its page URLs ([`crate::relaunch_urls`]) open
    /// as tabs in the active space, and the window comes forward even without one.
    fn listen_for_relaunches(&self, window: &Window, cx: &mut Context<Self>) {
        let mut relaunches = suvo_webview::relaunches();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(args) = relaunches.next().await {
                let urls = crate::relaunch_urls(args);
                let updated = this.update_in(cx, |this, window, cx| {
                    this.chrome
                        .update(cx, |chrome, cx| chrome.close_menus(window, cx));
                    for url in urls {
                        this.on_command(Command::NewTab { input: Some(url) }, window, cx);
                    }
                    window.activate_window();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Checks for hidden pages to discard on a timer (never per frame): every `discard_after`,
    /// at most every [`DISCARD_CHECK_MAX`], so a page goes at most that much after its time.
    fn start_discard_timer(&self, window: &Window, cx: &mut Context<Self>) {
        if self.discard_after.is_zero() {
            return;
        }
        let period = self
            .discard_after
            .clamp(Duration::from_secs(1), DISCARD_CHECK_MAX);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(period).await;
                if this
                    .update_in(cx, |this, window, cx| this.discard_hidden(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Tells the chrome when the Chromium in this build is older than 60 days (#29): at the start
    /// and once a day, from the date in the binary and the clock, never over the network.
    fn start_build_age_check(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let checked = this.update(cx, |this, cx| {
                    let outdated = suvo_model::build_outdated(
                        suvo_webview::CHROMIUM_RELEASED,
                        crate::history::now(),
                    );
                    this.chrome
                        .update(cx, |chrome, cx| chrome.set_build_outdated(outdated, cx));
                });
                if checked.is_err() {
                    break;
                }
                cx.background_executor().timer(BUILD_AGE_CHECK).await;
            }
        })
        .detach();
    }

    /// Follows the "New versions" switch (#191): on asks now and then once a day, off stops at once.
    fn check_new_versions(&mut self, cx: &mut Context<Self>) {
        if !self.state.new_versions {
            if self.version_check.take().is_some() {
                self.chrome
                    .update(cx, |chrome, cx| chrome.set_new_version(None, cx));
            }
            return;
        }
        if self.version_check.is_some() {
            return;
        }
        self.version_check = Some(cx.spawn(async move |this, cx| {
            loop {
                let pause = match crate::new_version::check().await {
                    Ok(new) => {
                        let told = this.update(cx, |this, cx| {
                            this.chrome
                                .update(cx, |chrome, cx| chrome.set_new_version(new, cx));
                        });
                        if told.is_err() {
                            break;
                        }
                        VERSION_CHECK
                    }
                    Err(error) => {
                        eprintln!("app: cannot look for a new version: {error}");
                        VERSION_RETRY
                    }
                };
                cx.background_executor().timer(pause).await;
            }
        }));
    }

    /// Drops the pages that have been hidden for `discard_after` and that nothing keeps
    /// ([`should_discard`]): their browsers close and their renderer memory is released. The
    /// tabs stay as they are in the model; only showing one opens it again (`sync`).
    fn discard_hidden(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let discard: Vec<String> = self
            .pages
            .iter()
            .filter(|(id, page)| {
                let page = page.view.read(cx).page();
                let keep = Keep {
                    audio: page.played_audio(),
                    fullscreen: self.fullscreen.contains(*id),
                    dialog: self.dialogs.contains_key(*id)
                        || self.choosing.as_ref().is_some_and(|(tab, _)| tab == *id)
                        || self.printing.as_ref().is_some_and(|p| p.tab_id == **id)
                        || self.device_requests.contains_key(*id)
                        || self.notification_requests.contains_key(*id),
                    capturing: self.devices_in_use.contains_key(*id),
                    notifies: self.committed.get(*id).is_some_and(|url| {
                        let origin = suvo_model::origin(url);
                        self.state.site_notifications(id, &origin) == Some(true)
                    }),
                    typed: page.typed(),
                    downloading: page.downloading(),
                };
                let hidden_for = self.hidden_since.get(*id).map(|since| now - *since);
                should_discard(hidden_for, self.discard_after, keep)
            })
            .map(|(id, _)| id.clone())
            .collect();
        if discard.is_empty() {
            return;
        }
        for id in &discard {
            // Dropping the webview closes its browser without `beforeunload`.
            self.pages.remove(id);
            self.forget(id, cx);
            if let Some(tab) = self.state.tab_mut(id) {
                tab.loading = false;
            }
        }
        self.sync(window, cx);
    }

    /// Applies a chrome command and executes its effect.
    pub fn on_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let user_command = command.clone();
        // A bookmark names a committed page only: not a typed target still loading, whose tab
        // still has the old page's title.
        if command == Command::ToggleBookmark
            && let Some(tab_id) = self.active_tab_id()
            && navigation_pending(
                &self.state,
                &self.committed,
                self.pages.contains_key(&tab_id),
                &tab_id,
            )
        {
            self.chrome.update(cx, |chrome, cx| {
                chrome.show_error("Wait until the page has loaded to bookmark it.", cx)
            });
            return;
        }
        if let Command::CloseTab { tab_id } = &command {
            show_committed_url(&mut self.state, &self.committed, tab_id);
        }
        if let Command::ForgetSiteDevices { storage, origin } = &command {
            self.devices.forget_site(origin);
            suvo_webview::set_notifications(storage.as_deref(), origin, None);
        }
        let before = changes_storage(&command).then(|| self.state.clone());
        let active_before = self.active_tab_id();
        let mut active_closed = false;
        let effect = match self.state.apply(command) {
            Ok(effect) => effect,
            Err(error) => {
                self.chrome
                    .update(cx, |chrome, cx| chrome.show_error(error.to_string(), cx));
                return;
            }
        };
        // Clearing history and deleting a space delete visits.
        let cleared = crate::history::on_effect(
            &mut self.history.borrow_mut(),
            &user_command,
            &effect,
            crate::history::now(),
        );
        if let Err(error) = cleared {
            eprintln!("app: cannot delete from the history file: {error}");
            self.notify_user("The history could not be deleted from the disk.", cx);
        }
        if let Some(running) = &mut self.importing {
            running.on_effect(&user_command, &effect);
        }
        if let Some(tab_id) = revived_tab(&user_command, &effect) {
            // A user action on a tab whose browser died: `sync` (or `Load`) gives it a new one.
            self.dead.remove(&tab_id);
        }
        // A user navigation in a tab whose page waits on a dialog cancels the dialog first:
        // the page cannot hold its tab (the navigation would wait on the dialog otherwise).
        if let Effect::Load { tab_id, .. }
        | Effect::GoBack { tab_id }
        | Effect::GoForward { tab_id }
        | Effect::Reload { tab_id }
        | Effect::ReloadUncached { tab_id } = &effect
        {
            let focused = self.chrome.read(cx).is_dialog_focused(tab_id, window, cx);
            self.dismiss_dialog(tab_id, cx);
            if focused {
                self.focus_tab(tab_id, window, cx);
            }
        }
        // Before a page is loaded again because of it.
        self.sync_shield();
        let effect = match effect {
            // The new page is on its way, and follows the new setting. Loading the tab again would
            // bring the last page back.
            Effect::Reload { tab_id }
                if matches!(user_command, Command::SetSiteShield { .. })
                    && navigation_pending(
                        &self.state,
                        &self.committed,
                        self.pages.contains_key(&tab_id),
                        &tab_id,
                    ) =>
            {
                Effect::SendState
            }
            effect => effect,
        };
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
                    self.chrome
                        .update(cx, |chrome, cx| chrome.set_link_target(&tab_id, "", cx));
                    self.open_page(&tab_id, &url, window, cx);
                }
                self.focus_tab(&tab_id, window, cx);
            }
            Effect::ClearHistory { .. } => {}
            Effect::UpdateFilterLists => {
                self.update_filter_lists(cx);
                return;
            }
            Effect::Import {
                source_id,
                space_id,
            } => {
                self.import(&source_id, space_id, window, cx);
                return;
            }
            Effect::ChooseExtension => {
                self.choose_extension(window, cx);
                return;
            }
            Effect::Closed { tab_ids } => {
                active_closed = active_before.is_some_and(|id| tab_ids.contains(&id));
                for id in tab_ids {
                    // Dropping the webview closes its browser.
                    self.pages.remove(&id);
                    self.forget(&id, cx);
                }
            }
            Effect::GoBack { tab_id } => self.with_page(&tab_id, cx, |p| p.go_back()),
            Effect::GoForward { tab_id } => self.with_page(&tab_id, cx, |p| p.go_forward()),
            Effect::Reload { tab_id } => self.with_page(&tab_id, cx, |p| p.reload()),
            Effect::ReloadUncached { tab_id } => {
                self.with_page(&tab_id, cx, |p| p.reload_uncached())
            }
            Effect::Print { tab_id } => self.with_page(&tab_id, cx, |p| p.print()),
            Effect::Zoom { tab_id, zoom } => self.with_page(&tab_id, cx, |p| match zoom {
                Zoom::In => p.zoom_in(),
                Zoom::Out => p.zoom_out(),
                Zoom::Reset => p.zoom_reset(),
            }),
            Effect::OpenDevTools { tab_id } => self.with_page(&tab_id, cx, |p| p.open_dev_tools()),
        }
        let reopened = before.map(|before| self.storage_changed(&before, cx));
        self.sync(window, cx);
        // The page that had the focus is gone: its successor takes it.
        let reopened = reopened.is_some_and(|tabs| {
            self.active_tab_id()
                .is_some_and(|active| tabs.contains(&active))
        });
        // In split view both halves stay on screen: the keys follow the active one.
        let left_behind = matches!(user_command, Command::ActivateTab { .. })
            && self.pages.iter().any(|(id, page)| {
                !self.state_active(id) && page.view.focus_handle(cx).is_focused(window)
            });
        if active_closed || reopened || left_behind {
            self.focus_active(window, cx);
        }
    }

    /// Gives keyboard focus to the active tab, or to the chrome if no page is shown: without a
    /// focused element no key arrives, not even a shortcut.
    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_tab_id() {
            Some(id) if self.pages.contains_key(&id) => self.focus_tab(&id, window, cx),
            _ => self.focus_chrome(window, cx),
        }
    }

    fn focus_chrome(&self, window: &mut Window, cx: &mut Context<Self>) {
        let own = self.chrome.focus_handle(cx);
        self.chrome
            .update(cx, |chrome, cx| chrome.give_focus(&own, window, cx));
    }

    /// Downloads the filter lists and blocks with them from the next request on, without a
    /// restart. Runs only for the user's command (decision 0003), one at a time. If it fails, the
    /// lists in use stay.
    fn update_filter_lists(&mut self, cx: &mut Context<Self>) {
        if self.updating_filters {
            self.notify_user("The filter lists are already being updated.", cx);
            return;
        }
        self.updating_filters = true;
        self.show_filter_lists(cx);
        self.notify_user("Updating the filter lists\u{2026}", cx);
        let lists = self.filter_lists.clone();
        // Compiling the lists takes a moment: not on the UI thread.
        let update = cx
            .background_executor()
            .spawn(async move { crate::filter_update::update(&lists).await });
        cx.spawn(async move |this, cx| {
            let result = update.await;
            this.update(cx, |this, cx| {
                this.updating_filters = false;
                match result {
                    Ok(mut loaded) => {
                        // The user may have turned the shield off.
                        loaded.shield.set_enabled(this.shield_enabled);
                        suvo_webview::set_shield(loaded.shield);
                        this.filters_date = loaded.date;
                        this.notify_user("Filter lists updated.", cx);
                    }
                    Err(error) => {
                        eprintln!("shield: filter lists not updated: {error}");
                        let notice = format!(
                            "Filter lists not updated, the current ones stay in use ({error})."
                        );
                        this.notify_user(notice, cx);
                    }
                }
                this.show_filter_lists(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Looks for the profiles of other browsers and shows them in the settings (#101).
    fn list_import_sources(&self, cx: &mut Context<Self>) {
        let importer = self.importer.clone();
        let sources = cx
            .background_executor()
            .spawn(async move { importer.sources() });
        cx.spawn(async move |this, cx| {
            let sources = sources.await;
            this.update(cx, |this, cx| {
                let shown = sources.iter().map(|s| s.info.clone()).collect();
                this.import_sources = sources;
                this.chrome
                    .update(cx, |chrome, cx| chrome.set_import_sources(shown, cx));
            })
            .ok();
        })
        .detach();
    }

    /// Reads the other browser's profile, then adds what it holds to the space (#101).
    fn import(
        &mut self,
        source_id: &str,
        space_id: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.importing.is_some() {
            self.notify_user("An import is already running.", cx);
            return;
        }
        let Some(source) = self
            .import_sources
            .iter()
            .find(|s| s.info.id == source_id)
            .cloned()
        else {
            return;
        };
        let status = format!("Importing from {}\u{2026}", source.info.browser);
        self.show_import_status(status, true, cx);
        let spaces = &self.state.spaces;
        let history = spaces.iter().any(|s| s.id == space_id && s.history);
        self.importing = Some(Running {
            browser: source.info.browser.clone(),
            space_id,
            history,
            cleared: false,
        });
        let importer = self.importer.clone();
        let read = cx
            .background_executor()
            .spawn(async move { importer.read(&source, history, crate::history::now()) });
        cx.spawn_in(window, async move |this, cx| {
            let profile = read.await;
            this.update_in(cx, |this, window, cx| {
                let Some(running) = this.importing.take() else {
                    return;
                };
                let summary = crate::import::merge(
                    &mut this.state,
                    &mut this.history.borrow_mut(),
                    &running,
                    profile,
                    crate::history::now(),
                );
                this.show_import_status(summary, false, cx);
                this.sync(window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn show_import_status(&self, status: String, running: bool, cx: &mut Context<Self>) {
        self.chrome.update(cx, |chrome, cx| {
            chrome.set_import_status(status, running, cx)
        });
    }

    /// Tells the command bar when the filter lists were last updated.
    fn show_filter_lists(&self, cx: &mut Context<Self>) {
        let status = match &self.filters_date {
            _ if self.updating_filters => "Updating\u{2026}".to_owned(),
            Some(date) => format!("Last updated {date}"),
            None => String::new(),
        };
        self.chrome
            .update(cx, |chrome, cx| chrome.set_filter_lists(status, cx));
    }

    fn notify_user(&self, notice: impl Into<String>, cx: &mut Context<Self>) {
        self.chrome
            .update(cx, |chrome, cx| chrome.show_error(notice, cx));
    }

    /// After a command that may have changed which storage tabs use (#10): closes the pages that
    /// are in the wrong one, with their downloads (`sync` opens the visible ones again), then deletes the storages no
    /// space uses any more. Returns the tabs of those pages.
    fn storage_changed(&mut self, before: &State, cx: &mut Context<Self>) -> Vec<String> {
        let state = &self.state;
        self.download_pages
            .retain(|_, p| space_keeps_storage(state, &p.space_id, p.storage.as_deref()));
        let tabs = tabs_with_new_storage(before, &self.state);
        for id in &tabs {
            self.pages.remove(id);
            self.forget(id, cx);
            if let Some(tab) = self.state.tab_mut(id) {
                tab.loading = false;
            }
        }
        for unused in before.storages().difference(&self.state.storages()) {
            if let Err(error) = suvo_webview::delete_storage(unused.as_deref()) {
                eprintln!("suvo: cannot delete site data: {error}");
                let notice = "Some site data could not be deleted.";
                self.chrome
                    .update(cx, |chrome, cx| chrome.show_error(notice, cx));
            }
        }
        tabs
    }

    fn with_page(&self, tab_id: &str, cx: &Context<Self>, f: impl FnOnce(&suvo_webview::Page)) {
        if let Some(page) = self.pages.get(tab_id) {
            f(page.view.read(cx).page());
        }
    }

    fn open_page(&mut self, tab_id: &str, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let storage = self.state.storage_of_tab(tab_id);
        let view = cx.new(|cx| WebView::new(url, storage, window, cx));
        self.adopt(tab_id, view, window, cx);
    }

    fn adopt(
        &mut self,
        tab_id: &str,
        view: Entity<WebView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Another page than the one before, if there was one.
        self.shown_urls.remove(tab_id);
        let radius = px(self.chrome.read(cx).inner_radius());
        view.update(cx, |view, _| view.set_bottom_radius(radius));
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
                // It would hide the sign-in the user is typing into, or take its keys.
                if self.sign_in_focused(window, cx) {
                    popup.close();
                    return;
                }
                // Nor may it take them just after a page ended a sign-in.
                let focus_rests = self.chrome.read(cx).is_focus_resting(window);
                // Opened after a user gesture (the webview checked it) with its own CEF browser.
                match self.state.open_page_tab(tab_id, url, true) {
                    Some(new_id) => match popup.adopt() {
                        Some(page) => {
                            if url == "about:blank" {
                                // Its opener can write it: it shows a page, under the opener's
                                // origin (Spoofing). CEF reports the commit too, but a download
                                // comes through another channel and can overtake it.
                                self.committed.insert(new_id.clone(), url.clone());
                            }
                            // Whatever it asked for: until that commits, its opener can write it.
                            self.chrome.update(cx, |chrome, cx| {
                                chrome.set_opener(&new_id, tab_id, opener_url, cx)
                            });
                            let view = cx.new(|cx| WebView::from_page(page, window, cx));
                            self.adopt(&new_id, view, window, cx);
                            self.opened_by_page
                                .insert(new_id.clone(), tab_id.to_owned());
                            self.last_popup = Some((new_id.clone(), Instant::now()));
                            if !focus_rests {
                                self.focus_tab(&new_id, window, cx);
                            }
                        }
                        None => {
                            let _ = self.state.close_tab(&new_id);
                        }
                    },
                    None => popup.close(),
                }
            }
            Event::OpenInNewTab(url) => {
                self.open_link(tab_id, url, window, cx);
                return;
            }
            Event::ContextMenu(menu) => {
                self.open_menu(tab_id, menu, window, cx);
                return;
            }
            Event::ContextMenuReset => {
                self.chrome
                    .update(cx, |chrome, cx| chrome.close_page_menu(tab_id, cx));
                return;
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
                match self.show_dialog(tab_id, request, window, cx) {
                    Some(true) => dialog.accept(""),
                    Some(false) => dialog.cancel(),
                    // Replaces (and so cancels) an older dialog of the tab, as the chrome does.
                    None => {
                        self.dialogs
                            .insert(tab_id.to_owned(), Dialog::Js(dialog.clone()));
                    }
                }
                return;
            }
            Event::SignIn(request) => {
                if let Some(Dialog::SignIn(open)) = self.dialogs.get_mut(tab_id)
                    && open[0].same_question(request)
                {
                    open.push(request.clone());
                    return;
                }
                let shown = sign_in_request(&request.url, request.proxy.as_deref());
                if self.show_dialog(tab_id, shown, window, cx).is_some() {
                    request.cancel();
                } else {
                    self.dialogs
                        .insert(tab_id.to_owned(), Dialog::SignIn(vec![request.clone()]));
                }
                return;
            }
            Event::SignInReset => {
                self.dismiss_sign_in(tab_id, window, cx);
                return;
            }
            Event::FileChooser(chooser) => {
                self.choose_files(tab_id, chooser, window, cx);
                return;
            }
            Event::FolderRefused => {
                let notice = "The page wants a whole folder. Suvo cannot upload folders yet.";
                return self.notify_user(notice, cx);
            }
            Event::DialogReset => {
                // CEF means its JavaScript dialogs; sign-ins have their own reset.
                if matches!(self.dialogs.get(tab_id), Some(Dialog::Js(_))) {
                    self.dismiss_dialog(tab_id, cx);
                }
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
                    self.dismiss_sign_in(tab_id, window, cx);
                    self.forget(tab_id, cx);
                    self.dead.insert(tab_id.to_owned());
                    // The load died with the browser: no spinner until the tab is revived.
                    if let Some(tab) = self.state.tab_mut(tab_id) {
                        tab.loading = false;
                    }
                    let blocked = suvo_webview::shared_storage_blocked();
                    if let Some(notice) = blocked_storage_notice(&self.state, tab_id, blocked) {
                        self.notify_user(notice, cx);
                    }
                    self.sync(window, cx);
                    return;
                }
                self.close_page_tab(tab_id, window, cx);
            }
            Event::Crashed => {
                self.reset_devices(tab_id);
                self.devices_in_use.remove(tab_id);
                self.chrome.update(cx, |chrome, cx| {
                    chrome.close_page_menu(tab_id, cx);
                    chrome.set_link_target(tab_id, "", cx);
                });
                self.dismiss_sign_in(tab_id, window, cx);
                // Never reloaded automatically: it could crash again at once.
                let Some(tab) = self.state.tab_mut(tab_id) else {
                    return;
                };
                tab.loading = false;
                // Not a typed target that has not committed: another site's page crashed.
                let url = self.committed.get(tab_id).unwrap_or(&tab.url);
                let notice = format!(
                    "The page {} crashed. Reload it to go on.",
                    suvo_model::origin(url)
                );
                self.notify_user(notice, cx);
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
            Event::NotificationClicked(page_url) => {
                let allowed = self
                    .state
                    .site_notifications(tab_id, &suvo_model::origin(page_url));
                let sign_in = self.sign_in_focused(window, cx)
                    || self.chrome.read(cx).is_focus_resting(window);
                let opened = self.last_popup.as_ref().filter(|(id, _)| {
                    self.state_active(id)
                        && self.opened_by_page.get(id).is_some_and(|by| by == tab_id)
                });
                let opened = opened.map(|(_, at)| at.elapsed());
                let shows = notification_click(allowed, sign_in, opened);
                if shows == ClickShows::Tab {
                    self.chrome
                        .update(cx, |chrome, cx| chrome.uncover_page(window, cx));
                    let tab_id = tab_id.to_owned();
                    self.on_command(Command::ActivateTab { tab_id }, window, cx);
                    self.focus_active(window, cx);
                }
                if shows != ClickShows::Nothing {
                    window.activate_window();
                }
                return;
            }
            Event::DeviceRequest(request) => {
                let known = self.state.site_devices(tab_id, &request.origin);
                match self
                    .devices
                    .request(tab_id, &request.origin, request.devices, known)
                {
                    Decision::Allow => return request.allow(),
                    Decision::Refuse => return,
                    Decision::Ask => {
                        let waiting = self.device_requests.entry(tab_id.to_owned());
                        waiting.or_default().push(request.clone());
                    }
                }
            }
            Event::DropRefused(why) => {
                let notice = match why {
                    DropRefused::NotAFile => {
                        "Only files can be dropped into a page, no folders. Nothing was dropped."
                    }
                    DropRefused::Name => {
                        "Files whose names are not valid UTF-8 cannot be dropped into a page. \
                         Nothing was dropped."
                    }
                    DropRefused::TooMany => {
                        "These are too many files to drop at once. Nothing was dropped."
                    }
                };
                return self.notify_user(notice, cx);
            }
            Event::NotificationRequest(request) => {
                if let Some(allow) = self.state.site_notifications(tab_id, &request.origin) {
                    return request.answer(allow);
                }
                // Dropping the request refuses it.
                if self.notifications_dismissed.contains(tab_id) {
                    return;
                }
                self.notification_requests
                    .insert(tab_id.to_owned(), request.clone());
            }
            Event::DevicesInUse(devices) => {
                if devices.any() {
                    self.devices_in_use.insert(tab_id.to_owned(), *devices);
                } else {
                    self.devices_in_use.remove(tab_id);
                }
            }
            Event::DevicesReset => {
                if !self.reset_devices(tab_id) {
                    return;
                }
            }
            Event::FindResult { count, active } => {
                self.chrome.update(cx, |chrome, cx| {
                    chrome.set_find_result(tab_id, *count, *active, cx)
                });
                return;
            }
            Event::FindReset => {
                self.chrome
                    .update(cx, |chrome, cx| chrome.clear_find_result(tab_id, cx));
                return;
            }
            Event::PrintRequested(request) => {
                self.print(tab_id, request.clone(), window, cx);
                return;
            }
            Event::Shortcut(shortcut) => {
                self.on_shortcut(tab_id, *shortcut, window, cx);
                return;
            }
            Event::VimMode(mode) => {
                let mode = match mode {
                    VimMode::Normal => VimLabel::Normal,
                    VimMode::Insert => VimLabel::Insert,
                };
                self.chrome
                    .update(cx, |chrome, cx| chrome.set_vim_label(tab_id, mode, cx));
                return;
            }
            Event::Hints(hints) => {
                let hints = hints.iter().map(|hint| Hint {
                    label: hint.label.clone(),
                    typed: hint.typed,
                    x: hint.x,
                    y: hint.y,
                });
                let hints = hints.collect();
                self.chrome
                    .update(cx, |chrome, cx| chrome.set_hints(tab_id, hints, cx));
                return;
            }
            Event::Vim(action) => {
                self.on_vim_action(tab_id, *action, window, cx);
                return;
            }
            Event::StatusMessage(url) => {
                self.chrome
                    .update(cx, |chrome, cx| chrome.set_link_target(tab_id, url, cx));
                return;
            }
            Event::Tooltip(_) => return,
            Event::Shown(url) => record_shown(&mut self.shown_urls, tab_id, url),
            // Its opener wrote it: it must not be saved under the address the popup asked for.
            Event::TitleChanged(_)
                if shows_openers_page(
                    &tab_id.to_owned(),
                    &self.shown_urls,
                    &self.committed,
                    &self.opened_by_page,
                ) =>
            {
                return;
            }
            event => {
                if let Event::AddressChanged(url) = event {
                    record_shown(&mut self.shown_urls, tab_id, url);
                    self.protected.navigated(tab_id, url);
                    // A page can ask while its successor loads.
                    let before = self.committed.get(tab_id).map(String::as_str);
                    if suvo_model::is_web_url(url) {
                        // Chromium's copy can be out of step: after a crash, from a version that
                        // refused every site, or after prompts that got no answer.
                        let origin = suvo_model::origin(url);
                        let allowed = self.state.site_notifications(tab_id, &origin);
                        let storage = self.state.storage_of_tab(tab_id);
                        suvo_webview::set_notifications(storage, &origin, allowed);
                    }
                    if let Some(Dialog::SignIn(open)) = self.dialogs.get(tab_id)
                        && sign_in_outdated(&open[0].url, before, url)
                    {
                        self.dismiss_sign_in(tab_id, window, cx);
                    }
                }
                if !record_page_event(&mut self.state, &mut self.committed, tab_id, event) {
                    return;
                }
                crate::history::on_page_event(
                    &mut self.history.borrow_mut(),
                    &self.state,
                    tab_id,
                    event,
                    crate::history::now(),
                );
            }
        }
        self.sync(window, cx);
    }

    /// The user answered whether a page may use the camera or the microphone.
    fn on_device_reply(
        &mut self,
        reply: &DeviceReply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_id = &reply.tab_id;
        let requests = self.device_requests.remove(tab_id).unwrap_or_default();
        if let Some(asked) = self.devices.answer(tab_id, reply.allow) {
            if reply.allow {
                requests.iter().for_each(DeviceRequest::allow);
            }
            if reply.remember {
                self.state
                    .remember_devices(tab_id, &asked.origin, asked.devices, reply.allow);
            }
        }
        // Dropping the requests refuses them.
        self.sync(window, cx);
    }

    /// The user answered whether a page may show notifications, or closed the prompt.
    fn on_notification_reply(
        &mut self,
        reply: &NotificationReply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_id = &reply.tab_id;
        if let Some(request) = self.notification_requests.remove(tab_id) {
            match reply.allow {
                Some(allow) => {
                    self.state
                        .remember_notifications(tab_id, &request.origin, allow);
                    request.answer(allow);
                    // The same site can wait for the answer in other tabs.
                    let state = &self.state;
                    self.notification_requests.retain(|tab, waiting| {
                        let allow = state.site_notifications(tab, &waiting.origin);
                        allow.inspect(|allow| waiting.answer(*allow)).is_none()
                    });
                }
                None => {
                    self.notifications_dismissed.insert(tab_id.clone());
                }
            }
        }
        self.sync(window, cx);
    }

    /// The page of the tab is gone, and what it asked for and was allowed with it. Returns whether
    /// a prompt was open.
    fn reset_devices(&mut self, tab_id: &str) -> bool {
        self.device_requests.remove(tab_id);
        self.notifications_dismissed.remove(tab_id);
        let asked = self.notification_requests.remove(tab_id).is_some();
        self.devices.page_gone(tab_id) || asked
    }

    /// Opens `url` from the page of `tab_id` in a new tab behind it, in the same space.
    fn open_link(&mut self, tab_id: &str, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(new_id) = self.state.open_page_tab(tab_id, url, false) {
            self.open_page(&new_id, url, window, cx);
            self.with_page(&new_id, cx, |p| p.set_opened_by_page());
            self.opened_by_page.insert(new_id, tab_id.to_owned());
        }
        self.sync(window, cx);
    }

    /// Shows the context menu for the page of `tab_id`. Late answers count for nothing: the user must
    /// not have gone on, and the page must still have the keyboard focus, since the menu takes the keys.
    fn open_menu(
        &mut self,
        tab_id: &str,
        menu: &ContextMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.pages.get(tab_id) else {
            return;
        };
        if !menu.is_wanted() || !page.view.focus_handle(cx).is_focused(window) {
            return;
        }
        let at = page.view.read(cx).window_position(menu.x, menu.y);
        let items = menu_items(&menu.target, &self.state);
        let opened = self.chrome.update(cx, |chrome, cx| {
            chrome.open_page_menu(tab_id, at, items, cx)
        });
        if opened {
            page.view
                .update(cx, |view, cx| view.set_menu_open(true, cx));
            self.menu = Some((tab_id.to_owned(), menu.clone()));
        }
    }

    /// The user chose an entry of the context menu of `tab_id`'s page.
    fn on_menu_action(
        &mut self,
        tab_id: &str,
        menu: &ContextMenu,
        action: PageMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The commands below work on the active tab: in split view it may be the other one.
        if !self.state_active(tab_id) {
            let tab_id = tab_id.to_owned();
            self.on_command(Command::ActivateTab { tab_id }, window, cx);
        }
        let target = &menu.target;
        let command = match action {
            PageMenuAction::OpenLink | PageMenuAction::OpenImage => {
                let link = action == PageMenuAction::OpenLink;
                let url = if link { &target.link } else { &target.image };
                if let Some(url) = url {
                    self.open_link(tab_id, url, window, cx);
                }
                return;
            }
            PageMenuAction::CopyLink | PageMenuAction::CopyImage => {
                let link = action == PageMenuAction::CopyLink;
                let url = if link { &target.link } else { &target.image };
                if let Some(url) = url {
                    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                }
                return;
            }
            PageMenuAction::Cut => return menu.edit(Edit::Cut),
            PageMenuAction::Copy => return menu.edit(Edit::Copy),
            PageMenuAction::Paste => return menu.edit(Edit::Paste),
            PageMenuAction::SelectAll => return menu.edit(Edit::SelectAll),
            PageMenuAction::Inspect => return menu.inspect(),
            // Always a search, also for text that looks like an address.
            PageMenuAction::Search => Command::NewTab {
                input: Some(self.state.search_engine.search_url(&target.selection)),
            },
            PageMenuAction::Back => Command::GoBack,
            PageMenuAction::Forward => Command::GoForward,
            PageMenuAction::Reload => Command::Reload,
        };
        self.on_command(command, window, cx);
    }

    /// Opens the system's file dialog for a file field of the tab's page. Nothing is chosen
    /// (dropping `chooser`) if the tab is not on screen or a file dialog is open already.
    fn choose_files(
        &mut self,
        tab_id: &str,
        chooser: &FileChooser,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !visible_tabs(&self.state).iter().any(|id| id == tab_id) {
            return;
        }
        if self.choosing.is_some() {
            self.notify_user("Close the open file dialog first.", cx);
            return;
        }
        let picked = crate::upload::choose(crate::upload::Request {
            parent: suvo_chrome::x11_window(window),
            label: upload_label(&chooser.page_url, on_kde()),
            multiple: chooser.multiple,
            accept: chooser.accept.clone(),
        });
        self.choosing = Some((tab_id.to_owned(), Some(chooser.clone())));
        cx.spawn(async move |this, cx| {
            let picked = picked.await;
            this.update(cx, |this, cx| {
                let chooser = this.choosing.take().and_then(|(_, chooser)| chooser);
                match (picked, chooser) {
                    (Ok(Some(paths)), Some(chooser)) => {
                        if !chooser.choose(&paths) {
                            let notice = "Files whose names are not valid UTF-8 cannot be \
                                          uploaded. Nothing was chosen.";
                            this.notify_user(notice, cx);
                        }
                    }
                    (Err(error), _) => {
                        eprintln!("app: no file dialog: {error}");
                        this.notify_user(NO_FILE_DIALOG, cx);
                    }
                    // Cancelled, or the page is gone.
                    _ => {}
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks for the folder of an unpacked extension and adds it (#94). It loads at the next start:
    /// until then the settings show which pages it can read.
    fn choose_extension(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.choosing_extension {
            return;
        }
        self.choosing_extension = true;
        let picked = crate::upload::choose_folder(suvo_chrome::x11_window(window));
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            this.update_in(cx, |this, window, cx| {
                this.choosing_extension = false;
                match picked {
                    Ok(Some(folder)) => match (crate::extensions::read(&folder), folder.to_str()) {
                        (Ok(info), Some(folder)) => {
                            let folder = folder.to_owned();
                            this.on_command(Command::AddExtension { folder, info }, window, cx);
                        }
                        (Err(error), _) => this.notify_user(error, cx),
                        (_, None) => {
                            this.notify_user("The folder's name is not valid UTF-8.", cx);
                        }
                    },
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!("app: no folder dialog: {error}");
                        this.notify_user(NO_FILE_DIALOG, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Has Chromium write what a page wants to print and opens the system's dialog for it. Only for a
    /// page the user sees, and one at a time; else dropping the request cancels it.
    fn print(
        &mut self,
        tab_id: &str,
        request: Arc<PrintRequest>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !visible_tabs(&self.state).iter().any(|id| id == tab_id) {
            return;
        }
        if let Some(printing) = &self.printing {
            let notice = if printing.dialog {
                "Close the open print dialog first."
            } else {
                "Another page is still being printed."
            };
            self.notify_user(notice, cx);
            return;
        }
        self.printing = Some(Printing {
            tab_id: tab_id.to_owned(),
            dialog: false,
        });
        let parent = suvo_chrome::x11_window(window);
        cx.spawn(async move |this, cx| {
            let printed = request.write().await;
            let writing_ended = this.update(cx, |this, cx| {
                if printed.is_none() {
                    this.printing = None;
                    this.notify_user("The page could not be printed.", cx);
                } else if let Some(printing) = &mut this.printing {
                    printing.dialog = true;
                }
            });
            let (Ok(()), Some(Printed { file, title })) = (writing_ended, printed) else {
                return;
            };
            let printed = crate::print::print(parent, &title, &file).await;
            this.update(cx, |this, cx| {
                this.printing = None;
                if let Err(error) = printed {
                    eprintln!("app: no print dialog: {error}");
                    let notice = "The print dialog could not be opened. \
                                  Suvo needs xdg-desktop-portal for it.";
                    this.notify_user(notice, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Every frame (GPUI draws one after a focus change, before the next key): a page never keeps the
    /// focus while its tab waits on a dialog, however it got it (Tab reaches it from the sidebar).
    /// Behind a sign-in the page still runs and would read the password.
    fn keep_keys_from_waiting_pages(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.dialogs.keys().find(|id| {
            self.pages
                .get(*id)
                .is_some_and(|p| p.view.focus_handle(cx).is_focused(window))
        });
        if let Some(dialog) = focused.and_then(|id| self.chrome.read(cx).dialog_focus(id, cx)) {
            window.focus(&dialog, cx);
        }
    }

    /// Every frame: the page shown gets the focus of a prompt that is gone (answered, or its page went).
    fn take_focus_from_gone_prompts(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chrome.read(cx).is_focus_on_a_gone_prompt(window) {
            self.focus_active(window, cx);
        }
    }

    /// Draws a dialog over the tab; returns the answer instead if the chrome gives one at once.
    fn show_dialog(
        &self,
        tab_id: &str,
        request: DialogRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        // Focus moves to the dialog only from its own page (the chrome also keeps it when the
        // tab's previous dialog had it): a page never takes keys elsewhere.
        let page_focused = self
            .pages
            .get(tab_id)
            .is_some_and(|p| p.view.focus_handle(cx).is_focused(window));
        self.chrome.update(cx, |chrome, cx| {
            chrome.show_dialog(tab_id, request, page_focused, window, cx)
        })
    }

    /// Takes the keyboard focus from a sign-in that a page ended ([`Chrome::rest_focus`]).
    fn rest_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.chrome
            .update(cx, |chrome, cx| chrome.rest_focus(window, cx));
    }

    /// Whether the user is typing into a sign-in on screen, or comes back to it from the command
    /// bar or a tab's menu.
    fn sign_in_focused(&self, window: &Window, cx: &App) -> bool {
        let visible = visible_tabs(&self.state);
        self.dialogs.iter().any(|(id, dialog)| {
            matches!(dialog, Dialog::SignIn(_))
                && visible.contains(id)
                && self.chrome.read(cx).is_dialog_focused(id, window, cx)
        })
    }

    /// Cancels the tab's open sign-in, if any. A page can cause this while the user types: the
    /// focus goes to the chrome, so neither that page nor its next sign-in gets the rest of the
    /// password.
    fn dismiss_sign_in(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.dialogs.get(tab_id), Some(Dialog::SignIn(_))) {
            return;
        }
        let focused = self.chrome.read(cx).is_dialog_focused(tab_id, window, cx);
        self.dismiss_dialog(tab_id, cx);
        if focused {
            self.rest_focus(window, cx);
        }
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
        self.chrome.update(cx, |chrome, cx| {
            chrome.clear_find_result(tab_id, cx);
            chrome.close_page_menu(tab_id, cx);
            chrome.set_link_target(tab_id, "", cx);
        });
        // The system's dialog stays open (only the user can close it), but its answer goes nowhere.
        if let Some((_, chooser)) = self.choosing.as_mut().filter(|(tab, _)| tab == tab_id) {
            *chooser = None;
        }
        self.chrome.update(cx, |chrome, cx| {
            chrome.set_vim_label(tab_id, VimLabel::Normal, cx);
            chrome.set_hints(tab_id, Vec::new(), cx);
        });
        self.protected.forget(tab_id);
        self.reset_devices(tab_id);
        self.devices_in_use.remove(tab_id);
        self.blocked.remove(tab_id);
        self.opened_by_page.remove(tab_id);
        self.shown_urls.remove(tab_id);
        self.fullscreen.remove(tab_id);
        self.dead.remove(tab_id);
    }

    /// Gives keyboard focus to the tab's webview (after it was opened or loaded), or to its
    /// open dialog. While the command bar is open, it keeps the keys and the tab gets them when
    /// it closes ([`Chrome::give_focus`]).
    fn focus_tab(&self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A page waiting on its dialog: the dialog takes the focus (keys must reach it).
        let id = tab_id.to_owned();
        if self.dialogs.contains_key(tab_id)
            && !self.chrome.read(cx).overlay_has_keys()
            && self
                .chrome
                .update(cx, |chrome, cx| chrome.focus_dialog_of(&id, cx))
        {
            return;
        }
        if let Some(page) = self.pages.get(tab_id) {
            let page = page.view.focus_handle(cx);
            self.chrome
                .update(cx, |chrome, cx| chrome.give_focus(&page, window, cx));
        }
    }

    /// A shortcut the page of `tab_id` did not use. Late answers count for nothing: the page must
    /// still have the keyboard focus.
    fn on_shortcut(
        &mut self,
        tab_id: &str,
        shortcut: PageShortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self
            .pages
            .get(tab_id)
            .is_some_and(|p| p.view.focus_handle(cx).is_focused(window));
        if !focused {
            return;
        }
        let command = match shortcut {
            PageShortcut::Find => {
                self.chrome
                    .update(cx, |chrome, cx| chrome.open_find_in(tab_id, window, cx));
                return;
            }
            PageShortcut::Back => Command::GoBack,
            PageShortcut::Forward => Command::GoForward,
            PageShortcut::Reload => Command::Reload,
            PageShortcut::ReloadUncached => Command::ReloadUncached,
            PageShortcut::Print => Command::Print,
            PageShortcut::ZoomIn => Command::Zoom { zoom: Zoom::In },
            PageShortcut::ZoomOut => Command::Zoom { zoom: Zoom::Out },
            PageShortcut::ZoomReset => Command::Zoom { zoom: Zoom::Reset },
        };
        // The commands work on the active tab.
        if !self.state_active(tab_id) {
            let tab_id = tab_id.to_owned();
            self.on_command(Command::ActivateTab { tab_id }, window, cx);
        }
        self.on_command(command, window, cx);
    }

    /// A key of Vim mode in the page of `tab_id`. Only the page with the keyboard focus counts:
    /// the user may have gone on while it was asked whether a text field has the focus.
    fn on_vim_action(
        &mut self,
        tab_id: &str,
        action: VimAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self
            .pages
            .get(tab_id)
            .is_some_and(|p| p.view.focus_handle(cx).is_focused(window));
        if !focused {
            return;
        }
        // The commands below work on the active tab.
        if !self.state_active(tab_id) {
            let tab_id = tab_id.to_owned();
            self.on_command(Command::ActivateTab { tab_id }, window, cx);
        }
        let command = match action {
            VimAction::Back => Command::GoBack,
            VimAction::Forward => Command::GoForward,
            VimAction::Reload => Command::Reload,
            VimAction::CloseTab => Command::CloseTab {
                tab_id: tab_id.to_owned(),
            },
            VimAction::ReopenTab => Command::ReopenTab,
            VimAction::Tab(step) => {
                self.chrome
                    .update(cx, |chrome, cx| chrome.step_tab(step.into(), cx));
                return;
            }
            VimAction::CopyUrl => {
                let Some(url) = self.committed.get(tab_id) else {
                    return;
                };
                cx.write_to_clipboard(ClipboardItem::new_string(without_userinfo(url)));
                self.notify_user("Address copied.", cx);
                return;
            }
            VimAction::Find
            | VimAction::FindNext { .. }
            | VimAction::NewTab
            | VimAction::CommandBar
            | VimAction::Help => {
                self.chrome.update(cx, |chrome, cx| match action {
                    VimAction::Find => chrome.open_find_in(tab_id, window, cx),
                    VimAction::FindNext { forward } => chrome.find_step(tab_id, forward, cx),
                    VimAction::NewTab => chrome.open_command_bar(BarMode::NewTab, window, cx),
                    VimAction::Help => chrome.show_vim_help(window, cx),
                    _ => chrome.open_command_bar(BarMode::Navigate, window, cx),
                });
                return;
            }
            // The webview scrolls and clicks by itself.
            VimAction::Hints { .. }
            | VimAction::Scroll { .. }
            | VimAction::HalfPage(_)
            | VimAction::Top
            | VimAction::Bottom => return,
        };
        self.on_command(command, window, cx);
    }

    fn sync_shield(&mut self) {
        let shield = &self.state.shield;
        if shield.enabled != self.shield_enabled {
            self.shield_enabled = shield.enabled;
            suvo_webview::set_shield_enabled(self.shield_enabled);
        }
        if shield.off_sites != self.shield_off_sites {
            self.shield_off_sites = shield.off_sites.clone();
            suvo_webview::set_shield_off_sites(&self.shield_off_sites);
        }
    }

    /// After every change: webviews for the visible tabs, the shield, the chrome, focus and the
    /// session.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A dialog whose tab is gone is cancelled (dropping it answers Cancel / Stay).
        retain_open_tabs(&mut self.dialogs, &self.state);
        retain_open_tabs(&mut self.committed, &self.state);
        let state = &self.state;
        self.download_pages
            .retain(|_, p| opener_is_open(state, &p.opener));
        let visible = visible_tabs(&self.state);
        for id in tabs_to_open(&visible, |id| self.pages.contains_key(id), &self.dead) {
            if let Some(url) = reopen_url(&self.state, &self.committed, &id) {
                self.open_page(&id, &url, window, cx);
            }
        }
        // Hidden pages stop painting and see `visibilityState` "hidden".
        for (id, page) in &self.pages {
            let hidden = !visible.contains(id);
            page.view.read(cx).page().set_hidden(hidden);
            let on = self.state.vim_mode;
            page.view.update(cx, |view, cx| {
                view.set_vim(on, cx);
                if hidden {
                    view.end_file_drag();
                }
            });
        }
        // The discard clock of each hidden page starts when it is hidden.
        track_hidden(
            &mut self.hidden_since,
            self.pages.keys(),
            &visible,
            Instant::now(),
        );
        // A page that waits for a dialog's answer may not paint again when it is shown.
        let waits = |id: &str| self.dialogs.contains_key(id);
        for id in images_to_release(&self.hidden_since, waits) {
            if let Some(page) = self.pages.get(&id) {
                page.view
                    .update(cx, |view, cx| view.release_image(window, cx));
            }
        }
        // A hidden page or its dialog never keeps keyboard focus.
        let hidden_focused = self.pages.iter().any(|(id, p)| {
            let page = p.view.focus_handle(cx);
            !visible.contains(id) && self.chrome.read(cx).has_focus(&page, window)
        });
        let hidden_dialog_focused = self.dialogs.keys().any(|id| {
            !visible.contains(id) && self.chrome.read(cx).is_dialog_focused(id, window, cx)
        });
        // Nor does the find bar of a hidden tab.
        let find_focused = self.chrome.read(cx).find_focused(window, cx);
        let find_hidden = find_focused.is_some_and(|id| !visible.iter().any(|v| v == id));
        // Nor does the help of Vim mode over another tab.
        let help_closed = self.chrome.update(cx, |chrome, cx| {
            chrome.close_stale_vim_help(&self.state, cx)
        });
        if hidden_focused || hidden_dialog_focused || find_hidden || help_closed {
            match visible.iter().find(|id| self.state_active(id)) {
                Some(id) => self.focus_tab(&id.clone(), window, cx),
                None => self.focus_chrome(window, cx),
            }
        }
        // A page took the tabs away under an open menu or panel: no page gets the keys meant for it.
        let menu_closed = self.chrome.update(cx, |chrome, cx| {
            let menu = chrome.close_stale_tab_menu(&self.state, cx);
            chrome.close_stale_space_panel(&self.state, cx) || menu
        });
        let mut pages = self.pages.values();
        if menu_closed && !pages.any(|page| page.view.focus_handle(cx).is_focused(window)) {
            self.rest_focus(window, cx);
        }

        let (shown, notice) =
            fullscreen_on_screen(&visible, &self.fullscreen, &self.fullscreen_shown);
        self.fullscreen_shown = shown;
        if let Some(on) = notice {
            self.chrome
                .update(cx, |chrome, cx| chrome.set_fullscreen(on, cx));
        }

        self.sync_shield();
        let active = visible.iter().find(|id| self.state_active(id)).cloned();
        self.state.shield.blocked_on_active_tab = active
            .and_then(|id| self.blocked.get(&id).copied())
            .unwrap_or(0);

        let views: HashMap<String, AnyView> = self
            .pages
            .iter()
            .map(|(id, p)| (id.clone(), p.view.clone().into()))
            .collect();
        // Taking an opt-in back stops its requests now, not only at the next start.
        suvo_webview::set_component_opt_ins(crate::component_opt_ins(&self.state));
        self.check_new_versions(cx);
        if self.state.protected_content {
            self.protected.close_all();
        }
        let prompts = self.protected.open().clone();
        let device_prompts = self.devices.open().clone();
        let requests = self.notification_requests.iter();
        let notification_prompts = requests
            .map(|(id, request)| (id.clone(), request.origin.clone()))
            .collect();
        let devices_in_use = devices_in_use(&self.state, &self.committed, &self.devices_in_use);
        let discarded = discarded_tabs(&self.state, |id| self.pages.contains_key(id), &self.dead);
        let urls = page_urls(
            self.pages.keys(),
            &self.shown_urls,
            &self.committed,
            &self.opened_by_page,
        );
        let state = self.state.clone();
        self.chrome.update(cx, |chrome, cx| {
            chrome.set_views(views, cx);
            chrome.set_page_urls(urls, cx);
            chrome.set_discarded(discarded, cx);
            chrome.set_protected_content_prompts(prompts, cx);
            chrome.set_device_prompts(device_prompts, cx);
            chrome.set_notification_prompts(notification_prompts, cx);
            chrome.set_devices_in_use(devices_in_use, cx);
            if chrome.state() != &state {
                chrome.set_state(state, cx);
            }
        });
        self.schedule_save(cx);
        // The first-run screen would cover it.
        if !self.state.onboarding
            && let Some(notice) = self.session.take_notice()
        {
            self.notify_user(notice, cx);
        }
    }

    /// The active space's active tab.
    fn active_tab_id(&self) -> Option<String> {
        self.state
            .spaces
            .iter()
            .find(|s| s.id == self.state.active_space_id)
            .and_then(|s| s.active_tab_id.clone())
    }

    fn state_active(&self, tab_id: &str) -> bool {
        self.state
            .spaces
            .iter()
            .find(|s| s.id == self.state.active_space_id)
            .and_then(|s| s.active_tab_id.as_deref())
            == Some(tab_id)
    }

    /// Writes the session [`SAVE_DELAY`] after the first change since the last write. Not after
    /// the last one: a page that changes its title all the time would put it off for ever.
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.save_scheduled
            || !self
                .session
                .changed(&session_state(&self.state, &self.committed))
        {
            return;
        }
        self.save_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let Ok(write) = this.update(cx, |this, _| {
                this.session
                    .save_later(&session_state(&this.state, &this.committed))
            }) else {
                return;
            };
            // Not on the UI thread: it waits for the disk.
            let written = cx.background_executor().spawn(async move { write() }).await;
            this.update(cx, |this, cx| {
                this.save_scheduled = false;
                if let Some(state) = written {
                    this.session.saved(state);
                    // What changed meanwhile.
                    this.schedule_save(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Writes the session now if it changed (on quit and when the window closes).
    fn save_now(&mut self) {
        self.session
            .save(&session_state(&self.state, &self.committed));
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.save_now();
    }
}

impl Browser {
    /// `button` came up: a hidden page it went down on sees no mouse events.
    fn tell_hidden_pages(&self, button: MouseButton, cx: &mut Context<Self>) {
        let visible = visible_tabs(&self.state);
        for (_, page) in self.pages.iter().filter(|(id, _)| !visible.contains(id)) {
            page.view
                .update(cx, |view, _| view.released_while_hidden(button));
        }
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.take_focus_from_gone_prompts(window, cx);
        self.keep_keys_from_waiting_pages(window, cx);
        let browser = cx.entity();
        // Not `capture_any_mouse_up`: it misses a release after a key press or outside the window.
        let releases = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    // The end of a file drag is no release of a button.
                    if phase == DispatchPhase::Capture && !cx.has_active_drag() {
                        browser.update(cx, |this, cx| this.tell_hidden_pages(e.button, cx));
                    }
                })
            },
        );
        div()
            .size_full()
            .child(self.chrome.clone())
            .child(releases.absolute().size_0())
    }
}
