//! Throwaway spike helper for issue #25: CEF off-screen rendering (mode B) that any Rust UI
//! toolkit can consume. CEF runs its own UI thread (`multi_threaded_message_loop`, Linux and
//! Windows only; macOS would need `external_message_pump` + `do_message_loop_work` from the
//! toolkit's main loop). Frames arrive in `on_paint` as BGRA; we convert to RGBA once and hand
//! the latest frame to the toolkit through a mutex. Input is forwarded with the
//! `BrowserHost::send_*` calls, which CEF re-posts to its UI thread when called from elsewhere.

use cef::{rc::Rc as _, *};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub use cef::MouseButtonType;

/// Latest frame, RGBA8, premultiplied (CEF paints opaque pages, so alpha is 255).
#[derive(Default, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
    pub generation: u64,
}

struct SendBrowser(Browser);
// SAFETY (spike): CEF ref-counted objects are thread-safe; host input calls re-post to the UI thread.
unsafe impl Send for SendBrowser {}
unsafe impl Sync for SendBrowser {}

pub struct Shared {
    frame: Mutex<Frame>,
    size: Mutex<(i32, i32)>,
    scale: Mutex<f32>,
    browser: Mutex<Option<SendBrowser>>,
    paints: AtomicU64,
    paint_nanos: AtomicU64,
    wake: Mutex<Option<Box<dyn Fn() + Send>>>,
}

#[derive(Clone)]
pub struct Osr(Arc<Shared>);

/// Must be the first call in `main`. Returns `Some(code)` in CEF subprocesses: exit with it.
pub fn run_subprocess_if_needed() -> Option<i32> {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = args::Args::new();
    let cmd = args.as_cmd_line().expect("command line");
    let is_browser = cmd.has_switch(Some(&CefString::from("type"))) != 1;
    let mut app = SpikeAppBuilder::new(SpikeApp);
    let ret = execute_process(Some(args.as_main_args()), Some(&mut app), std::ptr::null_mut());
    if is_browser {
        assert_eq!(ret, -1);
        None
    } else {
        Some(ret)
    }
}

fn cef_dir() -> PathBuf {
    let base = std::env::var("CEF_PATH").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(std::env::var("HOME").unwrap()).join(".cache/cef")
    });
    base.join("158.0.7/cef_linux_x86_64")
}

/// Initialize CEF in the browser process with its own UI thread.
pub fn init() {
    let args = args::Args::new();
    let dir = cef_dir();
    let cache = std::env::temp_dir().join(format!("cef-spike-{}", std::process::id()));
    let settings = Settings {
        no_sandbox: 1,
        windowless_rendering_enabled: 1,
        multi_threaded_message_loop: 1,
        resources_dir_path: CefString::from(dir.to_str().unwrap()),
        locales_dir_path: CefString::from(dir.join("locales").to_str().unwrap()),
        root_cache_path: CefString::from(cache.to_str().unwrap()),
        log_severity: LogSeverity::WARNING,
        ..Default::default()
    };
    let mut app = SpikeAppBuilder::new(SpikeApp);
    assert_eq!(
        initialize(Some(args.as_main_args()), Some(&settings), Some(&mut app), std::ptr::null_mut()),
        1,
        "cef initialize failed"
    );
}

pub fn shutdown() {
    cef::shutdown();
}

impl Osr {
    /// Create an off-screen browser of `width`x`height` logical pixels.
    pub fn create(url: &str, width: i32, height: i32, scale: f32) -> Osr {
        let shared = Arc::new(Shared {
            frame: Mutex::new(Frame::default()),
            size: Mutex::new((width.max(1), height.max(1))),
            scale: Mutex::new(scale),
            browser: Mutex::new(None),
            paints: AtomicU64::new(0),
            paint_nanos: AtomicU64::new(0),
            wake: Mutex::new(None),
        });
        let window_info = WindowInfo { windowless_rendering_enabled: 1, ..Default::default() };
        let browser_settings = BrowserSettings { windowless_frame_rate: 60, ..Default::default() };
        let mut client = SpikeClientBuilder::new(shared.clone());
        let ok = browser_host_create_browser(
            Some(&window_info),
            Some(&mut client),
            Some(&CefString::from(url)),
            Some(&browser_settings),
            None,
            None,
        );
        assert_eq!(ok, 1, "create_browser failed");
        Osr(shared)
    }

    /// Called (from the CEF UI thread) after each new frame.
    pub fn set_wake(&self, f: impl Fn() + Send + 'static) {
        *self.0.wake.lock().unwrap() = Some(Box::new(f));
    }

    pub fn frame(&self) -> Frame {
        self.0.frame.lock().unwrap().clone()
    }

    /// Number of `on_paint` calls so far and total nanoseconds spent copying in them.
    pub fn paint_stats(&self) -> (u64, u64) {
        (self.0.paints.load(Ordering::Relaxed), self.0.paint_nanos.load(Ordering::Relaxed))
    }

    fn host(&self) -> Option<BrowserHost> {
        self.0.browser.lock().unwrap().as_ref().and_then(|b| b.0.host())
    }

    pub fn ready(&self) -> bool {
        self.0.browser.lock().unwrap().is_some()
    }

    pub fn resize(&self, width: i32, height: i32) {
        let new = (width.max(1), height.max(1));
        let mut size = self.0.size.lock().unwrap();
        if *size != new {
            *size = new;
            drop(size);
            if let Some(h) = self.host() {
                h.was_resized();
            }
        }
    }

    pub fn focus(&self, on: bool) {
        if let Some(h) = self.host() {
            h.set_focus(on as _);
        }
    }

    pub fn mouse_move(&self, x: i32, y: i32, modifiers: u32) {
        if let Some(h) = self.host() {
            h.send_mouse_move_event(Some(&MouseEvent { x, y, modifiers }), 0);
        }
    }

    pub fn mouse_click(&self, x: i32, y: i32, button: MouseButtonType, up: bool, modifiers: u32) {
        if let Some(h) = self.host() {
            h.send_mouse_click_event(Some(&MouseEvent { x, y, modifiers }), button, up as _, 1);
        }
    }

    pub fn wheel(&self, x: i32, y: i32, dx: i32, dy: i32) {
        if let Some(h) = self.host() {
            h.send_mouse_wheel_event(Some(&MouseEvent { x, y, modifiers: 0 }), dx, dy);
        }
    }

    /// Raw key down/up with a Windows virtual key code (VK_BACK=0x08, VK_RETURN=0x0D, ...).
    pub fn key(&self, vk: i32, down: bool, modifiers: u32) {
        if let Some(h) = self.host() {
            let ev = KeyEvent {
                size: std::mem::size_of::<sys::cef_key_event_t>(),
                type_: if down { KeyEventType::RAWKEYDOWN } else { KeyEventType::KEYUP },
                modifiers,
                windows_key_code: vk,
                ..Default::default()
            };
            h.send_key_event(Some(&ev));
        }
    }

    /// Text input: a CHAR event per UTF-16 unit (what `on_key_event` would send after RAWKEYDOWN).
    pub fn text(&self, s: &str) {
        if let Some(h) = self.host() {
            for unit in s.encode_utf16() {
                let ev = KeyEvent {
                    size: std::mem::size_of::<sys::cef_key_event_t>(),
                    type_: KeyEventType::CHAR,
                    windows_key_code: unit as i32,
                    character: unit,
                    unmodified_character: unit,
                    ..Default::default()
                };
                h.send_key_event(Some(&ev));
            }
        }
    }
}

pub const MOD_SHIFT: u32 = 2;
pub const MOD_CTRL: u32 = 4;
pub const MOD_ALT: u32 = 8;

/// CPU seconds (user+system) used so far by `pid` and all live descendants.
pub fn tree_cpu_secs(pid: u32) -> f64 {
    let mut pids = vec![pid];
    let mut i = 0;
    let mut ticks = 0u64;
    while i < pids.len() {
        let p = pids[i];
        if let Ok(children) = std::fs::read_to_string(format!("/proc/{p}/task/{p}/children")) {
            pids.extend(children.split_whitespace().filter_map(|c| c.parse::<u32>().ok()));
        }
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{p}/stat")) {
            let rest = &stat[stat.rfind(')').map(|i| i + 2).unwrap_or(0)..];
            let f: Vec<&str> = rest.split_whitespace().collect();
            ticks += f.get(11).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            ticks += f.get(12).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        }
        i += 1;
    }
    ticks as f64 / 100.0
}

/// Process-tree memory: (sum of RSS, sum of PSS) in MiB for `pid` and all descendants.
pub fn tree_memory_mib(pid: u32) -> (f64, f64) {
    let mut pids = vec![pid];
    let mut i = 0;
    while i < pids.len() {
        let p = pids[i];
        if let Ok(children) =
            std::fs::read_to_string(format!("/proc/{p}/task/{p}/children"))
        {
            pids.extend(children.split_whitespace().filter_map(|c| c.parse::<u32>().ok()));
        }
        i += 1;
    }
    let (mut rss, mut pss) = (0u64, 0u64);
    for p in pids {
        if let Ok(s) = std::fs::read_to_string(format!("/proc/{p}/smaps_rollup")) {
            for line in s.lines() {
                let mut it = line.split_whitespace();
                match (it.next(), it.next()) {
                    (Some("Rss:"), Some(v)) => rss += v.parse::<u64>().unwrap_or(0),
                    (Some("Pss:"), Some(v)) => pss += v.parse::<u64>().unwrap_or(0),
                    _ => {}
                }
            }
        }
    }
    (rss as f64 / 1024.0, pss as f64 / 1024.0)
}

/// Spawns a thread that prints one stats line per second to stderr:
/// CEF paints/s, mean copy time, toolkit frames/s (from `ui_frames`), memory.
pub fn spawn_stats(osr: Osr, ui_frames: Arc<AtomicU64>, ui_frame_nanos: Arc<AtomicU64>) {
    std::thread::spawn(move || {
        let start = Instant::now();
        let (mut lp, mut ln) = (0, 0);
        let (mut lf, mut lfn) = (0, 0);
        let mut lcpu = tree_cpu_secs(std::process::id());
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let (p, n) = osr.paint_stats();
            let f = ui_frames.load(Ordering::Relaxed);
            let fnn = ui_frame_nanos.load(Ordering::Relaxed);
            let (rss, pss) = tree_memory_mib(std::process::id());
            let main_rss = std::fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS:")).map(|l| l.split_whitespace().nth(1).unwrap_or("0").parse::<f64>().unwrap_or(0.0) / 1024.0))
                .unwrap_or(0.0);
            let cpu = tree_cpu_secs(std::process::id());
            let dp = p - lp;
            let df = f - lf;
            eprintln!(
                "STATS t={:.0}s cef_paints/s={} copy_ms={:.2} web_frames_shown/s={} ui_frame_ms={:.2} tree_rss_mib={:.0} tree_pss_mib={:.0} main_rss_mib={:.0} tree_cpu_pct={:.0}",
                start.elapsed().as_secs_f64(),
                dp,
                if dp > 0 { (n - ln) as f64 / dp as f64 / 1e6 } else { 0.0 },
                df,
                if df > 0 { (fnn - lfn) as f64 / df as f64 / 1e6 } else { 0.0 },
                rss,
                pss,
                main_rss,
                (cpu - lcpu) * 100.0
            );
            lcpu = cpu;
            (lp, ln, lf, lfn) = (p, n, f, fnn);
        }
    });
}

// ---------------------------------------------------------------- CEF handlers

#[derive(Clone)]
struct SpikeApp;

wrap_app! {
    struct SpikeAppBuilder {
        app: SpikeApp,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefStringUtf16>,
            command_line: Option<&mut CommandLine>,
        ) {
            let Some(cl) = command_line else { return };
            // Container: no GPU, no sandbox. Software compositing still gives OSR frames.
            for s in ["disable-gpu", "disable-gpu-compositing", "no-sandbox", "disable-dev-shm-usage", "noerrdialogs"] {
                cl.append_switch(Some(&s.into()));
            }
        }
    }
}

wrap_client! {
    struct SpikeClientBuilder {
        shared: Arc<Shared>,
    }

    impl Client {
        fn render_handler(&self) -> Option<RenderHandler> {
            Some(SpikeRenderHandler::new(self.shared.clone()))
        }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(SpikeLifeSpan::new(self.shared.clone()))
        }
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(SpikeDisplay::new(self.shared.clone()))
        }
    }
}

wrap_life_span_handler! {
    struct SpikeLifeSpan {
        shared: Arc<Shared>,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(b) = browser {
                *self.shared.browser.lock().unwrap() = Some(SendBrowser(b.clone()));
                if let Some(h) = b.host() {
                    h.set_focus(1);
                }
                eprintln!("CEF browser created");
            }
        }
    }
}

wrap_display_handler! {
    struct SpikeDisplay {
        shared: Arc<Shared>,
    }

    impl DisplayHandler {
        fn on_console_message(
            &self,
            _browser: Option<&mut Browser>,
            _level: LogSeverity,
            message: Option<&CefString>,
            _source: Option<&CefString>,
            _line: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            if let Some(m) = message {
                eprintln!("CONSOLE {}", m);
            }
            1
        }
    }
}

wrap_render_handler! {
    struct SpikeRenderHandler {
        shared: Arc<Shared>,
    }

    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(rect) = rect {
                let (w, h) = *self.shared.size.lock().unwrap();
                rect.x = 0;
                rect.y = 0;
                rect.width = w;
                rect.height = h;
            }
        }

        fn screen_info(
            &self,
            _browser: Option<&mut Browser>,
            screen_info: Option<&mut ScreenInfo>,
        ) -> ::std::os::raw::c_int {
            if let Some(si) = screen_info {
                si.device_scale_factor = *self.shared.scale.lock().unwrap();
                return 1;
            }
            0
        }

        fn on_paint(
            &self,
            _browser: Option<&mut Browser>,
            type_: PaintElementType,
            _dirty_rects: Option<&[Rect]>,
            buffer: *const u8,
            width: ::std::os::raw::c_int,
            height: ::std::os::raw::c_int,
        ) {
            if type_ != PaintElementType::default() || buffer.is_null() || width <= 0 || height <= 0 {
                return;
            }
            let t = Instant::now();
            let len = (width * height * 4) as usize;
            // SAFETY: CEF guarantees `buffer` holds width*height BGRA pixels during the call.
            let src = unsafe { std::slice::from_raw_parts(buffer, len) };
            let mut rgba = vec![0u8; len];
            for (d, s) in rgba.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }
            {
                let mut f = self.shared.frame.lock().unwrap();
                f.width = width as u32;
                f.height = height as u32;
                f.rgba = Arc::new(rgba);
                f.generation += 1;
            }
            self.shared.paints.fetch_add(1, Ordering::Relaxed);
            self.shared.paint_nanos.fetch_add(t.elapsed().as_nanos() as u64, Ordering::Relaxed);
            if let Some(w) = self.shared.wake.lock().unwrap().as_ref() {
                w();
            }
        }
    }
}
