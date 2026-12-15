//! Throwaway spike (issue #25): Freya (Skia) chrome + CEF off-screen rendering in a rounded card.
use cef_osr::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MouseButtonType, Osr};
use freya::prelude::*;
use freya::elements::image::ImageHandle;
use freya::engine::prelude::AlphaType;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

const SIDEBAR: f32 = 220.0;
const MARGIN: f32 = 10.0;

static OSR: OnceLock<Osr> = OnceLock::new();
static WAKE: OnceLock<async_channel::Receiver<()>> = OnceLock::new();
static FRAMES: OnceLock<(Arc<AtomicU64>, Arc<AtomicU64>)> = OnceLock::new();

fn osr() -> &'static Osr {
    OSR.get().unwrap()
}

fn mods(m: &keyboard_types::Modifiers) -> u32 {
    (if m.shift() { MOD_SHIFT } else { 0 }) | (if m.ctrl() { MOD_CTRL } else { 0 }) | (if m.alt() { MOD_ALT } else { 0 })
}

fn vk(key: &keyboard_types::Key) -> Option<i32> {
    use keyboard_types::{Key, NamedKey as N};
    Some(match key {
        Key::Named(N::Backspace) => 0x08,
        Key::Named(N::Tab) => 0x09,
        Key::Named(N::Enter) => 0x0D,
        Key::Named(N::Escape) => 0x1B,
        Key::Named(N::PageUp) => 0x21,
        Key::Named(N::PageDown) => 0x22,
        Key::Named(N::End) => 0x23,
        Key::Named(N::Home) => 0x24,
        Key::Named(N::ArrowLeft) => 0x25,
        Key::Named(N::ArrowUp) => 0x26,
        Key::Named(N::ArrowRight) => 0x27,
        Key::Named(N::ArrowDown) => 0x28,
        Key::Named(N::Delete) => 0x2E,
        Key::Character(c) => {
            let ch = c.chars().next()?.to_ascii_uppercase();
            if ch == ' ' || ch.is_ascii_alphanumeric() { ch as i32 } else { return None }
        }
        _ => return None,
    })
}

fn app() -> impl IntoElement {
    let mut generation = use_state(|| 0u64);
    let mut bar_open = use_state(|| false);
    let bar_text = use_state(String::new);
    let mut card = use_state(|| (1040.0f32, 780.0f32));

    // New CEF frame -> bump state -> Freya re-renders. One task for the app's lifetime.
    use_hook(|| {
        spawn(async move {
            let rx = WAKE.get().unwrap().clone();
            let mut last = Instant::now();
            while rx.recv().await.is_ok() {
                let g = osr().frame().generation;
                if g != *generation.read() {
                    generation.set(g);
                    let (frames, nanos) = FRAMES.get().unwrap();
                    let now = Instant::now();
                    frames.fetch_add(1, Ordering::Relaxed);
                    nanos.fetch_add((now - last).as_nanos() as u64, Ordering::Relaxed);
                    last = now;
                }
            }
        });
    });

    let _ = *generation.read();
    let f = osr().frame();
    let (w, _h) = *card.read();
    let web = if f.width > 0 {
        let handle = ImageHandle::from_rgba(f.width, f.height, bytes::Bytes::from(f.rgba.to_vec()), AlphaType::Premul)
            .expect("rgba size");
        image(handle).width(Size::fill()).height(Size::fill()).into_element()
    } else {
        label().text("loading…").into_element()
    };

    let tab = |name: &'static str, active: bool| {
        let r = rect().width(Size::fill()).padding((8., 12.)).corner_radius(8.).child(
            label().text(name).color((255, 255, 255)).font_size(14.),
        );
        if active { r.background((255, 255, 255, 36)) } else { r }
    };
    let sidebar = rect()
        .width(Size::px(SIDEBAR))
        .height(Size::fill())
        .padding(12.)
        .spacing(6.)
        .child(label().text("Personal").color((200, 190, 255)).font_size(12.))
        .child(tab("Spike test page", true))
        .child(tab("Rust", false))
        .child(tab("Docs", false))
        .child(tab("Example", false));

    let mut content = rect()
        .width(Size::fill())
        .height(Size::fill())
        .margin(MARGIN)
        .overflow(Overflow::Clip)
        .shadow((0., 4., 16., 0., (0, 0, 0, 100)))
        .corner_radius(10.)
        .background((255, 255, 255))
        .on_sized(move |e: Event<SizedEventData>| {
            // Inner area of the card (margin excluded) drives the CEF view size; no state
            // feedback into the layout (that grew the card every frame in the first try).
            let a = e.area.size;
            osr().resize(a.width as i32, a.height as i32);
            if (a.width, a.height) != *card.read() {
                card.set((a.width, a.height));
            }
        })
        .on_mouse_move(|e: Event<MouseEventData>| {
            let p = e.element_location;
            osr().mouse_move(p.x as i32, p.y as i32, 0);
        })
        .on_mouse_down(|e: Event<MouseEventData>| {
            let p = e.element_location;
            osr().focus(true);
            osr().mouse_click(p.x as i32, p.y as i32, MouseButtonType::LEFT, false, 0);
        })
        .on_mouse_up(|e: Event<MouseEventData>| {
            let p = e.element_location;
            osr().mouse_click(p.x as i32, p.y as i32, MouseButtonType::LEFT, true, 0);
        })
        .on_wheel(|e: Event<WheelEventData>| {
            let p = e.element_location;
            osr().wheel(p.x as i32, p.y as i32, 0, e.delta_y as i32);
        })
        .child(web);

    if *bar_open.read() {
        content = content.child(
            rect()
                .position(Position::new_absolute().top(120.).left((w - 560.) / 2.))
                .width(Size::px(560.))
                .padding(10.)
                .corner_radius(14.)
                .background((30, 28, 45, 235))
                .shadow((0., 8., 30., 0., (0, 0, 0, 128)))
                .child(
                    Input::new(bar_text)
                        .placeholder("Search or enter URL")
                        .width(Size::fill())
                        .auto_focus(true)
                        .on_submit(move |t: String| {
                            eprintln!("CHROME command bar submitted: {t}");
                            bar_open.set(false);
                        }),
                ),
        );
    }

    rect()
        .width(Size::fill())
        .height(Size::fill())
        .horizontal()
        .background((43, 38, 72))
        .on_global_key_down(move |e: Event<KeyboardEventData>| {
            let ctrl = e.modifiers.ctrl();
            if ctrl && matches!(&e.key, keyboard_types::Key::Character(c) if c == "l") {
                eprintln!("CHROME shortcut Ctrl+L caught by freya");
                bar_open.set(true);
                return;
            }
            if *bar_open.read() {
                if e.key == keyboard_types::Key::Named(keyboard_types::NamedKey::Escape) {
                    bar_open.set(false);
                }
                return;
            }
            if let Some(code) = vk(&e.key) {
                osr().key(code, true, mods(&e.modifiers));
            }
            if let keyboard_types::Key::Character(c) = &e.key {
                if !ctrl {
                    osr().text(c);
                }
            }
        })
        .on_global_key_up(move |e: Event<KeyboardEventData>| {
            if !*bar_open.read() {
                if let Some(code) = vk(&e.key) {
                    osr().key(code, false, mods(&e.modifiers));
                }
            }
        })
        .child(sidebar)
        .child(content)
}

fn main() {
    if let Some(code) = cef_osr::run_subprocess_if_needed() {
        std::process::exit(code);
    }
    cef_osr::init();
    let url = std::env::var("SPIKE_URL").unwrap_or_else(|_| "http://127.0.0.1:8765/".into());
    let osr = Osr::create(&url, 1040, 780, 1.0);
    let (tx, rx) = async_channel::bounded::<()>(1);
    osr.set_wake(move || {
        let _ = tx.try_send(());
    });
    let frames = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    cef_osr::spawn_stats(osr.clone(), frames.0.clone(), frames.1.clone());
    let _ = FRAMES.set(frames);
    let _ = WAKE.set(rx);
    let _ = OSR.set(osr);
    launch(LaunchConfig::new().with_window(WindowConfig::new(app).with_size(1280., 800.).with_title("spike-freya")));
    cef_osr::shutdown();
}
