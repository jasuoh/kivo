//! Throwaway spike (issue #25): Slint chrome + CEF off-screen rendering in a rounded card.
use cef_osr::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MouseButtonType, Osr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

slint::slint! {
    import { LineEdit } from "std-widgets.slint";

    export component Main inherits Window {
        title: "spike-slint";
        preferred-width: 1280px;
        preferred-height: 800px;
        background: #2b2648;
        in property <image> web;
        in-out property <bool> bar-open: false;
        out property <length> card-w: self.width - 220px - 20px;
        out property <length> card-h: self.height - 20px;
        callback web-move(length, length);
        callback web-button(length, length, bool);
        callback web-scroll(length, length, length);
        callback key(string, bool, bool, bool, bool) -> bool;
        callback bar-submit(string);

        public function focus-page() { keys.focus(); }

        keys := FocusScope {
            key-pressed(e) => {
                if (e.modifiers.control && e.text == "l") {
                    root.bar-open = true;
                    bar.text = "";
                    bar.focus();
                    debug("CHROME shortcut Ctrl+L caught by slint");
                    return accept;
                }
                root.key(e.text, true, e.modifiers.control, e.modifiers.shift, e.modifiers.alt) ? accept : reject
            }
            key-released(e) => {
                root.key(e.text, false, e.modifiers.control, e.modifiers.shift, e.modifiers.alt) ? accept : reject
            }

            VerticalLayout {
                x: 12px; y: 12px; width: 196px; height: 200px;
                spacing: 6px;
                alignment: start;
                Text { text: "Personal"; color: #c8beff; font-size: 12px; }
                for t[i] in ["Spike test page", "Rust", "Docs", "Example"]: Rectangle {
                    height: 34px;
                    border-radius: 8px;
                    background: i == 0 ? #ffffff24 : transparent;
                    Text { x: 12px; text: t; color: white; font-size: 14px; }
                }
            }

            card := Rectangle {
                x: 230px; y: 10px; width: root.card-w; height: root.card-h;
                border-radius: 10px;
                clip: true;
                background: white;
                drop-shadow-blur: 16px;
                drop-shadow-color: #00000066;
                drop-shadow-offset-y: 4px;
                Image { width: parent.width; height: parent.height; source: root.web; image-fit: fill; }
                TouchArea {
                    moved => { root.web-move(self.mouse-x, self.mouse-y); }
                    pointer-event(e) => {
                        if (e.kind == PointerEventKind.down) { keys.focus(); root.web-button(self.mouse-x, self.mouse-y, false); }
                        if (e.kind == PointerEventKind.up) { root.web-button(self.mouse-x, self.mouse-y, true); }
                        if (e.kind == PointerEventKind.move) { root.web-move(self.mouse-x, self.mouse-y); }
                    }
                    scroll-event(e) => { root.web-scroll(self.mouse-x, self.mouse-y, e.delta-y); accept }
                }
            }

            if root.bar-open: Rectangle {
                x: 230px + (root.card-w - 560px) / 2; y: 130px; width: 560px; height: 64px;
                border-radius: 14px;
                background: #1e1c2deb;
                drop-shadow-blur: 30px;
                drop-shadow-color: #00000080;
                drop-shadow-offset-y: 8px;
            }
            bar := LineEdit {
                visible: root.bar-open;
                x: 230px + (root.card-w - 560px) / 2 + 10px; y: 140px; width: 540px; height: 44px;
                placeholder-text: "Search or enter URL";
                font-size: 18px;
                accepted(t) => { root.bar-submit(t); root.bar-open = false; keys.focus(); }
                key-pressed(e) => {
                    if (e.text == Key.Escape) { root.bar-open = false; keys.focus(); return accept; }
                    reject
                }
            }
        }
    }
}

fn vk(text: &str) -> Option<i32> {
    use slint::platform::Key;
    let c = text.chars().next()?;
    let k = |key: Key| char::from(key) == c;
    Some(if k(Key::Backspace) {
        0x08
    } else if k(Key::Tab) {
        0x09
    } else if k(Key::Return) {
        0x0D
    } else if k(Key::Escape) {
        0x1B
    } else if k(Key::PageUp) {
        0x21
    } else if k(Key::PageDown) {
        0x22
    } else if k(Key::End) {
        0x23
    } else if k(Key::Home) {
        0x24
    } else if k(Key::LeftArrow) {
        0x25
    } else if k(Key::UpArrow) {
        0x26
    } else if k(Key::RightArrow) {
        0x27
    } else if k(Key::DownArrow) {
        0x28
    } else if k(Key::Delete) {
        0x2E
    } else if c == ' ' {
        0x20
    } else if c.is_ascii_alphanumeric() && text.len() == 1 {
        c.to_ascii_uppercase() as i32
    } else {
        return None;
    })
}

fn main() -> Result<(), slint::PlatformError> {
    if let Some(code) = cef_osr::run_subprocess_if_needed() {
        std::process::exit(code);
    }
    cef_osr::init();
    let url = std::env::var("SPIKE_URL").unwrap_or_else(|_| "http://127.0.0.1:8765/".into());
    let osr = Osr::create(&url, 1040, 780, 1.0);
    let frames = Arc::new(AtomicU64::new(0));
    let frame_nanos = Arc::new(AtomicU64::new(0));
    cef_osr::spawn_stats(osr.clone(), frames.clone(), frame_nanos.clone());

    let ui = Main::new()?;
    ui.invoke_focus_page();

    // New CEF frame -> hop onto Slint's event loop (at most one hop in flight).
    let pending = Arc::new(AtomicBool::new(false));
    {
        let weak = ui.as_weak();
        let osr2 = osr.clone();
        let pending = pending.clone();
        let last = std::sync::Mutex::new(Instant::now());
        let frames = frames.clone();
        let frame_nanos = frame_nanos.clone();
        let last = Arc::new(last);
        osr.set_wake(move || {
            if pending.swap(true, Ordering::AcqRel) {
                return;
            }
            let weak = weak.clone();
            let osr = osr2.clone();
            let pending = pending.clone();
            let (frames, frame_nanos, last) = (frames.clone(), frame_nanos.clone(), last.clone());
            let _ = slint::invoke_from_event_loop(move || {
                pending.store(false, Ordering::Release);
                let f = osr.frame();
                let Some(ui) = weak.upgrade() else { return };
                let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&f.rgba, f.width, f.height);
                ui.set_web(slint::Image::from_rgba8(buf));
                let now = Instant::now();
                let mut l = last.lock().unwrap();
                frames.fetch_add(1, Ordering::Relaxed);
                frame_nanos.fetch_add((now - *l).as_nanos() as u64, Ordering::Relaxed);
                *l = now;
            });
        });
    }

    let o = osr.clone();
    ui.on_web_move(move |x, y| o.mouse_move(x as i32, y as i32, 0));
    let o = osr.clone();
    ui.on_web_button(move |x, y, up| {
        o.focus(true);
        o.mouse_click(x as i32, y as i32, MouseButtonType::LEFT, up, 0)
    });
    let o = osr.clone();
    ui.on_web_scroll(move |x, y, dy| o.wheel(x as i32, y as i32, 0, dy as i32));
    let o = osr.clone();
    ui.on_key(move |text, down, ctrl, shift, alt| {
        let m = (if ctrl { MOD_CTRL } else { 0 }) | (if shift { MOD_SHIFT } else { 0 }) | (if alt { MOD_ALT } else { 0 });
        if let Some(code) = vk(&text) {
            o.key(code, down, m);
        }
        let printable = !text.is_empty() && !text.chars().any(|c| c.is_control() || ('\u{f700}'..='\u{f8ff}').contains(&c));
        if down && !ctrl && printable {
            o.text(&text);
        }
        true
    });
    ui.on_bar_submit(|t| eprintln!("CHROME command bar submitted: {t}"));
    let o = osr.clone();
    let weak = ui.as_weak();
    // Keep the CEF view size in sync with the card.
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(100), move || {
        if let Some(ui) = weak.upgrade() {
            o.resize(ui.get_card_w() as i32, ui.get_card_h() as i32);
        }
    });

    ui.run()?;
    cef_osr::shutdown();
    Ok(())
}
