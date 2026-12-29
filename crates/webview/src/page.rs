//! One windowless CEF browser and every CEF handler it needs. Handlers run on CEF's threads;
//! they talk to GPUI only through the `Msg` channel and the latest frame behind a mutex.
//!
//! Trust (`docs/contracts/bridge.md`): every handler the contract names is set explicitly here.
//! Page data (URL, title, favicon, tooltip, status, dialogs, popups) only leaves through
//! [`Event`]s, cleaned by [`crate::policy`].

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use cef::*;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::CursorStyle;

use crate::ask::{Answer, Asking};
use crate::download::PageDownloads;
use crate::eme;
use crate::find::{PageFindHandler, PageKeyboardHandler};
use crate::hints::Hint;
use crate::keys::{self, PageShortcut};
use crate::local_server::{self, LocalServer};
use crate::log::address;
use crate::menu::{ContextMenu, MenuGate, PageContextMenu};
use crate::notification_click;
use crate::permission::{DeviceRequest, NotificationRequest, PagePermissions};
use crate::policy::{
    self, AcceptedTypes, DropRefused, FAVICON_MAX_BYTES, FAVICON_MAX_EDGE, TEXT_MAX_CHARS,
    TITLE_MAX_CHARS, ReaderStep,
};
use crate::reader::Article;
use crate::print::{PagePrintHandler, PrintRequest};
use crate::runtime::{OPEN_BROWSERS, SHUTTING_DOWN};
use crate::shield::{self, COLLAPSE_LISTENS};
use crate::vim::{VimAction, VimMode};
use suvo_model::Devices;
use suvo_model::downloads::GestureGate;
use suvo_shield::Decision;

/// What a webview reports to its owner. Everything here is untrusted page data, already
/// cleaned: text is plain and capped, URLs passed the page-URL rule.
#[derive(Clone, Debug)]
pub enum Event {
    /// The main frame committed a new URL.
    AddressChanged(String),
    /// A load ended: the URL of what is on screen now. For an error or warning page, which reports
    /// no `AddressChanged`, that is the URL that failed; after a download or a 204 the old page's.
    Shown(String),
    TitleChanged(String),
    /// The page's favicon as PNG bytes (at most [`policy::FAVICON_MAX_BYTES`]) and the main
    /// frame URL when its download started: drop it if the tab is on another site by now.
    FaviconChanged {
        png: Vec<u8>,
        page_url: String,
    },
    LoadingChanged {
        loading: bool,
        can_go_back: bool,
        can_go_forward: bool,
    },
    /// The page opened a window after a user gesture. `popup` holds the popup's own CEF browser
    /// (so `window.opener` keeps working): adopt it and show it as a tab, never in a native
    /// window, or close it. Unadopted, it is closed when the last clone is dropped.
    Popup {
        popup: Popup,
        url: String,
        /// The URL CEF reports for the frame that opened it: an `about:blank` popup shows that
        /// page's origin, since the opener can write its content (Trust: Spoofing).
        opener_url: String,
    },
    /// A link the user asked to open elsewhere (middle click, Ctrl+click); no opener.
    OpenInNewTab(String),
    /// Tooltip text; empty hides it.
    Tooltip(String),
    /// Status text (link target on hover); empty hides it.
    StatusMessage(String),
    /// The page entered or left fullscreen; the chrome shows a notice while it is on.
    FullscreenChanged(bool),
    /// `alert`, `confirm`, `prompt` or `beforeunload`: draw it tab-modal with the origin.
    /// Dropping every clone without answering cancels it.
    Dialog(JsDialog),
    /// CEF dropped the page's pending dialog (navigation, reload): hide it unanswered.
    DialogReset,
    /// The server of the page, or a proxy, asks for a user name and password (HTTP
    /// authentication): draw it tab-modal with the origin. Dropping every clone without
    /// answering cancels it.
    SignIn(SignIn),
    /// The page's sign-ins are void, because its main frame loads something: hide them.
    SignInReset,
    /// The user clicked a file field: open the system's file dialog.
    FileChooser(FileChooser),
    /// The user clicked a field for a whole folder, which it does not get
    /// ([`policy::file_dialog_allowed`]).
    FolderRefused,
    /// The answer to [`Page::find`]: how many matches, and which one is current (from 1).
    FindResult {
        count: u32,
        active: u32,
    },
    /// A new document replaced the one that was searched: its matches are gone. If Chromium finds
    /// the text there too, a new [`Event::FindResult`] follows.
    FindReset,
    /// The user right-clicked, or pressed the menu key, and the page has no menu of its own: draw
    /// one, if the page still has the keyboard focus.
    ContextMenu(ContextMenu),
    /// What an open context menu was opened on is gone: close it.
    ContextMenuReset,
    /// The user pressed a shortcut and the page did not use it.
    Shortcut(PageShortcut),
    /// Something to print: after [`Page::print`], or the page called `window.print()` after the
    /// user did something in it.
    PrintRequested(Arc<PrintRequest>),
    /// The user pressed a key of Vim mode that the browser has to carry out.
    Vim(VimAction),
    /// The link hints to show over the page; empty hides them.
    Hints(Vec<Hint>),
    /// Whether the page looks like an article, for reader mode. A new document starts without one.
    Readable(bool),
    /// The answer to [`crate::WebView::read_article`]; `None`: the page has no article, or gave no
    /// answer.
    Article(Option<Arc<Article>>),
    /// The user clicked a link in a reader ([`crate::WebView::reader`]), which itself goes nowhere.
    Followed(String),
    /// The page's Vim mode changed; it starts as [`VimMode::Normal`].
    VimMode(VimMode),
    /// Distinct requests the shield blocked on the current page so far; sent again when a new
    /// page commits (what was blocked since its navigation started, often 0).
    BlockedCount(u32),
    /// The page asked for the Widevine key system (EME), at most once per page load: the
    /// chrome may offer protected content (#89). `page_url` is the main frame URL CEF reports;
    /// `load` identifies the page load (unique across webviews).
    ProtectedContentRequested {
        page_url: String,
        load: u64,
    },
    /// The page asks for the camera or the microphone: ask the user, with the origin.
    DeviceRequest(DeviceRequest),
    /// The user dropped files on the page that it does not get.
    DropRefused(DropRefused),
    /// The page asks to show notifications.
    NotificationRequest(NotificationRequest),
    /// The user clicked a notification of the page at this URL (from CEF): show its tab.
    NotificationClicked(String),
    /// The page uses the camera or the microphone, or stopped.
    DevicesInUse(Devices),
    /// A new document: what the last one asked for, and what it was allowed, is void.
    DevicesReset,
    /// The page's renderer process crashed or was killed: the last frame stays until a reload,
    /// unless the image was freed ([`Page::release_frame`]).
    Crashed,
    /// CEF destroyed the browser (after [`Page::close`], or the page closed itself).
    Closed,
}

/// Internal messages from CEF threads to the GPUI side.
pub(crate) enum Msg {
    Frame,
    Cursor(CursorStyle),
    Event(Event),
    /// The main frame has a new document.
    NewDocument,
    /// A question ended without an answer; its time limit runs on.
    NoAnswer,
    /// The page's answer to [`Page::ask`].
    Answer {
        id: u64,
        answer: Answer,
    },
}

/// An image CEF painted, in BGRA, device pixels.
pub(crate) struct PaintedFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// What CEF painted since the view last took it: the newest of each. Never merged here, because that
/// would take a copy of the page for every frame.
#[derive(Default)]
pub(crate) struct Painted {
    pub page: Option<PaintedFrame>,
    /// A `<select>` or another widget that CEF draws outside the page.
    pub popup: Option<PaintedFrame>,
    /// Where that widget is now, in logical pixels of the view; `None` if none is open.
    pub popup_origin: Option<(i32, i32)>,
}

#[derive(Default)]
struct Layers {
    painted: Painted,
    /// [`Page::release_frame`] freed the image: what CEF still paints is dropped until the page
    /// is shown.
    released: bool,
}

/// Most distinct blocked URLs counted per page; a page cannot grow the set without bound.
const BLOCKED_MAX: usize = 10_000;

/// Counts a blocked URL once per page, up to [`BLOCKED_MAX`]: the new count, or `None` if it
/// did not change.
fn note_blocked(blocked: &mut HashSet<String>, url: String) -> Option<u32> {
    if blocked.len() < BLOCKED_MAX && blocked.insert(url) {
        Some(blocked.len() as u32)
    } else {
        None
    }
}

/// The URLs the shield blocked for the page on screen. The count starts over when a main-frame
/// navigation commits, not when its request starts: a navigation that never commits (download,
/// 204, blocked) keeps the old page and its count.
#[derive(Default)]
struct Blocked {
    /// Blocked on the page on screen.
    current: HashSet<String>,
    /// Blocked since the last main-frame request started: the new page's count once it commits.
    /// Requests the old page makes meanwhile land here too (they cannot be told apart).
    next: Option<HashSet<String>>,
    /// URLs whose elements are being collapsed, by frame id, for the frames' current documents,
    /// and since when (at most [`BLOCKED_MAX`]).
    collapsed: HashMap<(String, String), Instant>,
    /// The URL first asked for, which is the one the element has, of requests being redirected
    /// right now, by frame and request id (at most [`BLOCKED_MAX`]).
    redirected: HashMap<(String, u64), String>,
}

impl Blocked {
    fn navigation_started(&mut self) {
        self.next = Some(HashSet::new());
        // The new document's blocked elements may arrive before its commit: collapse them
        // again. The old page's only get a second, harmless script.
        self.collapsed.clear();
    }

    /// Counts a blocked URL: the new count for the page on screen, or `None` if it did not change.
    fn block(&mut self, url: String) -> Option<u32> {
        if let Some(next) = &mut self.next {
            note_blocked(next, url.clone());
        }
        note_blocked(&mut self.current, url)
    }

    /// Loading stopped: a navigation that has not committed by now never will (download, 204,
    /// blocked), so a later commit without a request of its own does not take its set.
    fn load_ended(&mut self) {
        self.next = None;
    }

    /// The main frame committed a new document: its count.
    fn committed(&mut self) -> u32 {
        self.current = self.next.take().unwrap_or_default();
        self.collapsed.clear();
        self.count()
    }

    /// Whether the elements loading `url` in `frame` need a (new) collapse script. The last one
    /// for the same frame document still listens for a while, and Chromium asks again for a
    /// blocked image: so only once in half of that time, and up to [`BLOCKED_MAX`] at a time.
    fn collapse(&mut self, frame: &str, url: &str, now: Instant) -> bool {
        let listens = |since: &Instant| now.duration_since(*since) < COLLAPSE_LISTENS / 2;
        let key = (frame.to_owned(), url.to_owned());
        if self.collapsed.get(&key).is_some_and(listens) {
            return false;
        }
        if self.collapsed.len() >= BLOCKED_MAX {
            self.collapsed.retain(|_, since| listens(since));
        }
        let room = self.collapsed.len() < BLOCKED_MAX;
        if room {
            self.collapsed.insert(key, now);
        }
        room
    }

    /// A request goes on to another URL: CEF asks about that one with a new handler.
    fn redirect(&mut self, frame: &str, request: u64, first_url: String) {
        if self.redirected.len() >= BLOCKED_MAX {
            self.redirected.clear();
        }
        self.redirected
            .insert((frame.to_owned(), request), first_url);
    }

    /// The URL first asked for by a request that a redirect led here.
    fn first_url(&mut self, frame: &str, request: u64) -> Option<String> {
        self.redirected.remove(&(frame.to_owned(), request))
    }

    /// A subframe committed a new document: its elements need collapsing again.
    fn frame_committed(&mut self, frame: &str) {
        self.collapsed.retain(|(f, _), _| f != frame);
    }

    fn count(&self) -> u32 {
        self.current.len() as u32
    }
}

pub(crate) struct Shared {
    browser: Mutex<Option<Browser>>,
    /// View size in logical pixels and the device scale factor.
    size: Mutex<(i32, i32, f32)>,
    layers: Mutex<Layers>,
    frame_pending: AtomicBool,
    tx: UnboundedSender<Msg>,
    rx: Mutex<Option<UnboundedReceiver<Msg>>>,
    focused: AtomicBool,
    fullscreen: AtomicBool,
    /// URLs the shield blocked on the current page.
    blocked: Mutex<Blocked>,
    /// [`Page::close`] was called; a browser CEF creates afterwards is closed right away.
    close_requested: AtomicBool,
    /// A page opened this one (popup or link opened in a new tab): its `window.close()` works.
    opened_by_page: AtomicBool,
    /// Not on screen: CEF stops painting and the page sees `visibilityState` "hidden".
    hidden: AtomicBool,
    download_ids: crate::download::DownloadIds,
    /// A certificate was refused since the last load ended.
    certificate_error: AtomicBool,
    /// The server on this computer that refused the page that was loading, until its error page is
    /// there, and the number of that error page in `documents`.
    refused: Mutex<Option<(u64, LocalServer)>>,
    /// Counts the documents and error pages of the main frame: the next one ends the waiting for
    /// that server. A load that leaves the page as it is (Chromium trying again) does not.
    documents: AtomicU64,
    /// The user sent keys or IME text to the current document (it may hold unsubmitted input).
    pub(crate) typed: AtomicBool,
    /// A search is active in the current document.
    pub(crate) finding: AtomicBool,
    /// The user asked for a match that has not been scrolled to yet.
    pub(crate) scroll_to_match: AtomicBool,
    /// The current match of the last search is selected, as far as we know.
    pub(crate) on_match: AtomicBool,
    /// Text and direction of a step that waits until the ended search is back on that match.
    pub(crate) step_after: Mutex<Option<(String, bool)>>,
    /// What Vim mode asked the page.
    pub(crate) asking: Mutex<Asking>,
    pub(crate) menu: Mutex<MenuGate>,
    /// The current document played sound.
    played_audio: AtomicBool,
    /// For a popup until CEF created it: the opener's channel, the popup URL and the URL of
    /// the opener's frame.
    opener: Mutex<Option<(UnboundedSender<Msg>, String, String)>>,
    /// The id of the main frame's current page load ([`eme::next_load_id`]).
    pub(crate) load: AtomicU64,
    /// The page load that last reported a Widevine request: one report per load.
    eme_reported: AtomicU64,
    /// The URL the main frame is loading, empty once loading ended ([`policy::sign_in_allowed`]).
    navigating_to: Mutex<String>,
    /// A sign-in was reported since the main frame last started to load.
    sign_in_asked: AtomicBool,
    /// The last user gesture (click, key press, typed navigation, sign-in): allows one download
    /// or file chooser.
    pub(crate) gesture: Arc<Mutex<GestureGate>>,
    /// The user asked the browser to print the page, and Chromium has not begun yet.
    pub(crate) print_asked: AtomicBool,
    /// The one URL a reader loads ([`Page::create_reader`]); no other page has one.
    reader: OnceLock<String>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn text(s: Option<&CefString>) -> String {
    s.map(|s| s.to_string()).unwrap_or_default()
}

/// Handle to one CEF browser. Cheap to clone; every method may be called from any thread.
#[derive(Clone)]
pub struct Page(pub(crate) Arc<Shared>);

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Page({:?})", self.id())
    }
}

impl Page {
    pub(crate) fn new_shared(width: i32, height: i32, scale: f32) -> Arc<Shared> {
        let (tx, rx) = unbounded();
        Arc::new(Shared {
            browser: Mutex::new(None),
            size: Mutex::new((width.max(1), height.max(1), scale)),
            layers: Mutex::new(Layers::default()),
            frame_pending: AtomicBool::new(false),
            tx,
            rx: Mutex::new(Some(rx)),
            focused: AtomicBool::new(false),
            fullscreen: AtomicBool::new(false),
            blocked: Mutex::new(Blocked::default()),
            close_requested: AtomicBool::new(false),
            opened_by_page: AtomicBool::new(false),
            hidden: AtomicBool::new(false),
            typed: AtomicBool::new(false),
            finding: AtomicBool::new(false),
            scroll_to_match: AtomicBool::new(false),
            on_match: AtomicBool::new(false),
            step_after: Mutex::default(),
            asking: Mutex::default(),
            menu: Mutex::default(),
            played_audio: AtomicBool::new(false),
            download_ids: Default::default(),
            certificate_error: AtomicBool::new(false),
            refused: Mutex::default(),
            documents: AtomicU64::new(0),
            opener: Mutex::new(None),
            load: AtomicU64::new(eme::next_load_id()),
            eme_reported: AtomicU64::new(0),
            navigating_to: Mutex::default(),
            sign_in_asked: AtomicBool::new(false),
            gesture: Arc::default(),
            print_asked: AtomicBool::new(false),
            reader: OnceLock::new(),
        })
    }

    /// Creates a windowless browser of `width`x`height` logical pixels loading `url`. A URL
    /// that is not `http:`, `https:` or `about:blank` loads `about:blank` instead. `storage` is
    /// where it keeps cookies and site data (`crate::storage`); if that cannot be opened there
    /// is no browser and [`Event::Closed`] follows.
    pub fn create(url: &str, storage: Option<&str>, width: i32, height: i32, scale: f32) -> Page {
        let url = if policy::top_level_allowed(url) {
            url
        } else {
            "about:blank"
        };
        Self::open(Self::new_shared(width, height, scale), url, storage)
    }

    /// Like [`Page::create`], for a page of our own: the `data:` URL of an article
    /// (`crate::reader`). No script runs in it, and it stays there: a link the user clicks is
    /// [`Event::Followed`].
    pub(crate) fn create_reader(
        url: String,
        storage: Option<&str>,
        width: i32,
        height: i32,
        scale: f32,
    ) -> Page {
        let shared = Self::new_shared(width, height, scale);
        let url = shared.reader.get_or_init(|| url).clone();
        Self::open(shared, &url, storage)
    }

    pub(crate) fn is_reader(&self) -> bool {
        self.0.reader.get().is_some()
    }

    fn open(shared: Arc<Shared>, url: &str, storage: Option<&str>) -> Page {
        let (page, url) = (Page(shared.clone()), url.to_owned());
        crate::storage::with_context(
            storage,
            Box::new(move |context| Self::create_browser(shared, &url, context)),
        );
        page
    }

    fn create_browser(shared: Arc<Shared>, url: &str, context: Result<Option<RequestContext>, ()>) {
        // Its tab may have gone while the storage was opening.
        if shared.close_requested.load(Ordering::SeqCst) {
            return;
        }
        let Ok(mut context) = context else {
            shared.send(Event::Closed);
            return;
        };
        let window_info = WindowInfo {
            windowless_rendering_enabled: 1,
            runtime_style: RuntimeStyle::ALLOY,
            ..Default::default()
        };
        let mut settings = browser_settings();
        if shared.reader.get().is_some() {
            settings.javascript = State::DISABLED;
        }
        let mut client = PageClient::new(shared.clone());
        let ok = browser_host_create_browser(
            Some(&window_info),
            Some(&mut client),
            Some(&CefString::from(url)),
            Some(&settings),
            None,
            context.as_mut(),
        );
        if ok != 1 {
            eprintln!("webview: CEF refused to create a browser");
        }
    }

    /// CEF's browser id, once the browser exists.
    pub fn id(&self) -> Option<i32> {
        self.browser().map(|b| b.identifier())
    }

    fn browser(&self) -> Option<Browser> {
        lock(&self.0.browser).clone()
    }

    pub(crate) fn host(&self) -> Option<BrowserHost> {
        self.browser().and_then(|b| b.host())
    }

    /// Loads `url` in the main frame if it is `http:`, `https:` or `about:blank`; returns
    /// whether it was accepted. Before CEF created the browser nothing is loaded.
    pub fn load(&self, url: &str) -> bool {
        if !policy::top_level_allowed(url) {
            return false;
        }
        self.note_gesture();
        match self.browser().and_then(|b| b.main_frame()) {
            Some(frame) => {
                frame.load_url(Some(&CefString::from(url)));
                true
            }
            None => false,
        }
    }

    pub fn go_back(&self) {
        if let Some(b) = self.browser() {
            b.go_back();
        }
    }

    pub fn go_forward(&self) {
        if let Some(b) = self.browser() {
            b.go_forward();
        }
    }

    pub fn reload(&self) {
        if let Some(b) = self.browser() {
            b.reload();
        }
    }

    pub fn reload_uncached(&self) {
        if let Some(b) = self.browser() {
            b.reload_ignore_cache();
        }
    }

    /// Zooms by one of Chromium's steps; it keeps the zoom per site.
    pub fn zoom_in(&self) {
        self.zoom(ZoomCommand::IN);
    }

    pub fn zoom_out(&self) {
        self.zoom(ZoomCommand::OUT);
    }

    pub fn zoom_reset(&self) {
        self.zoom(ZoomCommand::RESET);
    }

    fn zoom(&self, command: ZoomCommand) {
        if let Some(host) = self.host() {
            host.zoom(command);
        }
    }

    /// Opens the full Chromium DevTools for this page in their own top-level window. CEF 158
    /// always builds DevTools as a Chrome-style browser, so the window is Chrome-style; every
    /// other browser of ours is Alloy (decision 0001). The DevTools client opens nothing itself:
    /// popups and links opened from the DevTools UI are refused (Trust: pages and tools never
    /// open windows without the chrome).
    pub fn open_dev_tools(&self) {
        self.show_dev_tools(None);
    }

    /// DevTools, with the element at `inspect` (in view pixels) selected.
    pub(crate) fn show_dev_tools(&self, inspect: Option<&Point>) {
        if let Some(host) = self.host() {
            let window_info = WindowInfo {
                runtime_style: RuntimeStyle::CHROME,
                ..Default::default()
            };
            let mut client = DevToolsClient::new();
            host.show_dev_tools(Some(&window_info), Some(&mut client), None, inspect);
        }
    }

    /// Destroys the browser without running `beforeunload` (a page cannot keep its tab open).
    /// [`Event::Closed`] follows.
    pub fn close(&self) {
        self.0.close_requested.store(true, Ordering::SeqCst);
        if let Some(host) = self.host() {
            host.close_browser(1);
        }
    }

    /// Marks a page that a page opened (a link opened in a new tab), so its `window.close()`
    /// closes it. Popups are marked already.
    pub fn set_opened_by_page(&self) {
        self.0.opened_by_page.store(true, Ordering::SeqCst);
    }

    /// Tells CEF whether the page is off screen (a hidden tab): it stops painting and the page
    /// sees `document.visibilityState` "hidden".
    pub fn set_hidden(&self, hidden: bool) {
        if !hidden {
            // Before CEF paints again.
            lock(&self.0.layers).released = false;
        }
        if self.0.hidden.swap(hidden, Ordering::SeqCst) != hidden
            && let Some(host) = self.host()
        {
            host.was_hidden(hidden.into());
        }
    }

    /// Whether the user edited text in the current document since it committed (printable
    /// characters, IME text, Backspace, Delete, cut or paste; see [`keys::char_edits_text`]): it
    /// may hold input a discard would lose. CEF cannot tell whether a form is dirty or whether a
    /// `beforeunload` handler would ask. Keys that only move or scroll do not count.
    pub fn typed(&self) -> bool {
        self.0.typed.load(Ordering::SeqCst)
    }

    /// Whether the current document became audible since it committed. CEF reports only the
    /// start of sound (`AudioHandler::get_audio_parameters`), never its end, so this stays set
    /// until the next document.
    pub fn played_audio(&self) -> bool {
        self.0.played_audio.load(Ordering::SeqCst)
    }

    /// Whether a download that this page started is running.
    pub fn downloading(&self) -> bool {
        self.browser()
            .is_some_and(|b| crate::download::is_downloading(b.identifier()))
    }

    /// Frees the image of a hidden page (several MB); CEF paints a new one when the page is
    /// shown. A visible page keeps its image.
    pub(crate) fn release_frame(&self) {
        if self.0.hidden.load(Ordering::SeqCst) {
            *lock(&self.0.layers) = Layers {
                released: true,
                ..Layers::default()
            };
        }
    }

    pub(crate) fn take_receiver(&self) -> Option<UnboundedReceiver<Msg>> {
        lock(&self.0.rx).take()
    }

    pub(crate) fn take_painted(&self) -> Painted {
        self.0.frame_pending.store(false, Ordering::SeqCst);
        let painted = &mut lock(&self.0.layers).painted;
        Painted {
            page: painted.page.take(),
            popup: painted.popup.take(),
            popup_origin: painted.popup_origin,
        }
    }

    /// Tells CEF the view's size in logical pixels and the device scale factor.
    pub(crate) fn resize(&self, width: i32, height: i32, scale: f32) {
        let new = (width.max(1), height.max(1), scale);
        let old = std::mem::replace(&mut *lock(&self.0.size), new);
        if old != new
            && let Some(host) = self.host()
        {
            if old.2 != new.2 {
                host.notify_screen_info_changed();
            }
            host.was_resized();
        }
    }

    pub(crate) fn set_focus(&self, focused: bool) {
        self.0.focused.store(focused, Ordering::SeqCst);
        if !focused {
            self.note_input(false);
        }
        if let Some(host) = self.host() {
            host.set_focus(focused.into());
        }
    }

    pub(crate) fn is_fullscreen(&self) -> bool {
        self.0.fullscreen.load(Ordering::SeqCst)
    }

    /// Leaves browser fullscreen. CEF takes this only on its UI thread (GPUI runs on another one).
    pub fn exit_fullscreen(&self) {
        // The user pressed Escape: no context menu the page still holds back.
        self.note_input(false);
        let mut task = ExitFullscreen::new(self.0.clone());
        post_task(ThreadId::UI, Some(&mut task));
    }

    pub(crate) fn mouse_move(&self, x: i32, y: i32, modifiers: u32, leave: bool) {
        if let Some(host) = self.host() {
            host.send_mouse_move_event(Some(&MouseEvent { x, y, modifiers }), leave.into());
        }
    }

    /// Files from another program are dragged onto the page: it learns their number and types, not
    /// their names or contents.
    pub(crate) fn files_enter(&self, files: &[String], x: i32, y: i32) {
        let (Some(host), Some(mut data)) = (self.host(), drag_data_create()) else {
            return;
        };
        for file in files {
            data.add_file(Some(&CefString::from(file.as_str())), None);
        }
        let event = file_drag_event(x, y);
        host.drag_target_drag_enter(Some(&mut data), Some(&event), file_drag_operations());
        // A page accepts files only by its answer to this.
        host.drag_target_drag_over(Some(&event), file_drag_operations());
    }

    pub(crate) fn files_over(&self, x: i32, y: i32) {
        if let Some(host) = self.host() {
            host.drag_target_drag_over(Some(&file_drag_event(x, y)), file_drag_operations());
        }
    }

    pub(crate) fn files_leave(&self) {
        if let Some(host) = self.host() {
            host.drag_target_drag_leave();
        }
    }

    /// The page gets the files of the last [`Page::files_enter`].
    pub(crate) fn files_drop(&self, x: i32, y: i32) {
        // Like typed text: a discard would lose the choice.
        self.0.typed.store(true, Ordering::SeqCst);
        if let Some(host) = self.host() {
            host.drag_target_drop(Some(&file_drag_event(x, y)));
        }
    }

    /// The user acted on this page (click, key press, typed navigation): one download or file
    /// chooser may follow.
    fn note_gesture(&self) {
        lock(&self.0.gesture).note_gesture(std::time::Instant::now());
    }

    pub(crate) fn mouse_click(
        &self,
        x: i32,
        y: i32,
        button: MouseButtonType,
        up: bool,
        clicks: i32,
        modifiers: u32,
    ) {
        if !up {
            self.note_gesture();
            // The click moves the selection.
            self.0.on_match.store(false, Ordering::SeqCst);
            self.note_input(button == MouseButtonType::RIGHT);
        }
        if let Some(host) = self.host() {
            host.send_mouse_click_event(
                Some(&MouseEvent { x, y, modifiers }),
                button,
                up.into(),
                clicks,
            );
        }
    }

    /// The user did something with this page, or left it; `asks`: it asks for a context menu.
    pub(crate) fn note_input(&self, asks: bool) {
        lock(&self.0.menu).input(asks);
    }

    /// The view's size in logical pixels.
    pub(crate) fn view_size(&self) -> (i32, i32) {
        self.0.view_size()
    }

    pub(crate) fn wheel(&self, x: i32, y: i32, dx: i32, dy: i32, modifiers: u32) {
        self.note_input(false);
        if let Some(host) = self.host() {
            host.send_mouse_wheel_event(Some(&MouseEvent { x, y, modifiers }), dx, dy);
        }
    }

    /// A key down or up with a Windows virtual-key code.
    pub(crate) fn key(&self, windows_key_code: i32, down: bool, modifiers: u32) {
        if down {
            self.note_gesture();
            self.note_input(keys::is_context_menu(windows_key_code, modifiers));
        }
        if down && keys::key_edits_text(windows_key_code, modifiers) {
            self.0.typed.store(true, Ordering::SeqCst);
        }
        self.send_key(KeyEvent {
            type_: if down {
                KeyEventType::RAWKEYDOWN
            } else {
                KeyEventType::KEYUP
            },
            modifiers,
            windows_key_code,
            ..Default::default()
        });
    }

    /// Typed text: one `CHAR` event per UTF-16 unit.
    pub(crate) fn chars(&self, text: &str, modifiers: u32) {
        for unit in text.encode_utf16() {
            if keys::char_edits_text(unit) {
                self.0.typed.store(true, Ordering::SeqCst);
            }
            self.send_key(KeyEvent {
                type_: KeyEventType::CHAR,
                modifiers,
                windows_key_code: i32::from(unit),
                character: unit,
                unmodified_character: unit,
                ..Default::default()
            });
        }
    }

    fn send_key(&self, event: KeyEvent) {
        if let Some(host) = self.host() {
            let event = KeyEvent {
                size: std::mem::size_of::<sys::cef_key_event_t>(),
                ..event
            };
            host.send_key_event(Some(&event));
        }
    }

    pub(crate) fn ime_set_composition(&self, text: &str, selection: std::ops::Range<usize>) {
        if let Some(host) = self.host() {
            let selection = Range {
                from: selection.start as u32,
                to: selection.end as u32,
            };
            host.ime_set_composition(Some(&CefString::from(text)), None, None, Some(&selection));
        }
    }

    pub(crate) fn ime_commit(&self, text: &str) {
        if !text.is_empty() {
            self.0.typed.store(true, Ordering::SeqCst);
        }
        if let Some(host) = self.host() {
            host.ime_commit_text(Some(&CefString::from(text)), None, 0);
        }
    }

    pub(crate) fn ime_finish(&self) {
        if let Some(host) = self.host() {
            host.ime_finish_composing_text(0);
        }
    }

    pub(crate) fn ime_cancel(&self) {
        if let Some(host) = self.host() {
            host.ime_cancel_composition();
        }
    }
}

/// A popup page until its owner adopts it. Cheap to clone; when the last clone is dropped and
/// nobody adopted the page, its browser is closed (fail closed: no invisible popups).
#[derive(Clone)]
pub struct Popup(Arc<PopupGuard>);

struct PopupGuard(Mutex<Option<Page>>);

impl Drop for PopupGuard {
    fn drop(&mut self) {
        if let Some(page) = lock(&self.0).take() {
            page.close();
        }
    }
}

impl std::fmt::Debug for Popup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Popup({:?})", lock(&self.0.0).as_ref())
    }
}

impl Popup {
    pub(crate) fn new(page: Page) -> Self {
        Self(Arc::new(PopupGuard(Mutex::new(Some(page)))))
    }

    /// Takes the page to show it (e.g. `WebView::from_page`); `None` if already adopted or
    /// closed.
    pub fn adopt(&self) -> Option<Page> {
        lock(&self.0.0).take()
    }

    /// Closes the popup without showing it.
    pub fn close(&self) {
        if let Some(page) = self.adopt() {
            page.close();
        }
    }
}

fn browser_settings() -> BrowserSettings {
    BrowserSettings {
        windowless_frame_rate: 60,
        // Opaque white, as in Chrome. The default 0 means a transparent page off-screen: black
        // text of a page without a background would sit on the colour of our card.
        background_color: 0xffff_ffff,
        ..Default::default()
    }
}

impl Shared {
    pub(crate) fn send(&self, event: Event) {
        self.send_msg(Msg::Event(event));
    }

    pub(crate) fn send_msg(&self, msg: Msg) {
        let _ = self.tx.unbounded_send(msg);
    }

    /// The view's size in logical pixels.
    pub(crate) fn view_size(&self) -> (i32, i32) {
        let (width, height, _) = *lock(&self.size);
        (width, height)
    }

    /// Hands what CEF painted to the view.
    fn paint(&self, type_: PaintElementType, frame: PaintedFrame) {
        let mut layers = lock(&self.layers);
        if layers.released {
            return;
        }
        if type_ == PaintElementType::VIEW {
            layers.painted.page = Some(frame);
        } else if layers.painted.popup_origin.is_some() {
            layers.painted.popup = Some(frame);
        }
        drop(layers);
        self.announce();
    }

    /// The popup widget is at `origin` from now on; `None` closes it.
    fn place_popup(&self, origin: Option<(i32, i32)>) {
        let mut layers = lock(&self.layers);
        layers.painted.popup_origin = origin;
        if origin.is_none() {
            layers.painted.popup = None;
        }
        drop(layers);
        self.announce();
    }

    /// Tells the view that there is something to take.
    fn announce(&self) {
        if !self.frame_pending.swap(true, Ordering::SeqCst) {
            let _ = self.tx.unbounded_send(Msg::Frame);
        }
    }
}

fn cursor_style(kind: CursorType) -> CursorStyle {
    match kind {
        CursorType::HAND => CursorStyle::PointingHand,
        CursorType::IBEAM => CursorStyle::IBeam,
        CursorType::VERTICALTEXT => CursorStyle::IBeamCursorForVerticalLayout,
        CursorType::CROSS | CursorType::CELL => CursorStyle::Crosshair,
        CursorType::EASTRESIZE => CursorStyle::ResizeRight,
        CursorType::WESTRESIZE => CursorStyle::ResizeLeft,
        CursorType::EASTWESTRESIZE => CursorStyle::ResizeLeftRight,
        CursorType::NORTHRESIZE => CursorStyle::ResizeUp,
        CursorType::SOUTHRESIZE => CursorStyle::ResizeDown,
        CursorType::NORTHSOUTHRESIZE => CursorStyle::ResizeUpDown,
        CursorType::NORTHWESTRESIZE
        | CursorType::SOUTHEASTRESIZE
        | CursorType::NORTHWESTSOUTHEASTRESIZE => CursorStyle::ResizeUpLeftDownRight,
        CursorType::NORTHEASTRESIZE
        | CursorType::SOUTHWESTRESIZE
        | CursorType::NORTHEASTSOUTHWESTRESIZE => CursorStyle::ResizeUpRightDownLeft,
        CursorType::COLUMNRESIZE => CursorStyle::ResizeColumn,
        CursorType::ROWRESIZE => CursorStyle::ResizeRow,
        CursorType::NOTALLOWED | CursorType::NODROP => CursorStyle::OperationNotAllowed,
        CursorType::GRAB => CursorStyle::OpenHand,
        CursorType::GRABBING | CursorType::MOVE => CursorStyle::ClosedHand,
        CursorType::ALIAS => CursorStyle::DragLink,
        CursorType::COPY => CursorStyle::DragCopy,
        // Custom (page-supplied) cursors are never shown: they could fake chrome UI.
        _ => CursorStyle::Arrow,
    }
}

// ---------------------------------------------------------------- client

wrap_client! {
    pub(crate) struct PageClient {
        shared: Arc<Shared>,
    }

    impl Client {
        fn render_handler(&self) -> Option<RenderHandler> {
            Some(PageRenderHandler::new(self.shared.clone()))
        }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(PageLifeSpanHandler::new(self.shared.clone()))
        }
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(PageDisplayHandler::new(self.shared.clone()))
        }
        fn load_handler(&self) -> Option<LoadHandler> {
            Some(PageLoadHandler::new(self.shared.clone()))
        }
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(PageRequestHandler::new(self.shared.clone()))
        }
        fn jsdialog_handler(&self) -> Option<JsdialogHandler> {
            Some(PageJsDialogHandler::new(self.shared.clone()))
        }
        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(PagePermissions::new(self.shared.clone()))
        }
        fn dialog_handler(&self) -> Option<DialogHandler> {
            Some(PageFileChooser::new(self.shared.clone()))
        }
        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(PageDownloads::new(
                self.shared.gesture.clone(),
                self.shared.download_ids.clone(),
            ))
        }
        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            Some(PageContextMenu::new(self.shared.clone()))
        }
        fn drag_handler(&self) -> Option<DragHandler> {
            Some(FilesOnly::new())
        }
        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(PageFocusHandler::new(self.shared.clone()))
        }
        fn find_handler(&self) -> Option<FindHandler> {
            Some(PageFindHandler::new(self.shared.clone()))
        }
        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(PageKeyboardHandler::new(self.shared.clone()))
        }
        fn print_handler(&self) -> Option<PrintHandler> {
            Some(PagePrintHandler::new(self.shared.clone(), Arc::default()))
        }
        fn audio_handler(&self) -> Option<AudioHandler> {
            Some(AudibleWatcher::new(self.shared.clone()))
        }

        fn on_process_message_received(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> i32 {
            // Trust: no JavaScript-to-native bridge. Every renderer message is dropped unread,
            // except two without arguments: the Widevine request (`eme.rs`), once per page load, and
            // the click on a notification (`notification_click.rs`). Only the name is read, only from
            // the current main frame; the URL comes from CEF's frame.
            let (Some(message), Some(frame)) = (message, frame) else {
                return 1;
            };
            let name = CefString::from(&message.name()).to_string();
            let frame_id = CefString::from(&frame.identifier()).to_string();
            let current = browser
                .and_then(|b| b.main_frame())
                .map(|f| CefString::from(&f.identifier()).to_string())
                .unwrap_or_default();
            if notification_click::accept(&name, frame.is_main() == 1, &frame_id, &current) {
                let page_url = CefString::from(&frame.url()).to_string();
                self.shared.send(Event::NotificationClicked(page_url));
                return 1;
            }
            let load = self.shared.load.load(Ordering::SeqCst);
            let reported = self.shared.eme_reported.load(Ordering::SeqCst);
            if eme::accept(&name, frame.is_main() == 1, &frame_id, &current, load, reported)
                && self.shared.eme_reported.swap(load, Ordering::SeqCst) != load
            {
                let page_url = CefString::from(&frame.url()).to_string();
                self.shared
                    .send(Event::ProtectedContentRequested { page_url, load });
            }
            1
        }
    }
}

// ---------------------------------------------------------------- rendering

wrap_render_handler! {
    struct PageRenderHandler {
        shared: Arc<Shared>,
    }

    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(rect) = rect {
                let (width, height, _) = *lock(&self.shared.size);
                *rect = Rect { x: 0, y: 0, width, height };
            }
        }

        fn screen_info(
            &self,
            _browser: Option<&mut Browser>,
            screen_info: Option<&mut ScreenInfo>,
        ) -> i32 {
            let Some(info) = screen_info else { return 0 };
            let (width, height, scale) = *lock(&self.shared.size);
            info.device_scale_factor = scale;
            info.rect = Rect { x: 0, y: 0, width, height };
            info.available_rect = info.rect.clone();
            1
        }

        fn on_popup_show(&self, _browser: Option<&mut Browser>, show: i32) {
            if show == 0 {
                self.shared.place_popup(None);
            }
        }

        fn on_popup_size(&self, _browser: Option<&mut Browser>, rect: Option<&Rect>) {
            if let Some(rect) = rect {
                self.shared.place_popup(Some((rect.x, rect.y)));
            }
        }

        fn on_paint(
            &self,
            _browser: Option<&mut Browser>,
            type_: PaintElementType,
            _dirty_rects: Option<&[Rect]>,
            buffer: *const u8,
            width: i32,
            height: i32,
        ) {
            if buffer.is_null() || width <= 0 || height <= 0 {
                return;
            }
            let len = width as usize * height as usize * 4;
            // SAFETY: cef-rs hands over CEF's raw paint buffer; CEF guarantees it holds
            // `width * height` BGRA pixels for the duration of this call. Copied right away.
            #[allow(unsafe_code)]
            let bgra = unsafe { std::slice::from_raw_parts(buffer, len) }.to_vec();
            let (width, height) = (width as u32, height as u32);
            self.shared.paint(type_, PaintedFrame { width, height, bgra });
        }

        fn start_dragging(
            &self,
            _browser: Option<&mut Browser>,
            _drag_data: Option<&mut DragData>,
            _allowed_ops: DragOperationsMask,
            _x: i32,
            _y: i32,
        ) -> i32 {
            // Drags out of the page are not supported in M1: abort instead of CEF's default.
            0
        }
    }
}

// ---------------------------------------------------------------- life span and popups

/// The URL of the page behind `frame`, which opens a popup: an `about:blank` or `about:srcdoc`
/// frame has the origin of the frame that holds it, so its nearest ancestor with a URL of its
/// own. `about:blank` when there is none (the tab is itself such a popup).
fn opener_url(frame: &Frame) -> String {
    let url = |f: &Frame| CefString::from(&f.url()).to_string();
    let parents = std::iter::successors(frame.parent(), |f| f.parent());
    first_real_url(std::iter::once(url(frame)).chain(parents.map(|f| url(&f))))
}

/// The first of `urls` that is not empty or `about:`, else `about:blank`.
fn first_real_url(mut urls: impl Iterator<Item = String>) -> String {
    urls.find(|url| !url.is_empty() && !url.starts_with("about:"))
        .unwrap_or_else(|| "about:blank".to_owned())
}

wrap_life_span_handler! {
    struct PageLifeSpanHandler {
        shared: Arc<Shared>,
    }

    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _popup_id: i32,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            window_info: Option<&mut WindowInfo>,
            client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            let url = text(target_url);
            let allowed = policy::popup_allowed(user_gesture == 1, &url);
            let (Some(window_info), Some(client), true) = (window_info, client, allowed) else {
                eprintln!("webview: popup blocked: {}", address(url));
                return 1;
            };
            // Keep CEF's popup browser (window.opener keeps working) but render it off-screen:
            // it never gets a native window.
            let (width, height, scale) = *lock(&self.shared.size);
            let popup = Page::new_shared(width, height, scale);
            let opener_url = frame.map(|f| opener_url(f)).unwrap_or_default();
            *lock(&popup.opener) = Some((self.shared.tx.clone(), url, opener_url));
            popup.opened_by_page.store(true, Ordering::SeqCst);
            // The click that opened it may be for a download (`target="_blank"`).
            *lock(&popup.gesture) = lock(&self.shared.gesture).clone();
            window_info.windowless_rendering_enabled = 1;
            window_info.runtime_style = RuntimeStyle::ALLOY;
            *client = Some(PageClient::new(popup));
            0
        }

        fn on_before_dev_tools_popup(
            &self,
            _browser: Option<&mut Browser>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _use_default_window: Option<&mut i32>,
        ) {
            // DevTools opened from inside DevTools: CEF's default Chrome-style window.
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return };
            if let Some(open) = lock(&OPEN_BROWSERS).as_mut() {
                open.insert(browser.identifier(), browser.clone());
            }
            *lock(&self.shared.browser) = Some(browser.clone());
            if self.shared.close_requested.load(Ordering::SeqCst) {
                // Closed (or dropped unadopted) before CEF finished creating it.
                if let Some(host) = browser.host() {
                    host.close_browser(1);
                }
                return;
            }
            if let Some(host) = browser.host() {
                host.was_resized();
                host.set_focus(self.shared.focused.load(Ordering::SeqCst).into());
                if self.shared.hidden.load(Ordering::SeqCst) {
                    host.was_hidden(1);
                }
            }
            if let Some((opener, url, opener_url)) = lock(&self.shared.opener).take() {
                let popup = Popup::new(Page(self.shared.clone()));
                let _ = opener.unbounded_send(Msg::Event(Event::Popup {
                    popup,
                    url,
                    opener_url,
                }));
            }
        }

        fn do_close(&self, _browser: Option<&mut Browser>) -> i32 {
            // Windowless: 0 lets CEF destroy the browser (`on_before_close` reports it), 1
            // cancels the close. A page's `window.close()` lands here too.
            let shared = &self.shared;
            let by_app = shared.close_requested.load(Ordering::SeqCst)
                || SHUTTING_DOWN.load(Ordering::SeqCst);
            if policy::close_allowed(by_app, shared.opened_by_page.load(Ordering::SeqCst)) {
                0
            } else {
                eprintln!("webview: window.close() refused: a page did not open this tab");
                1
            }
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let mut closed = None;
            if let (Some(open), Some(browser)) = (lock(&OPEN_BROWSERS).as_mut(), browser) {
                open.remove(&browser.identifier());
                closed = Some(browser.identifier());
            }
            if let Some(id) = closed {
                crate::download::browser_closed(id);
            }
            *lock(&self.shared.browser) = None;
            Page(self.shared.clone()).stop_asking();
            self.shared.send(Event::Closed);
        }
    }
}

// ---------------------------------------------------------------- display

wrap_display_handler! {
    struct PageDisplayHandler {
        shared: Arc<Shared>,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            if frame.is_some_and(|f| f.is_main() == 1) {
                self.shared.send(Event::AddressChanged(text(url)));
            }
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            let title = policy::plain_text(&text(title), TITLE_MAX_CHARS);
            self.shared.send(Event::TitleChanged(title));
        }

        fn on_favicon_urlchange(
            &self,
            browser: Option<&mut Browser>,
            icon_urls: Option<&mut CefStringList>,
        ) {
            let urls: Vec<String> = icon_urls.map(std::mem::take).into_iter().flatten().collect();
            let Some(url) = urls.into_iter().find(|u| policy::page_url(u).is_some()) else {
                return;
            };
            let Some(browser) = browser else { return };
            // The page the icon belongs to, read before the download starts: one that finishes
            // after the tab moved on to another site must not label it.
            let page_url = browser
                .main_frame()
                .map(|f| CefString::from(&f.url()).to_string())
                .unwrap_or_default();
            if let Some(host) = browser.host() {
                let mut callback = FaviconCallback::new(self.shared.clone(), page_url);
                host.download_image(
                    Some(&CefString::from(url.as_str())),
                    1,
                    FAVICON_MAX_EDGE,
                    0,
                    Some(&mut callback),
                );
            }
        }

        fn on_fullscreen_mode_change(&self, _browser: Option<&mut Browser>, fullscreen: i32) {
            let on = fullscreen == 1;
            self.shared.fullscreen.store(on, Ordering::SeqCst);
            self.shared.send(Event::FullscreenChanged(on));
        }

        fn on_media_access_change(
            &self,
            _browser: Option<&mut Browser>,
            has_video_access: i32,
            has_audio_access: i32,
        ) {
            self.shared.send(Event::DevicesInUse(Devices {
                camera: has_video_access == 1,
                microphone: has_audio_access == 1,
            }));
        }

        fn on_tooltip(&self, _browser: Option<&mut Browser>, text: Option<&mut CefString>) -> i32 {
            let tooltip = text.map(|t| t.to_string()).unwrap_or_default();
            self.shared.send(Event::Tooltip(policy::plain_text(&tooltip, TEXT_MAX_CHARS)));
            // Handled: CEF never shows a native tooltip.
            1
        }

        fn on_status_message(&self, _browser: Option<&mut Browser>, value: Option<&CefString>) {
            let status = policy::link_target(&text(value), TEXT_MAX_CHARS);
            self.shared.send(Event::StatusMessage(status));
        }

        fn on_cursor_change(
            &self,
            _browser: Option<&mut Browser>,
            _cursor: std::os::raw::c_ulong,
            type_: CursorType,
            _custom_cursor_info: Option<&CursorInfo>,
        ) -> i32 {
            let _ = self.shared.tx.unbounded_send(Msg::Cursor(cursor_style(type_)));
            1
        }
    }
}

wrap_download_image_callback! {
    struct FaviconCallback {
        shared: Arc<Shared>,
        page_url: String,
    }

    impl DownloadImageCallback {
        fn on_download_image_finished(
            &self,
            _image_url: Option<&CefString>,
            _http_status_code: i32,
            image: Option<&mut Image>,
        ) {
            // CEF returns nothing without the size outputs (they are references in C++).
            let (mut width, mut height) = (0, 0);
            let png = image.and_then(|i| i.as_png(1.0, 1, Some(&mut width), Some(&mut height)));
            let Some(png) = png else {
                return;
            };
            let size = png.size();
            if size == 0 || size > FAVICON_MAX_BYTES {
                return;
            }
            let mut bytes = vec![0u8; size];
            if png.data(Some(&mut bytes), 0) == size {
                self.shared.send(Event::FaviconChanged {
                    png: bytes,
                    page_url: self.page_url.clone(),
                });
            }
        }
    }
}

// ---------------------------------------------------------------- loading and navigation

/// Hides "Turn on enhanced protection" on Chromium's warning page for a certificate: that is Google
/// Safe Browsing, which Suvo has off, and the link does nothing. No preference hides it. A website
/// (the error was one of an image, say) is left alone: it cannot change its `location`.
const HIDE_ENHANCED: &str = "if (location.protocol === 'chrome-error:') \
    document.getElementById('enhanced-protection-message')?.style.setProperty('display', 'none')";

/// Reloads the page once `server` is there, unless the tab shows something else by then or is gone.
/// `error_page` is its number in [`Shared::documents`].
fn reload_when_there(shared: &Arc<Shared>, error_page: u64, server: LocalServer) {
    let shared = Arc::downgrade(shared);
    std::thread::spawn(move || {
        loop {
            // Only for this moment, so that a closed tab goes away.
            let Some(loading) = shared.upgrade().and_then(|s| s.waits(error_page, &server)) else {
                return;
            };
            // Something else may be loading, and a reload would stop it.
            if !loading && server.answers() {
                break;
            }
            std::thread::sleep(local_server::LOOK_EVERY);
        }
        // Once only: the page may turn out to be a download, and the error page stays. If the server
        // is gone again, there is a new error page.
        if let Some(shared) = shared.upgrade() {
            let mut task = OpenLocalPage::new(shared, error_page, server);
            post_task(ThreadId::UI, Some(&mut task));
        }
    });
}

impl Shared {
    /// Whether something is loading while the tab still shows this error page; `None`: it does not.
    fn waits(&self, error_page: u64, server: &LocalServer) -> Option<bool> {
        if self.documents.load(Ordering::SeqCst) != error_page
            || self.close_requested.load(Ordering::SeqCst)
            || SHUTTING_DOWN.load(Ordering::SeqCst)
        {
            return None;
        }
        let browser = lock(&self.browser).clone()?;
        let loading = browser.is_loading() == 1;
        let url = CefString::from(&browser.main_frame()?.url()).to_string();
        (loading || url == server.url).then_some(loading)
    }
}

wrap_task! {
    struct OpenLocalPage {
        shared: Arc<Shared>,
        error_page: u64,
        server: LocalServer,
    }

    impl Task {
        fn execute(&self) {
            if self.shared.waits(self.error_page, &self.server) == Some(false) {
                Page(self.shared.clone()).reload();
            }
        }
    }
}

wrap_load_handler! {
    struct PageLoadHandler {
        shared: Arc<Shared>,
    }

    impl LoadHandler {
        fn on_load_start(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _transition_type: TransitionType,
        ) {
            // Called once a frame committed. The main frame: the new document's blocked count.
            // Every frame, iframes in other processes included: the shield's cosmetic CSS for
            // its own URL (`shield::cosmetic_script` says why in the page's main world).
            let Some(frame) = frame else { return };
            let id = CefString::from(&frame.identifier()).to_string();
            let main = frame.is_main() == 1;
            if lock(&self.shared.menu).new_document(main, &id) {
                self.shared.send(Event::ContextMenuReset);
            }
            if main {
                self.shared.documents.fetch_add(1, Ordering::SeqCst);
                lock(&self.shared.refused).take();
                self.shared.load.store(eme::next_load_id(), Ordering::SeqCst);
                // A new document: nothing typed into it and no sound yet.
                self.shared.print_asked.store(false, Ordering::SeqCst);
                self.shared.send_msg(Msg::NewDocument);
                self.shared.send(Event::DevicesReset);
                self.shared.typed.store(false, Ordering::SeqCst);
                self.shared.played_audio.store(false, Ordering::SeqCst);
                // Chromium goes on searching in the new document and reports its matches. Nobody
                // asked to go to one of them.
                self.shared.scroll_to_match.store(false, Ordering::SeqCst);
                self.shared.on_match.store(false, Ordering::SeqCst);
                lock(&self.shared.step_after).take();
                if self.shared.finding.load(Ordering::SeqCst) {
                    self.shared.send(Event::FindReset);
                }
                let count = lock(&self.shared.blocked).committed();
                self.shared.send(Event::BlockedCount(count));
            } else {
                lock(&self.shared.blocked).frame_committed(&id);
            }
            let url = CefString::from(&frame.url()).to_string();
            if let Some(script) = shield::cosmetic_script(&url) {
                frame.execute_java_script(Some(&CefString::from(script.as_str())), None, 0);
            }
        }

        fn on_load_error(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            error_code: Errorcode,
            _error_text: Option<&CefString>,
            failed_url: Option<&CefString>,
        ) {
            // Aborted: the page stays as it is.
            if frame.is_none_or(|f| f.is_main() != 1)
                || error_code == sys::cef_errorcode_t::ERR_ABORTED.into()
            {
                return;
            }
            let error_page = self.shared.documents.fetch_add(1, Ordering::SeqCst) + 1;
            let refused = error_code == sys::cef_errorcode_t::ERR_CONNECTION_REFUSED.into();
            // A form would be sent a second time.
            let entry = browser.and_then(|b| b.host()).and_then(|h| h.visible_navigation_entry());
            let form = entry.is_none_or(|e| e.has_post_data() == 1);
            let server = LocalServer::of(&text(failed_url)).filter(|_| refused && !form);
            *lock(&self.shared.refused) = server.map(|server| (error_page, server));
        }

        fn on_loading_state_change(
            &self,
            browser: Option<&mut Browser>,
            is_loading: i32,
            can_go_back: i32,
            can_go_forward: i32,
        ) {
            if is_loading == 0 {
                let browser = browser.map(|b| b.clone());
                let host = browser.as_ref().and_then(|b| b.host());
                if let Some(entry) = host.and_then(|h| h.visible_navigation_entry()) {
                    let url = CefString::from(&entry.url()).to_string();
                    self.shared.send(Event::Shown(url));
                }
                // Chromium reports no load of its warning page.
                if self.shared.certificate_error.swap(false, Ordering::SeqCst)
                    && let Some(frame) = browser.as_ref().and_then(|b| b.main_frame())
                {
                    frame.execute_java_script(Some(&CefString::from(HIDE_ENHANCED)), None, 0);
                }
                let refused = lock(&self.shared.refused).take();
                if let Some((error_page, server)) = refused
                    && let Some(frame) = browser.and_then(|b| b.main_frame())
                {
                    let script = CefString::from(server.script().as_str());
                    frame.execute_java_script(Some(&script), None, 0);
                    reload_when_there(&self.shared, error_page, server);
                }
                lock(&self.shared.blocked).load_ended();
                lock(&self.shared.navigating_to).clear();
            }
            self.shared.send(Event::LoadingChanged {
                loading: is_loading == 1,
                can_go_back: can_go_back == 1,
                can_go_forward: can_go_forward == 1,
            });
        }
    }
}

wrap_request_handler! {
    struct PageRequestHandler {
        shared: Arc<Shared>,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let url = request
                .map(|r| CefString::from(&r.url()).to_string())
                .unwrap_or_default();
            if let Some(reader) = self.shared.reader.get() {
                let step = policy::reader_navigation(reader, &url, user_gesture == 1);
                if let ReaderStep::Follow(url) = &step {
                    self.shared.send(Event::Followed(url.clone()));
                }
                return (step != ReaderStep::Load).into();
            }
            let main = frame.map(|f| f.is_main() == 1);
            let allowed = policy::navigation_allowed(main, &url);
            if !allowed {
                eprintln!("webview: navigation cancelled (main frame: {main:?}): {}", address(url));
            }
            (!allowed).into()
        }

        fn on_open_urlfrom_tab(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            target_url: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            user_gesture: i32,
        ) -> i32 {
            if let (1, Some(url)) = (user_gesture, policy::page_url(&text(target_url))) {
                self.shared.send(Event::OpenInNewTab(url));
            }
            // Always handled here: CEF never opens a tab or window itself.
            1
        }

        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            Some(PageResources::new(
                self.shared.clone(),
                text(request_initiator),
                OnceLock::new(),
            ))
        }

        fn auth_credentials(
            &self,
            browser: Option<&mut Browser>,
            origin_url: Option<&CefString>,
            is_proxy: i32,
            host: Option<&CefString>,
            port: i32,
            realm: Option<&CefString>,
            _scheme: Option<&CefString>,
            callback: Option<&mut AuthCallback>,
        ) -> i32 {
            // Runs on CEF's IO thread, only with `--disable-chrome-login-prompt` (hardening). CEF
            // gives the URL of the request that was refused, not the frame that made it.
            let url = text(origin_url);
            let Some(callback) = callback else { return 0 };
            let page_url = main_frame_url(browser);
            if !policy::sign_in_allowed(&url, &page_url, &lock(&self.shared.navigating_to)) {
                eprintln!("webview: sign-in of another site refused: {}", address(url));
                return 0;
            }
            self.shared.sign_in_asked.store(true, Ordering::SeqCst);
            self.shared.send(Event::SignIn(SignIn {
                url,
                proxy: (is_proxy == 1).then(|| policy::proxy_url(&text(host), port)),
                realm: text(realm),
                gesture: self.shared.gesture.clone(),
                reply: Arc::new(SignInReply(Mutex::new(Some(callback.clone())))),
            }));
            1
        }

        fn on_certificate_error(
            &self,
            _browser: Option<&mut Browser>,
            _cert_error: Errorcode,
            request_url: Option<&CefString>,
            _ssl_info: Option<&mut Sslinfo>,
            _callback: Option<&mut Callback>,
        ) -> i32 {
            // Suvo never goes past it: the request fails and Chromium shows its warning page, where
            // only the user can.
            eprintln!("webview: certificate error for {}", address(text(request_url)));
            self.shared.certificate_error.store(true, Ordering::SeqCst);
            lock(&self.shared.refused).take();
            self.shared.documents.fetch_add(1, Ordering::SeqCst);
            0
        }

        fn on_select_client_certificate(
            &self,
            _browser: Option<&mut Browser>,
            _is_proxy: i32,
            _host: Option<&CefString>,
            _port: i32,
            _certificates: Option<&[Option<X509Certificate>]>,
            callback: Option<&mut SelectClientCertificateCallback>,
        ) -> i32 {
            // Continue without a client certificate; never pick one silently.
            if let Some(callback) = callback {
                callback.select(None);
            }
            1
        }

        fn on_render_process_terminated(
            &self,
            _browser: Option<&mut Browser>,
            status: TerminationStatus,
            error_code: i32,
            _error_string: Option<&CefString>,
        ) {
            eprintln!("webview: renderer terminated ({status:?}, {error_code})");
            self.shared.send(Event::Crashed);
        }
    }
}

fn frame_id(frame: &Frame) -> String {
    CefString::from(&frame.identifier()).to_string()
}

wrap_resource_request_handler! {
    struct PageResources {
        shared: Arc<Shared>,
        // Origin of the page that makes the request; empty for a navigation from the chrome.
        initiator: String,
        // The URL first asked for, before any redirect ([`Blocked::first_url`]).
        first_url: OnceLock<String>,
    }

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            // Runs on CEF's IO thread for every request of the page: the shield decides.
            let Some(request) = request else {
                return ReturnValue::CONTINUE;
            };
            let kind = request.resource_type();
            let url = CefString::from(&request.url()).to_string();
            let shared = &self.shared;
            let first_url = self.first_url.get_or_init(|| {
                let redirected = frame.as_ref().and_then(|f| {
                    lock(&shared.blocked).first_url(&frame_id(f), request.identifier())
                });
                redirected.unwrap_or_else(|| url.clone())
            });
            if kind == ResourceType::MAIN_FRAME {
                lock(&shared.blocked).navigation_started();
                // Also for each redirect: the last address is the one that may ask.
                *lock(&shared.navigating_to) = url.clone();
                if shared.sign_in_asked.swap(false, Ordering::SeqCst) {
                    shared.send(Event::SignInReset);
                }
            }
            let source = if kind == ResourceType::MAIN_FRAME { "" } else { &self.initiator };
            match shield::check(&url, source, kind) {
                Decision::Allow => ReturnValue::CONTINUE,
                Decision::Redirect(clean) => {
                    request.set_url(Some(&CefString::from(clean.as_str())));
                    ReturnValue::CONTINUE
                }
                Decision::Block => {
                    // The element that made the request lives in the requesting frame, a
                    // blocked `<iframe>` in its parent: collapse it there.
                    let holder = match frame {
                        Some(f) if kind == ResourceType::SUB_FRAME => f.parent(),
                        Some(f) => Some(f.clone()),
                        None => None,
                    };
                    let mut blocked = lock(&shared.blocked);
                    if let Some(holder) = holder.filter(|_| shield::collapsible(kind)) {
                        let id = frame_id(&holder);
                        if blocked.collapse(&id, first_url, Instant::now()) {
                            let script = shield::collapse_script(first_url);
                            holder.execute_java_script(Some(&CefString::from(script.as_str())), None, 0);
                        }
                    }
                    // Chromium asks again for a blocked image: count each URL once per page.
                    if let Some(count) = blocked.block(url) {
                        shared.send(Event::BlockedCount(count));
                    }
                    ReturnValue::CANCEL
                }
            }
        }

        fn on_resource_redirect(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _response: Option<&mut Response>,
            _new_url: Option<&mut CefString>,
        ) {
            if let (Some(frame), Some(request), Some(first_url)) =
                (frame, request, self.first_url.get())
                && shield::collapsible(request.resource_type())
            {
                lock(&self.shared.blocked).redirect(
                    &frame_id(frame),
                    request.identifier(),
                    first_url.clone(),
                );
            }
        }

        fn on_protocol_execution(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            allow_os_execution: Option<&mut i32>,
        ) {
            // Trust: external protocols (mailto:, magnet:, ...) never reach the OS in M1.
            if let Some(allow) = allow_os_execution {
                *allow = 0;
            }
        }
    }
}

// ---------------------------------------------------------------- prompts

/// The kind of a JavaScript dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt,
    /// "Leave site?" (`beforeunload`); `reload` says whether the page is being reloaded.
    BeforeUnload {
        reload: bool,
    },
}

struct DialogReply(Mutex<Option<JsdialogCallback>>);

impl DialogReply {
    fn answer(&self, ok: bool, input: &str) {
        if let Some(callback) = lock(&self.0).take() {
            callback.cont(ok.into(), Some(&CefString::from(input)));
        }
    }
}

impl Drop for DialogReply {
    fn drop(&mut self) {
        self.answer(false, "");
    }
}

/// A JavaScript dialog the chrome draws tab-modal. Answer once with [`JsDialog::accept`] or
/// [`JsDialog::cancel`]; dropping every clone unanswered cancels it.
#[derive(Clone)]
pub struct JsDialog {
    pub kind: DialogKind,
    /// The URL of the frame that asked, to show its origin (for `beforeunload` the main frame).
    pub origin: String,
    /// The main frame's current URL as CEF reports it: the page that asks, also while a typed
    /// navigation away from it waits on `beforeunload` (the model already holds the target).
    pub page_url: String,
    pub message: String,
    pub default_prompt: String,
    reply: Arc<DialogReply>,
}

impl std::fmt::Debug for JsDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsDialog")
            .field("kind", &self.kind)
            .field("origin", &self.origin)
            .field("message", &self.message)
            .finish_non_exhaustive()
    }
}

impl JsDialog {
    /// OK / Leave; `input` is the prompt's answer (ignored for other kinds).
    pub fn accept(&self, input: &str) {
        self.reply.answer(true, input);
    }

    /// Cancel / Stay.
    pub fn cancel(&self) {
        self.reply.answer(false, "");
    }
}

/// The main frame's current (committed) URL, empty if CEF gives none.
pub(crate) fn main_frame_url(browser: Option<&mut Browser>) -> String {
    browser
        .and_then(|b| b.main_frame())
        .map(|f| CefString::from(&f.url()).to_string())
        .unwrap_or_default()
}

wrap_jsdialog_handler! {
    struct PageJsDialogHandler {
        shared: Arc<Shared>,
    }

    impl JsdialogHandler {
        fn on_jsdialog(
            &self,
            browser: Option<&mut Browser>,
            origin_url: Option<&CefString>,
            dialog_type: JsdialogType,
            message_text: Option<&CefString>,
            default_prompt_text: Option<&CefString>,
            callback: Option<&mut JsdialogCallback>,
            _suppress_message: Option<&mut i32>,
        ) -> i32 {
            let kind = match dialog_type {
                JsdialogType::CONFIRM => DialogKind::Confirm,
                JsdialogType::PROMPT => DialogKind::Prompt,
                _ => DialogKind::Alert,
            };
            let Some(callback) = callback else { return 0 };
            self.shared.send(Event::Dialog(JsDialog {
                kind,
                origin: text(origin_url),
                page_url: main_frame_url(browser),
                message: policy::plain_text(&text(message_text), TEXT_MAX_CHARS),
                default_prompt: policy::plain_text(&text(default_prompt_text), TEXT_MAX_CHARS),
                reply: Arc::new(DialogReply(Mutex::new(Some(callback.clone())))),
            }));
            1
        }

        fn on_before_unload_dialog(
            &self,
            browser: Option<&mut Browser>,
            message_text: Option<&CefString>,
            is_reload: i32,
            callback: Option<&mut JsdialogCallback>,
        ) -> i32 {
            let Some(callback) = callback else { return 0 };
            let page_url = main_frame_url(browser);
            self.shared.send(Event::Dialog(JsDialog {
                kind: DialogKind::BeforeUnload { reload: is_reload == 1 },
                origin: page_url.clone(),
                page_url,
                message: policy::plain_text(&text(message_text), TEXT_MAX_CHARS),
                default_prompt: String::new(),
                reply: Arc::new(DialogReply(Mutex::new(Some(callback.clone())))),
            }));
            1
        }

        fn on_reset_dialog_state(&self, _browser: Option<&mut Browser>) {
            self.shared.send(Event::DialogReset);
        }

        fn on_dialog_closed(&self, _browser: Option<&mut Browser>) {}
    }
}

struct SignInReply(Mutex<Option<AuthCallback>>);

impl Drop for SignInReply {
    fn drop(&mut self) {
        if let Some(callback) = lock(&self.0).take() {
            callback.cancel();
        }
    }
}

/// A server or proxy that asks for a user name and password (HTTP authentication). Answer once
/// with [`SignIn::accept`] or [`SignIn::cancel`]; dropping every clone unanswered cancels it, and
/// the page shows what the server sent with its refusal.
#[derive(Clone)]
pub struct SignIn {
    /// The URL of the refused request as CEF reports it, to show its origin.
    pub url: String,
    /// The proxy, if it is the one that asks ([`policy::proxy_url`]).
    pub proxy: Option<String>,
    /// The server's own name for what is protected. Untrusted text, never shown.
    realm: String,
    gesture: Arc<Mutex<GestureGate>>,
    reply: Arc<SignInReply>,
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignIn").finish_non_exhaustive()
    }
}

impl SignIn {
    /// Whether one answer serves both: a page often sends several requests at once.
    pub fn same_question(&self, other: &SignIn) -> bool {
        let same_asker = match (&self.proxy, &other.proxy) {
            (None, None) => suvo_model::origin(&self.url) == suvo_model::origin(&other.url),
            (a, b) => a == b,
        };
        same_asker && self.realm == other.realm
    }

    /// Sends the user name and password; if they are wrong, the server asks again
    /// ([`Event::SignIn`]).
    pub fn accept(&self, user: &str, password: &str) {
        // The user acted: a download behind the sign-in may start, however long typing took.
        lock(&self.gesture).note_gesture(std::time::Instant::now());
        if let Some(callback) = lock(&self.reply.0).take() {
            callback.cont(
                Some(&CefString::from(user)),
                Some(&CefString::from(password)),
            );
        }
    }

    pub fn cancel(&self) {
        if let Some(callback) = lock(&self.reply.0).take() {
            callback.cancel();
        }
    }
}

struct ChooserReply(Mutex<Option<FileDialogCallback>>);

impl Drop for ChooserReply {
    fn drop(&mut self) {
        if let Some(callback) = lock(&self.0).take() {
            callback.cancel();
        }
    }
}

/// A file field the user clicked: open the system's file dialog and answer with
/// [`FileChooser::choose`]; dropping every clone unanswered chooses nothing.
#[derive(Clone)]
pub struct FileChooser {
    /// The main frame's current URL as CEF reports it, to show its origin.
    pub page_url: String,
    pub multiple: bool,
    pub accept: AcceptedTypes,
    shared: Arc<Shared>,
    /// The page load that asked: a later document gets nothing. A second line behind Chromium, which
    /// ties the answer to the document that asked, also in a frame. Only Chromium covers a frame that
    /// navigated: this is the main frame's load.
    load: u64,
    reply: Arc<ChooserReply>,
}

impl std::fmt::Debug for FileChooser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileChooser")
            .field("page_url", &self.page_url)
            .field("multiple", &self.multiple)
            .finish_non_exhaustive()
    }
}

impl FileChooser {
    /// Hands the files the user chose to the page that asked, or cancels if it is gone. CEF takes
    /// text only: if a path is not UTF-8 the page gets nothing and this returns `false`.
    pub fn choose(&self, paths: &[std::path::PathBuf]) -> bool {
        let Some(callback) = lock(&self.reply.0).take() else {
            return true;
        };
        let same_page = self.shared.load.load(Ordering::SeqCst) == self.load;
        let texts = policy::chosen_files(paths, same_page);
        match &texts {
            Some(texts) if !texts.is_empty() => {
                let mut files = CefStringList::new();
                for path in texts {
                    files.append(path);
                }
                // Like typed text: a discard would lose the choice.
                self.shared.typed.store(true, Ordering::SeqCst);
                callback.cont(Some(&mut files));
            }
            _ => callback.cancel(),
        }
        texts.is_some()
    }
}

wrap_dialog_handler! {
    struct PageFileChooser {
        shared: Arc<Shared>,
    }

    impl DialogHandler {
        fn on_file_dialog(
            &self,
            browser: Option<&mut Browser>,
            mode: FileDialogMode,
            _title: Option<&CefString>,
            _default_file_path: Option<&CefString>,
            accept_filters: Option<&mut CefStringList>,
            accept_extensions: Option<&mut CefStringList>,
            _accept_descriptions: Option<&mut CefStringList>,
            callback: Option<&mut FileDialogCallback>,
        ) -> i32 {
            // Always answered here, never with CEF's native dialog.
            let Some(callback) = callback else { return 1 };
            let asked = lock(&self.shared.gesture).allow(std::time::Instant::now());
            if !asked || !policy::file_dialog_allowed(mode) {
                eprintln!("webview: file dialog refused ({mode:?})");
                callback.cancel();
                if asked && mode == FileDialogMode::OPEN_FOLDER {
                    self.shared.send(Event::FolderRefused);
                }
                return 1;
            }
            self.shared.send(Event::FileChooser(FileChooser {
                page_url: main_frame_url(browser),
                multiple: mode == FileDialogMode::OPEN_MULTIPLE,
                // Taken: a copy of the list, as `cef` makes it, is empty.
                accept: policy::accepted_types(
                    accept_filters.map(std::mem::take).into_iter().flatten(),
                    accept_extensions.map(std::mem::take).into_iter().flatten(),
                ),
                shared: self.shared.clone(),
                load: self.shared.load.load(Ordering::SeqCst),
                reply: Arc::new(ChooserReply(Mutex::new(Some(callback.clone())))),
            }));
            1
        }
    }
}

fn file_drag_event(x: i32, y: i32) -> MouseEvent {
    MouseEvent {
        x,
        y,
        modifiers: sys::cef_event_flags_t::EVENTFLAG_LEFT_MOUSE_BUTTON.0,
    }
}

/// Any of them is a copy: the other program is told so whatever the page picks.
fn file_drag_operations() -> DragOperationsMask {
    use sys::cef_drag_operations_mask_t as Kind;
    let all = [
        Kind::DRAG_OPERATION_COPY,
        Kind::DRAG_OPERATION_LINK,
        Kind::DRAG_OPERATION_MOVE,
    ];
    all.into_iter()
        .fold(Kind::DRAG_OPERATION_NONE, |a, b| a | b)
        .into()
}

wrap_drag_handler! {
    struct FilesOnly;

    impl DragHandler {
        fn on_drag_enter(
            &self,
            _browser: Option<&mut Browser>,
            drag_data: Option<&mut DragData>,
            _mask: DragOperationsMask,
        ) -> i32 {
            // Trust: only the user's files (`Page::files_enter`), never data of the chrome.
            drag_data.is_none_or(|data| data.is_file() == 0).into()
        }
    }
}

wrap_focus_handler! {
    struct PageFocusHandler {
        shared: Arc<Shared>,
    }

    impl FocusHandler {
        fn on_set_focus(&self, _browser: Option<&mut Browser>, _source: FocusSource) -> i32 {
            // Trust: only the chrome gives a page focus; a page's focus() or autofocus never
            // takes it while the webview is not focused in the chrome.
            (!self.shared.focused.load(Ordering::SeqCst)).into()
        }

        fn on_take_focus(&self, _browser: Option<&mut Browser>, _next: i32) {}
    }
}

wrap_audio_handler! {
    struct AudibleWatcher {
        shared: Arc<Shared>,
    }

    impl AudioHandler {
        fn audio_parameters(
            &self,
            _browser: Option<&mut Browser>,
            _params: Option<&mut AudioParameters>,
        ) -> i32 {
            // CEF asks each time the page becomes audible. Refusing the capture keeps normal
            // playback (accepting it would mute the page); only the fact is kept.
            self.shared.played_audio.store(true, Ordering::SeqCst);
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(page: &Page) -> bool {
        page.0.close_requested.load(Ordering::SeqCst)
    }

    #[test]
    fn each_blocked_url_counts_once_up_to_the_cap() {
        let mut blocked = HashSet::new();
        assert_eq!(
            note_blocked(&mut blocked, "https://ads.example/a".into()),
            Some(1)
        );
        assert_eq!(
            note_blocked(&mut blocked, "https://ads.example/a".into()),
            None
        );
        for i in 1..BLOCKED_MAX {
            note_blocked(&mut blocked, format!("https://ads.example/{i}"));
        }
        assert_eq!(blocked.len(), BLOCKED_MAX);
        assert_eq!(
            note_blocked(&mut blocked, "https://ads.example/more".into()),
            None
        );
        assert_eq!(blocked.len(), BLOCKED_MAX);
    }

    #[test]
    fn the_blocked_count_starts_over_when_a_navigation_commits() {
        let mut blocked = Blocked::default();
        assert_eq!(blocked.block("https://ads.example/1".into()), Some(1));
        assert_eq!(blocked.block("https://ads.example/2".into()), Some(2));

        // A navigation starts but never commits (download, 204, blocked): the old page and
        // its count stay.
        blocked.navigation_started();
        assert_eq!(blocked.count(), 2);
        assert_eq!(blocked.block("https://ads.example/3".into()), Some(3));

        // The next navigation commits: only what was blocked since it started counts.
        blocked.navigation_started();
        assert_eq!(blocked.block("https://ads.example/1".into()), None);
        assert_eq!(blocked.committed(), 1);
        assert_eq!(blocked.block("https://ads.example/1".into()), None);
        assert_eq!(blocked.block("https://ads.example/4".into()), Some(2));

        // A commit without a request of its own (about:blank, history): nothing blocked yet.
        assert_eq!(blocked.committed(), 0);
    }

    #[test]
    fn pages_without_a_background_are_white() {
        assert_eq!(browser_settings().background_color, 0xffff_ffff);
    }

    #[test]
    fn a_blank_frame_opens_popups_as_its_nearest_real_ancestor() {
        let first = |urls: &[&str]| first_real_url(urls.iter().map(|u| u.to_string()));
        assert_eq!(first(&["https://a.example/x"]), "https://a.example/x");
        // Not the top page: the ad frame wrote the blank frame.
        assert_eq!(
            first(&["about:blank", "https://ad.example/", "https://top.example/"]),
            "https://ad.example/"
        );
        assert_eq!(
            first(&["about:srcdoc", "https://top.example/"]),
            "https://top.example/"
        );
        assert_eq!(first(&["", "about:blank"]), "about:blank");
    }

    #[test]
    fn a_redirected_request_keeps_the_url_its_element_has() {
        let mut blocked = Blocked::default();
        assert_eq!(blocked.first_url("main", 1), None);
        blocked.redirect("main", 1, "https://site.example/go".into());
        assert_eq!(blocked.first_url("child", 1), None, "ids can repeat");
        let first = blocked.first_url("main", 1);
        assert_eq!(first.as_deref(), Some("https://site.example/go"));
        assert_eq!(
            blocked.first_url("main", 1),
            None,
            "asked once per redirect"
        );
        for i in 0..=BLOCKED_MAX as u64 {
            blocked.redirect("main", i, String::new());
        }
        assert!(blocked.redirected.len() <= BLOCKED_MAX);
    }

    #[test]
    fn blocked_elements_are_collapsed_once_at_a_time_per_frame_document() {
        let mut blocked = Blocked::default();
        let ad = "https://ads.example/a.png";
        let now = Instant::now();
        assert!(blocked.collapse("main", ad, now));
        assert!(!blocked.collapse("main", ad, now), "Chromium asks again");
        assert!(
            blocked.collapse("child", ad, now),
            "another frame has its own element"
        );
        // The child loads a new document: its elements are new.
        blocked.frame_committed("child");
        assert!(blocked.collapse("child", ad, now));
        assert!(!blocked.collapse("main", ad, now));
        // A new page: every frame starts over, already when its request starts (its blocked
        // subresources can reach the IO thread before the commit is reported).
        blocked.navigation_started();
        assert!(blocked.collapse("main", ad, now), "reload of the same page");
        blocked.committed();
        assert!(blocked.collapse("main", ad, now));
        // The script stops listening after a while: an element added later needs a new one.
        let later = now + COLLAPSE_LISTENS;
        assert!(blocked.collapse("main", ad, later));
        assert!(!blocked.collapse("main", ad, later));
        for i in 0..BLOCKED_MAX {
            blocked.collapse("main", &format!("https://ads.example/{i}"), later);
        }
        let more = "https://ads.example/more";
        assert!(!blocked.collapse("main", more, later), "capped");
        assert!(blocked.collapse("main", more, later + COLLAPSE_LISTENS));
    }

    #[test]
    fn a_navigation_that_never_commits_leaves_nothing_for_a_later_commit() {
        let mut blocked = Blocked::default();
        blocked.block("https://ads.example/1".into());
        // A download or 204: the request started, loading ended without a commit.
        blocked.navigation_started();
        blocked.block("https://ads.example/2".into());
        blocked.load_ended();
        assert_eq!(blocked.count(), 2, "the old page keeps its count");
        // A later commit without a request of its own (about:blank, history) starts at 0.
        assert_eq!(blocked.committed(), 0);
    }

    #[test]
    fn only_popups_and_marked_pages_count_as_opened_by_a_page() {
        let page = Page(Page::new_shared(10, 10, 1.0));
        assert!(!page.0.opened_by_page.load(Ordering::SeqCst));
        page.set_opened_by_page();
        assert!(page.0.opened_by_page.load(Ordering::SeqCst));
    }

    fn paint(page: &Page, type_: PaintElementType, byte: u8) {
        let frame = PaintedFrame {
            width: 1,
            height: 1,
            bgra: vec![byte; 4],
        };
        page.0.paint(type_, frame);
    }

    #[test]
    fn a_released_frame_comes_back_only_when_the_page_is_shown() {
        let page = Page(Page::new_shared(10, 10, 1.0));
        paint(&page, PaintElementType::VIEW, 7);
        page.set_hidden(true);
        page.release_frame();
        assert!(page.take_painted().page.is_none());
        // CEF painted this one before it knew that the page is hidden.
        paint(&page, PaintElementType::VIEW, 7);
        assert!(page.take_painted().page.is_none());
        page.set_hidden(false);
        paint(&page, PaintElementType::VIEW, 7);
        assert_eq!(page.take_painted().page.unwrap().bgra, [7; 4]);
    }

    #[test]
    fn a_visible_page_keeps_its_frame() {
        let page = Page(Page::new_shared(10, 10, 1.0));
        paint(&page, PaintElementType::VIEW, 7);
        page.release_frame();
        assert!(page.take_painted().page.is_some());
    }

    #[test]
    fn a_popup_widget_has_its_own_image_until_it_closes() {
        let page = Page(Page::new_shared(10, 10, 1.0));
        paint(&page, PaintElementType::POPUP, 1);
        assert!(page.take_painted().popup.is_none(), "it has no place yet");
        page.0.place_popup(Some((3, 4)));
        paint(&page, PaintElementType::POPUP, 1);
        let painted = page.take_painted();
        assert!(painted.page.is_none(), "the page did not change");
        assert_eq!(painted.popup.unwrap().bgra, [1; 4]);
        assert_eq!(painted.popup_origin, Some((3, 4)));
        // Moved without a new image.
        page.0.place_popup(Some((5, 6)));
        assert!(page.0.frame_pending.load(Ordering::SeqCst));
        let painted = page.take_painted();
        assert!(painted.popup.is_none());
        assert_eq!(painted.popup_origin, Some((5, 6)));
        // Closed before the view took its last image, and one that CEF painted too late.
        paint(&page, PaintElementType::POPUP, 2);
        page.0.place_popup(None);
        paint(&page, PaintElementType::POPUP, 3);
        let painted = page.take_painted();
        assert!(painted.popup.is_none() && painted.popup_origin.is_none());
    }

    #[test]
    fn an_unadopted_popup_is_closed_when_the_last_clone_drops() {
        let page = Page(Page::new_shared(10, 10, 1.0));
        let popup = Popup::new(page.clone());
        let clone = popup.clone();
        drop(popup);
        assert!(!closed(&page), "closed while a clone is alive");
        drop(clone);
        assert!(closed(&page));
    }

    #[test]
    fn an_adopted_popup_stays_open() {
        let page = Page(Page::new_shared(10, 10, 1.0));
        let popup = Popup::new(page.clone());
        let adopted = popup.adopt().expect("first adopt");
        assert!(popup.adopt().is_none(), "adopted twice");
        drop(popup);
        assert!(!closed(&adopted));
    }

    #[test]
    fn closing_a_popup_closes_its_page() {
        let page = Page(Page::new_shared(10, 10, 1.0));
        let popup = Popup::new(page.clone());
        popup.close();
        assert!(closed(&page));
        assert!(popup.adopt().is_none());
    }

    fn sign_in(url: &str, proxy: Option<&str>, realm: &str) -> SignIn {
        SignIn {
            url: url.into(),
            proxy: proxy.map(Into::into),
            realm: realm.into(),
            gesture: Arc::default(),
            reply: Arc::new(SignInReply(Mutex::new(None))),
        }
    }

    #[test]
    fn requests_with_the_same_question_share_one_sign_in() {
        let first = sign_in("https://a.example/1", None, "Staff");
        assert!(first.same_question(&sign_in("https://a.example/2", None, "Staff")));
        assert!(!first.same_question(&sign_in("https://a.example/2", None, "Admins")));
        assert!(!first.same_question(&sign_in("https://b.example/1", None, "Staff")));
        let proxy = Some("http://proxy.example:3128");
        assert!(!first.same_question(&sign_in("https://a.example/1", proxy, "Staff")));
        // One proxy asks the same for every site behind it.
        assert!(
            sign_in("https://a.example/", proxy, "Staff").same_question(&sign_in(
                "https://b.example/",
                proxy,
                "Staff"
            ))
        );
    }

    #[test]
    fn signing_in_counts_as_a_gesture_and_cancelling_does_not() {
        // A download behind a sign-in: typing took longer than the click's 5 seconds.
        let asked = sign_in("https://a.example/file.zip", None, "");
        let now = std::time::Instant::now;
        asked.cancel();
        assert!(!lock(&asked.gesture).allow(now()));
        asked.accept("ada", "s3cret");
        assert!(lock(&asked.gesture).allow(now()));
    }
}

wrap_task! {
    struct ExitFullscreen {
        shared: Arc<Shared>,
    }

    impl Task {
        fn execute(&self) {
            if let Some(host) = lock(&self.shared.browser).as_ref().and_then(|b| b.host()) {
                // The view keeps its size: the page is drawn in its card either way.
                host.exit_fullscreen(0);
            }
        }
    }
}

// ---------------------------------------------------------------- Windows of Chromium's own UI

/// The client of a window Chromium opens by itself, such as its settings after "Settings" in a
/// notification. Trust: none stays open; it would have none of our rules.
pub(crate) fn unwanted_window_client() -> Client {
    UnwantedWindow::new()
}

wrap_client! {
    struct UnwantedWindow;

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(CloseAtOnce::new())
        }
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(LoadNothing::new())
        }
    }
}

wrap_life_span_handler! {
    struct CloseAtOnce;

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            eprintln!("webview: a window of Chromium closed");
            if let Some(host) = browser.and_then(|b| b.host()) {
                host.close_browser(1);
            }
        }
    }
}

wrap_request_handler! {
    struct LoadNothing;

    impl RequestHandler {
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            1
        }
    }
}

// ---------------------------------------------------------------- DevTools

wrap_client! {
    // The client of the DevTools window: it opens nothing itself.
    struct DevToolsClient;

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(NoPopups::new())
        }
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(NoNewTabs::new())
        }
    }
}

wrap_life_span_handler! {
    struct NoPopups;

    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            eprintln!("webview: DevTools popup refused: {}", address(text(target_url)));
            1
        }
    }
}

wrap_request_handler! {
    struct NoNewTabs;

    impl RequestHandler {
        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            shield::dev_tools_requests(request_initiator)
        }

        fn on_open_urlfrom_tab(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            target_url: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
        ) -> i32 {
            eprintln!("webview: DevTools link refused: {}", address(text(target_url)));
            1
        }
    }
}
