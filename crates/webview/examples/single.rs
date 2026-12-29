//! One web page in a plain GPUI window: `cargo run -p suvo-webview --example single [URL]`.
//!
//! Without a URL it serves `spikes/rust-ui/testpage/` on 127.0.0.1 and shows it (never an
//! external site). F12 opens DevTools. `--extension=<folder>` loads an unpacked
//! extension (absolute path, repeatable). Containers running as root: append `-- --no-sandbox`.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, Focusable as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, prelude::*,
    px, rgb, size,
};
use gpui_platform::application;
use suvo_webview::{Event, WebView};

/// Serves the files of `spikes/rust-ui/testpage/` on an ephemeral port of 127.0.0.1.
fn serve_test_page() -> String {
    let root = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spikes/rust-ui/testpage"
    ));
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1");
    let port = listener.local_addr().expect("local address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            if BufReader::new(&stream).read_line(&mut line).is_err() {
                continue;
            }
            let path = line.split_whitespace().nth(1).unwrap_or("/");
            let name = match path.trim_start_matches('/') {
                "" => "index.html",
                n => n,
            };
            // Only the two files of the test page; nothing else is readable.
            let body = ["index.html", "static.html"]
                .contains(&name)
                .then(|| std::fs::read(root.join(name)).ok())
                .flatten();
            let mut stream = stream;
            let _ = match body {
                Some(body) => write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .and_then(|_| stream.write_all(&body)),
                None => write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            };
        }
    });
    format!("http://127.0.0.1:{port}/")
}

struct Single {
    webview: Entity<WebView>,
}

impl Single {
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // F12 is reserved: the webview never forwards it, so it bubbles up to here.
        if event.keystroke.key == "f12" {
            self.webview.read(cx).page().open_dev_tools();
        }
    }
}

impl Render for Single {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p(px(10.))
            .bg(rgb(0x2b2648))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .size_full()
                    .rounded(px(10.))
                    .overflow_hidden()
                    .bg(rgb(0xffffff))
                    .child(self.webview.clone()),
            )
    }
}

fn main() {
    if let Some(code) = suvo_webview::run_subprocess() {
        std::process::exit(code);
    }
    let url = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .unwrap_or_else(serve_test_page);
    let extensions =
        std::env::args().filter_map(|a| a.strip_prefix("--extension=").map(Into::into));
    suvo_webview::set_extensions(extensions.collect());
    if let Err(error) = suvo_webview::initialize() {
        eprintln!("{error}");
        std::process::exit(1);
    }

    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let webview = cx.new(|cx| WebView::new(&url, None, window, cx));
            cx.subscribe(&webview, |_, event: &Event, _| {
                eprintln!("event: {event:?}");
                // One page only: popups are closed, never left running unseen.
                if let Event::Popup { popup, .. } = event {
                    popup.close();
                }
            })
            .detach();
            window.focus(&webview.focus_handle(cx), cx);
            cx.new(|_| Single { webview })
        })
        .detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
    suvo_webview::shutdown();
}
