//! Throwaway spike (issue #25): GPUI chrome + CEF off-screen rendering in a rounded card.
use cef_osr::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MouseButtonType, Osr};
use gpui::{
    App, Bounds, Context, FocusHandle, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, RenderImage, ScrollDelta, ScrollEvent, Window, WindowBounds, WindowOptions,
    div, img, prelude::*, px, rgb, rgba, size,
};
use gpui_platform::application;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const SIDEBAR: f32 = 220.0;
const MARGIN: f32 = 10.0;

struct Browser {
    osr: Osr,
    image: Option<Arc<RenderImage>>,
    generation: u64,
    focus: FocusHandle,
    bar_open: bool,
    bar_text: String,
    frames: Arc<AtomicU64>,
    frame_nanos: Arc<AtomicU64>,
    last: Instant,
}

fn mods(m: &Modifiers) -> u32 {
    (if m.shift { MOD_SHIFT } else { 0 }) | (if m.control { MOD_CTRL } else { 0 }) | (if m.alt { MOD_ALT } else { 0 })
}

fn vk(key: &str) -> Option<i32> {
    Some(match key {
        "backspace" => 0x08,
        "tab" => 0x09,
        "enter" => 0x0D,
        "escape" => 0x1B,
        "space" => 0x20,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "end" => 0x23,
        "home" => 0x24,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "delete" => 0x2E,
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => {
            k.chars().next()?.to_ascii_uppercase() as i32
        }
        _ => return None,
    })
}

impl Browser {
    fn local(&self, p: gpui::Point<gpui::Pixels>) -> (i32, i32) {
        ((p.x.as_f32() - SIDEBAR - MARGIN) as i32, (p.y.as_f32() - MARGIN) as i32)
    }

    fn poll_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let f = self.osr.frame();
        if f.generation == self.generation || f.width == 0 {
            return;
        }
        self.generation = f.generation;
        // GPUI's RenderImage is BGRA; cef-osr hands out RGBA, so swap back (spike only).
        let mut bgra = f.rgba.to_vec();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let buf = image::RgbaImage::from_raw(f.width, f.height, bgra).unwrap();
        let new = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));
        if let Some(old) = self.image.replace(new) {
            // Free the old atlas entry, otherwise every frame leaks GPU memory.
            cx.drop_image(old, Some(window));
        }
        let now = Instant::now();
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.frame_nanos.fetch_add((now - self.last).as_nanos() as u64, Ordering::Relaxed);
        self.last = now;
        cx.notify();
    }

    fn key_down(&mut self, e: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.modifiers.control && k.key == "l" {
            eprintln!("CHROME shortcut Ctrl+L caught by gpui");
            self.bar_open = true;
            cx.notify();
            return;
        }
        if self.bar_open {
            match k.key.as_str() {
                "escape" => self.bar_open = false,
                "enter" => {
                    eprintln!("CHROME command bar submitted: {}", self.bar_text);
                    self.bar_open = false;
                    self.bar_text.clear();
                }
                "backspace" => {
                    self.bar_text.pop();
                }
                _ => {
                    if let Some(c) = &k.key_char {
                        self.bar_text.push_str(c);
                    }
                }
            }
            cx.notify();
            return;
        }
        if let Some(code) = vk(&k.key) {
            self.osr.key(code, true, mods(&k.modifiers));
        }
        if !k.modifiers.control {
            if let Some(c) = k.key_char.as_ref().filter(|c| !c.chars().any(char::is_control)) {
                self.osr.text(c);
            }
        }
    }

    fn key_up(&mut self, e: &KeyUpEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        if !self.bar_open {
            if let Some(code) = vk(&e.keystroke.key) {
                self.osr.key(code, false, mods(&e.keystroke.modifiers));
            }
        }
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let (w, h) = (vp.width.as_f32() - SIDEBAR - 2.0 * MARGIN, vp.height.as_f32() - 2.0 * MARGIN);
        self.osr.resize(w as i32, h as i32);

        let tab = |name: &'static str, active: bool| {
            let d = div().px_3().py_2().rounded_lg().text_sm().text_color(rgb(0xffffff)).child(name);
            if active { d.bg(rgba(0xffffff24)) } else { d }
        };
        let sidebar = div()
            .w(px(SIDEBAR))
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .child(div().text_xs().text_color(rgb(0xc8beff)).child("Personal"))
            .child(tab("Spike test page", true))
            .child(tab("Rust", false))
            .child(tab("Docs", false))
            .child(tab("Example", false));

        let web = match &self.image {
            Some(i) => img(i.clone()).w(px(w)).h(px(h)).into_any_element(),
            None => div().child("loading…").into_any_element(),
        };
        let mut card = div()
            .id("card")
            .relative()
            .w(px(w))
            .h(px(h))
            .m(px(MARGIN))
            .rounded(px(10.))
            .overflow_hidden()
            .bg(rgb(0xffffff))
            .shadow_lg()
            .child(web)
            .on_mouse_move(_cx.listener(|this, e: &MouseMoveEvent, _, _| {
                let (x, y) = this.local(e.position);
                this.osr.mouse_move(x, y, mods(&e.modifiers));
            }))
            .on_mouse_down(MouseButton::Left, _cx.listener(|this, e: &MouseDownEvent, _, _| {
                let (x, y) = this.local(e.position);
                this.osr.focus(true);
                this.osr.mouse_click(x, y, MouseButtonType::LEFT, false, mods(&e.modifiers));
            }))
            .on_mouse_up(MouseButton::Left, _cx.listener(|this, e: &MouseUpEvent, _, _| {
                let (x, y) = this.local(e.position);
                this.osr.mouse_click(x, y, MouseButtonType::LEFT, true, mods(&e.modifiers));
            }))
            .on_scroll(_cx.listener(|this, e: &ScrollEvent, _, _| {
                let (x, y) = this.local(e.position);
                let dy = match e.delta {
                    ScrollDelta::Lines(p) => (p.y * 120.0) as i32,
                    ScrollDelta::Pixels(p) => p.y.as_f32() as i32,
                };
                this.osr.wheel(x, y, 0, dy);
            }));
        if self.bar_open {
            let text = if self.bar_text.is_empty() { "Search or enter URL".to_string() } else { self.bar_text.clone() };
            card = card.child(
                div()
                    .absolute()
                    .top(px(120.))
                    .left(px((w - 560.) / 2.))
                    .w(px(560.))
                    .p(px(10.))
                    .rounded(px(14.))
                    .bg(rgba(0x1e1c2deb))
                    .shadow_lg()
                    .child(div().px_3().py_2().rounded_md().bg(rgb(0xffffff)).text_lg().child(text)),
            );
        }

        div()
            .track_focus(&self.focus)
            .on_key_down(_cx.listener(Self::key_down))
            .on_key_up(_cx.listener(Self::key_up))
            .size_full()
            .flex()
            .flex_row()
            .bg(rgb(0x2b2648))
            .child(sidebar)
            .child(card)
    }
}

fn main() {
    if let Some(code) = cef_osr::run_subprocess_if_needed() {
        std::process::exit(code);
    }
    env_logger::init();
    cef_osr::init();
    let url = std::env::var("SPIKE_URL").unwrap_or_else(|_| "http://127.0.0.1:8765/".into());
    let osr = Osr::create(&url, 1040, 780, 1.0);
    let frames = Arc::new(AtomicU64::new(0));
    let frame_nanos = Arc::new(AtomicU64::new(0));
    cef_osr::spawn_stats(osr.clone(), frames.clone(), frame_nanos.clone());

    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let opening = cx
            .open_window(
                WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
                |window, cx| {
                    cx.new(|cx| {
                        let focus = cx.focus_handle();
                        window.focus(&focus, cx);
                        Browser {
                            osr,
                            image: None,
                            generation: 0,
                            focus,
                            bar_open: false,
                            bar_text: String::new(),
                            frames,
                            frame_nanos,
                            last: Instant::now(),
                        }
                    })
                },
            );
        // Poll the shared frame at ~120 Hz on the main thread; only re-render when it changed.
        cx.spawn(async move |cx| {
            let Ok(window) = opening.await else { return };
            loop {
                cx.background_executor().timer(Duration::from_millis(8)).await;
                if window
                    .update(cx, |view, window, cx| view.poll_frame(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.activate(true);
    });
    cef_osr::shutdown();
}
