//! CEF wiring: app/process handlers, the window with its two browser views,
//! the `browser://chrome/` scheme and the bridge transport (CefMessageRouter).

use crate::{bridge, keys, layout, scheme};
use cef::wrapper::message_router::{
    BrowserSideCallback, BrowserSideHandler, BrowserSideRouter, MessageRouterBrowserSide,
    MessageRouterBrowserSideHandlerCallbacks, MessageRouterConfig, MessageRouterRendererSide,
    MessageRouterRendererSideHandlerCallbacks, RendererSideRouter,
};
use cef::wrapper::stream_resource_handler::StreamResourceHandler;
use cef::*;
use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI32, AtomicUsize, Ordering},
    },
};

const SCHEME: &str = "browser";
const CHROME_HOST: &str = "chrome";
const CHROME_URL: &str = "browser://chrome/";
const WINDOW_WIDTH: i32 = 1280;
const WINDOW_HEIGHT: i32 = 800;

/// Browser id of the chrome view; -1 until it exists. Read on the UI and IO threads.
static CHROME_BROWSER_ID: AtomicI32 = AtomicI32::new(-1);
/// Open browsers of our client; the message loop quits when the last one closes.
static OPEN_BROWSERS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// The content view's browser (UI thread only), target of F12 / Ctrl+Shift+I.
    static CONTENT_BROWSER: RefCell<Option<Browser>> = const { RefCell::new(None) };
}

fn text(value: &CefStringUserfree) -> String {
    CefString::from(value).to_string()
}

fn is_chrome_browser(browser: Option<&Browser>) -> bool {
    browser.is_some_and(|b| b.identifier() == CHROME_BROWSER_ID.load(Ordering::SeqCst))
}

fn open_devtools() {
    CONTENT_BROWSER.with_borrow(|browser| {
        if let Some(host) = browser.as_ref().and_then(|b| b.host()) {
            // Window info is ignored for browsers in a BrowserView; the DevTools
            // browser's style comes from `delegate_for_popup_browser_view`.
            host.show_dev_tools(Some(&WindowInfo::default()), None, None, None);
        }
    });
}

/// Creates the CEF app. It is used in every process type (browser, renderer, ...).
pub fn new_app(content_url: String, ui_dir: PathBuf) -> App {
    BrowserApp::new(
        content_url,
        ui_dir,
        RendererSideRouter::new(MessageRouterConfig::default()),
    )
}

wrap_app! {
    struct BrowserApp {
        content_url: String,
        ui_dir: PathBuf,
        renderer_router: Arc<RendererSideRouter>,
    }

    impl App {
        fn on_register_custom_schemes(&self, registrar: Option<&mut SchemeRegistrar>) {
            // Standard + secure + CORS-enabled (docs/contracts/bridge.md, Trust):
            // the built bundle loads module scripts, which need CORS.
            let options = SchemeOptions::STANDARD.get_raw()
                | SchemeOptions::SECURE.get_raw()
                | SchemeOptions::CORS_ENABLED.get_raw();
            if let Some(registrar) = registrar {
                registrar.add_custom_scheme(Some(&CefString::from(SCHEME)), options as i32);
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(AppBrowserProcessHandler::new(
                self.content_url.clone(),
                self.ui_dir.clone(),
            ))
        }

        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(AppRenderProcessHandler::new(self.renderer_router.clone()))
        }
    }
}

wrap_browser_process_handler! {
    struct AppBrowserProcessHandler {
        content_url: String,
        ui_dir: PathBuf,
    }

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            let mut factory = ChromeSchemeFactory::new(self.ui_dir.clone());
            register_scheme_handler_factory(
                Some(&CefString::from(SCHEME)),
                Some(&CefString::from(CHROME_HOST)),
                Some(&mut factory),
            );

            let router = BrowserSideRouter::new(MessageRouterConfig::default());
            router.add_handler(Arc::new(BridgeHandler), true);
            let mut client = AppClient::new(router);
            let settings = BrowserSettings::default();

            let mut chrome_delegate = AppBrowserViewDelegate::new(true);
            let chrome = browser_view_create(
                Some(&mut client),
                Some(&CefString::from(CHROME_URL)),
                Some(&settings),
                None,
                None,
                Some(&mut chrome_delegate),
            );
            let mut content_delegate = AppBrowserViewDelegate::new(false);
            let content = browser_view_create(
                Some(&mut client),
                Some(&CefString::from(self.content_url.as_str())),
                Some(&settings),
                None,
                None,
                Some(&mut content_delegate),
            );

            let mut window = MainWindowDelegate::new(
                RefCell::new(chrome),
                RefCell::new(content),
                RefCell::new(None),
            );
            window_create_top_level(Some(&mut window));
        }
    }
}

wrap_browser_view_delegate! {
    struct AppBrowserViewDelegate {
        is_chrome: bool,
    }

    impl ViewDelegate {}

    impl BrowserViewDelegate {
        fn on_browser_created(
            &self,
            _browser_view: Option<&mut BrowserView>,
            browser: Option<&mut Browser>,
        ) {
            let Some(browser) = browser else { return };
            if self.is_chrome {
                CHROME_BROWSER_ID.store(browser.identifier(), Ordering::SeqCst);
            } else {
                let browser = browser.clone();
                CONTENT_BROWSER.with_borrow_mut(|slot| *slot = Some(browser));
            }
        }

        fn on_browser_destroyed(
            &self,
            _browser_view: Option<&mut BrowserView>,
            _browser: Option<&mut Browser>,
        ) {
            if !self.is_chrome {
                CONTENT_BROWSER.with_borrow_mut(|slot| *slot = None);
            }
        }

        fn delegate_for_popup_browser_view(
            &self,
            _browser_view: Option<&mut BrowserView>,
            _settings: Option<&BrowserSettings>,
            _client: Option<&mut Client>,
            _is_devtools: i32,
        ) -> Option<BrowserViewDelegate> {
            // Without a delegate, popups (DevTools included) get the default Chrome
            // style, which segfaults in ChromeBrowserWidget::Init next to our Alloy views.
            Some(PopupBrowserViewDelegate::new())
        }

        fn on_popup_browser_view_created(
            &self,
            _browser_view: Option<&mut BrowserView>,
            popup_browser_view: Option<&mut BrowserView>,
            is_devtools: i32,
        ) -> i32 {
            // DevTools and popups get their own top-level window. CEF 158 always
            // creates DevTools as a Chrome-style browser, which needs a Chrome-style
            // window (an Alloy window segfaults in ChromeBrowserWidget::Init).
            let style = if is_devtools == 1 { RuntimeStyle::CHROME } else { RuntimeStyle::ALLOY };
            let mut delegate =
                PopupWindowDelegate::new(RefCell::new(popup_browser_view.cloned()), style);
            window_create_top_level(Some(&mut delegate));
            1
        }

        fn browser_runtime_style(&self) -> RuntimeStyle {
            // Alloy: no Chrome toolbar/UI inside our views; we draw the chrome ourselves.
            RuntimeStyle::ALLOY
        }
    }
}

wrap_browser_view_delegate! {
    struct PopupBrowserViewDelegate {}

    impl ViewDelegate {}

    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }
    }
}

wrap_window_delegate! {
    struct MainWindowDelegate {
        chrome: RefCell<Option<BrowserView>>,
        content: RefCell<Option<BrowserView>>,
        overlay: RefCell<Option<OverlayController>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: WINDOW_WIDTH, height: WINDOW_HEIGHT }
        }

        fn on_layout_changed(&self, _view: Option<&mut View>, new_bounds: Option<&Rect>) {
            if let (Some(bounds), Some(overlay)) = (new_bounds, self.overlay.borrow().as_ref()) {
                let (x, y, width, height) = layout::content_rect(bounds.width, bounds.height);
                overlay.set_bounds(Some(&Rect { x, y, width, height }));
            }
        }
    }

    impl PanelDelegate {}

    impl WindowDelegate {
        fn on_window_created(&self, window: Option<&mut Window>) {
            let Some(window) = window else { return };
            window.set_title(Some(&CefString::from("Browser (spike)")));
            // The chrome view fills the window (default fill layout) ...
            if let Some(chrome) = self.chrome.borrow().as_ref() {
                window.add_child_view(Some(&mut View::from(chrome)));
            }
            // ... and the content view floats above it as an overlay with absolute bounds.
            if let Some(content) = self.content.borrow().as_ref() {
                let overlay =
                    window.add_overlay_view(Some(&mut View::from(content)), DockingMode::CUSTOM, 1);
                if let Some(overlay) = overlay.as_ref() {
                    let (x, y, width, height) = layout::content_rect(WINDOW_WIDTH, WINDOW_HEIGHT);
                    overlay.set_bounds(Some(&Rect { x, y, width, height }));
                    overlay.set_visible(1);
                }
                *self.overlay.borrow_mut() = overlay;
            }
            window.show();
        }

        fn on_window_destroyed(&self, _window: Option<&mut Window>) {
            *self.overlay.borrow_mut() = None;
            *self.content.borrow_mut() = None;
            *self.chrome.borrow_mut() = None;
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            let views = [self.content.borrow().clone(), self.chrome.borrow().clone()];
            let mut can_close = 1;
            for view in views.iter().flatten() {
                if let Some(host) = view.browser().and_then(|b| b.host()) {
                    can_close &= host.try_close_browser();
                }
            }
            can_close
        }

        fn initial_bounds(&self, _window: Option<&mut Window>) -> Rect {
            Rect { x: 0, y: 0, width: WINDOW_WIDTH, height: WINDOW_HEIGHT }
        }

        fn window_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }
    }
}

wrap_window_delegate! {
    struct PopupWindowDelegate {
        view: RefCell<Option<BrowserView>>,
        style: RuntimeStyle,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 1000, height: 700 }
        }
    }

    impl PanelDelegate {}

    impl WindowDelegate {
        fn on_window_created(&self, window: Option<&mut Window>) {
            let Some(window) = window else { return };
            if let Some(view) = self.view.borrow().as_ref() {
                window.add_child_view(Some(&mut View::from(view)));
            }
            window.show();
        }

        fn on_window_destroyed(&self, _window: Option<&mut Window>) {
            *self.view.borrow_mut() = None;
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            self.view
                .borrow()
                .as_ref()
                .and_then(|view| view.browser())
                .and_then(|browser| browser.host())
                .map_or(1, |host| host.try_close_browser())
        }

        fn window_runtime_style(&self) -> RuntimeStyle {
            self.style
        }
    }
}

wrap_client! {
    struct AppClient {
        router: Arc<BrowserSideRouter>,
    }

    impl Client {
        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(AppKeyboardHandler::new())
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(AppLifeSpanHandler::new(self.router.clone()))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(AppLoadHandler::new())
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(AppRequestHandler::new(self.router.clone()))
        }

        fn on_process_message_received(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> i32 {
            self.router.on_process_message_received(
                browser.cloned(),
                frame.cloned(),
                source_process,
                message.cloned(),
            ) as i32
        }
    }
}

wrap_keyboard_handler! {
    struct AppKeyboardHandler;

    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: Option<&mut sys::XEvent>,
            _is_keyboard_shortcut: Option<&mut i32>,
        ) -> i32 {
            let Some(event) = event else { return 0 };
            if event.type_ == KeyEventType::RAWKEYDOWN
                && keys::is_devtools_shortcut(event.windows_key_code, event.modifiers)
            {
                open_devtools();
                return 1;
            }
            0
        }
    }
}

wrap_life_span_handler! {
    struct AppLifeSpanHandler {
        router: Arc<BrowserSideRouter>,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, _browser: Option<&mut Browser>) {
            OPEN_BROWSERS.fetch_add(1, Ordering::SeqCst);
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            self.router.on_before_close(browser.cloned());
            if OPEN_BROWSERS.fetch_sub(1, Ordering::SeqCst) == 1 {
                quit_message_loop();
            }
        }
    }
}

wrap_load_handler! {
    struct AppLoadHandler;

    impl LoadHandler {
        fn on_load_end(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _http_status_code: i32,
        ) {
            let Some(frame) = frame else { return };
            if is_chrome_browser(browser.as_deref()) && frame.is_main() == 1 {
                frame.execute_java_script(
                    Some(&CefString::from(bridge::SPIKE_BOOTSTRAP_JS)),
                    Some(&CefString::from(CHROME_URL)),
                    0,
                );
            }
        }
    }
}

wrap_request_handler! {
    struct AppRequestHandler {
        router: Arc<BrowserSideRouter>,
    }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let url = request.map(|r| text(&r.url())).unwrap_or_default();
            if !bridge::allow_navigation(is_chrome_browser(browser.as_deref()), &url) {
                eprintln!("navigation blocked: {url}");
                return 1;
            }
            self.router.on_before_browse(browser.cloned(), frame.cloned());
            0
        }

        fn on_render_process_terminated(
            &self,
            browser: Option<&mut Browser>,
            _status: TerminationStatus,
            _error_code: i32,
            _error_string: Option<&CefString>,
        ) {
            self.router.on_render_process_terminated(browser.cloned());
        }
    }
}

wrap_scheme_handler_factory! {
    struct ChromeSchemeFactory {
        root: PathBuf,
    }

    impl SchemeHandlerFactory {
        fn create(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _scheme_name: Option<&CefString>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let url = request.map(|r| text(&r.url())).unwrap_or_default();
            // Only the chrome view may read the bundle; web pages get a 404.
            let file = is_chrome_browser(browser.as_deref())
                .then(|| scheme::resolve(&self.root, &url))
                .flatten();
            let stream = file.as_ref().and_then(|path| {
                stream_reader_create_for_file(Some(&CefString::from(path.to_string_lossy().as_ref())))
            });
            match (file, stream) {
                (Some(path), Some(stream)) => Some(StreamResourceHandler::new_with_stream(
                    scheme::mime_type(&path).to_string(),
                    stream,
                )),
                _ => {
                    eprintln!("browser scheme: 404 for {url}");
                    Some(StreamResourceHandler::new(
                        404,
                        "Not Found".to_string(),
                        "text/plain".to_string(),
                        None,
                        None,
                    ))
                }
            }
        }
    }
}

/// Answers `cefQuery` calls. Trust: only the chrome view's main frame on
/// `browser://chrome` may talk to the app; everything else is dropped and logged.
struct BridgeHandler;

impl BrowserSideHandler for BridgeHandler {
    fn on_query_str(
        &self,
        browser: Option<Browser>,
        frame: Option<Frame>,
        _query_id: i64,
        request: &str,
        _persistent: bool,
        callback: Arc<Mutex<dyn BrowserSideCallback>>,
    ) -> bool {
        let Ok(callback) = callback.lock() else {
            return false;
        };
        let trusted = is_chrome_browser(browser.as_ref())
            && frame
                .as_ref()
                .is_some_and(|f| f.is_main() == 1 && bridge::is_chrome_url(&text(&f.url())));
        if !trusted {
            eprintln!("bridge: dropped message from an untrusted frame");
            callback.failure(403, "untrusted sender");
            return true;
        }
        match bridge::handle(request) {
            Ok(reply) => {
                eprintln!("bridge: {request} -> {} bytes of state", reply.len());
                callback.success_str(&reply);
            }
            Err(error) => {
                eprintln!("bridge: {error}");
                callback.failure(400, &error);
            }
        }
        true
    }
}

wrap_render_process_handler! {
    struct AppRenderProcessHandler {
        router: Arc<RendererSideRouter>,
    }

    impl RenderProcessHandler {
        fn on_context_created(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            context: Option<&mut V8Context>,
        ) {
            // `cefQuery` exists only in chrome-origin frames, never in web pages.
            let is_chrome = frame.as_ref().is_some_and(|f| bridge::is_chrome_url(&text(&f.url())));
            if is_chrome {
                self.router
                    .on_context_created(browser.cloned(), frame.cloned(), context.cloned());
            }
        }

        fn on_context_released(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            context: Option<&mut V8Context>,
        ) {
            self.router
                .on_context_released(browser.cloned(), frame.cloned(), context.cloned());
        }

        fn on_process_message_received(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> i32 {
            self.router.on_process_message_received(
                browser.cloned(),
                frame.cloned(),
                Some(source_process),
                message.cloned(),
            ) as i32
        }
    }
}
