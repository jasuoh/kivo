//! Throwaway spike (issue #25): Iced chrome + CEF off-screen rendering in a rounded card.
use cef_osr::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MouseButtonType, Osr};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::{column, container, image, mouse_area, operation, stack, text, text_input};
use iced::{Border, Color, Element, Event, Length, Point, Shadow, Size, Subscription, Task, Vector, mouse};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

const SIDEBAR: f32 = 220.0;
const MARGIN: f32 = 10.0;

struct App {
    osr: Osr,
    handle: Option<image::Handle>,
    // iced 0.14 uploads images asynchronously: a fresh Handle is not drawn until allocated,
    // so we allocate explicitly and swap the displayed handle only once it is ready.
    allocation: Option<image::Allocation>,
    pending: bool,
    generation: u64,
    window: Size,
    cursor: Point,
    bar_open: bool,
    bar_text: String,
    frames: Arc<AtomicU64>,
    frame_nanos: Arc<AtomicU64>,
    last_tick: Instant,
}

#[derive(Debug, Clone)]
enum Msg {
    Tick,
    Allocated(image::Handle, Option<image::Allocation>),
    Resized(Size),
    Key { key: Key, text: Option<String>, mods: Modifiers, down: bool },
    Move(Point),
    Press,
    Release,
    Scroll(mouse::ScrollDelta),
    BarInput(String),
    BarSubmit,
}

fn card_size(w: Size) -> (i32, i32) {
    ((w.width - SIDEBAR - 2.0 * MARGIN) as i32, (w.height - 2.0 * MARGIN) as i32)
}

fn mods(m: Modifiers) -> u32 {
    (if m.shift() { MOD_SHIFT } else { 0 }) | (if m.control() { MOD_CTRL } else { 0 }) | (if m.alt() { MOD_ALT } else { 0 })
}

fn vk(key: &Key) -> Option<i32> {
    Some(match key {
        Key::Named(Named::Backspace) => 0x08,
        Key::Named(Named::Tab) => 0x09,
        Key::Named(Named::Enter) => 0x0D,
        Key::Named(Named::Escape) => 0x1B,
        Key::Named(Named::Space) => 0x20,
        Key::Named(Named::PageUp) => 0x21,
        Key::Named(Named::PageDown) => 0x22,
        Key::Named(Named::End) => 0x23,
        Key::Named(Named::Home) => 0x24,
        Key::Named(Named::ArrowLeft) => 0x25,
        Key::Named(Named::ArrowUp) => 0x26,
        Key::Named(Named::ArrowRight) => 0x27,
        Key::Named(Named::ArrowDown) => 0x28,
        Key::Named(Named::Delete) => 0x2E,
        Key::Character(c) => {
            let ch = c.chars().next()?.to_ascii_uppercase();
            if ch.is_ascii_alphanumeric() { ch as i32 } else { return None }
        }
        _ => return None,
    })
}

impl App {
    fn boot(osr: Osr) -> App {
        App {
            osr,
            handle: None,
            allocation: None,
            pending: false,
            generation: 0,
            window: Size::new(1280.0, 800.0),
            cursor: Point::ORIGIN,
            bar_open: false,
            bar_text: String::new(),
            frames: Arc::new(AtomicU64::new(0)),
            frame_nanos: Arc::new(AtomicU64::new(0)),
            last_tick: Instant::now(),
        }
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Tick => {
                let f = self.osr.frame();
                let mut task = Task::none();
                if f.generation != self.generation && f.width > 0 && !self.pending {
                    self.generation = f.generation;
                    self.pending = true;
                    let h = image::Handle::from_rgba(f.width, f.height, f.rgba.to_vec());
                    task = image::allocate(h.clone()).map(move |r| Msg::Allocated(h.clone(), r.ok()));
                }
                return task;
            }
            Msg::Allocated(h, a) => {
                self.pending = false;
                if a.is_some() {
                    let now = Instant::now();
                    self.frames.fetch_add(1, Ordering::Relaxed);
                    self.frame_nanos.fetch_add((now - self.last_tick).as_nanos() as u64, Ordering::Relaxed);
                    self.last_tick = now;
                    self.handle = Some(h);
                    self.allocation = a;
                }
                if self.osr.frame().generation != self.generation {
                    return self.update(Msg::Tick);
                }
            }
            Msg::Resized(s) => {
                self.window = s;
                let (w, h) = card_size(s);
                self.osr.resize(w, h);
            }
            Msg::Key { key, text, mods: m, down } => {
                // Chrome shortcuts first: the page never sees them.
                if down && m.control() && matches!(&key, Key::Character(c) if c.as_str() == "l") {
                    eprintln!("CHROME shortcut Ctrl+L caught by iced");
                    self.bar_open = true;
                    return operation::focus("cmdbar");
                }
                if self.bar_open {
                    if down && key == Key::Named(Named::Escape) {
                        self.bar_open = false;
                    }
                    return Task::none();
                }
                if let Some(code) = vk(&key) {
                    self.osr.key(code, down, mods(m));
                }
                if down && !m.control() {
                    if let Some(t) = text.filter(|t| !t.chars().any(char::is_control)) {
                        self.osr.text(&t);
                    }
                }
            }
            Msg::Move(p) => {
                self.cursor = p;
                self.osr.mouse_move(p.x as i32, p.y as i32, 0);
            }
            Msg::Press => {
                self.osr.focus(true);
                self.osr.mouse_click(self.cursor.x as i32, self.cursor.y as i32, MouseButtonType::LEFT, false, 0);
            }
            Msg::Release => {
                self.osr.mouse_click(self.cursor.x as i32, self.cursor.y as i32, MouseButtonType::LEFT, true, 0);
            }
            Msg::Scroll(d) => {
                let dy = match d {
                    mouse::ScrollDelta::Lines { y, .. } => (y * 120.0) as i32,
                    mouse::ScrollDelta::Pixels { y, .. } => y as i32,
                };
                self.osr.wheel(self.cursor.x as i32, self.cursor.y as i32, 0, dy);
            }
            Msg::BarInput(s) => self.bar_text = s,
            Msg::BarSubmit => {
                eprintln!("CHROME command bar submitted: {}", self.bar_text);
                self.bar_open = false;
                self.bar_text.clear();
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Msg> {
        let tab = |name: &'static str, active: bool| {
            container(text(name).size(14).color(Color::WHITE))
                .padding([8, 12])
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: active.then(|| Color::from_rgba8(255, 255, 255, 0.14).into()),
                    border: Border { radius: 8.0.into(), ..Default::default() },
                    ..Default::default()
                })
        };
        let sidebar = column![
            text("Personal").size(12).color(Color::from_rgb8(200, 190, 255)),
            tab("Spike test page", true),
            tab("Rust", false),
            tab("Docs", false),
            tab("Example", false),
        ]
        .spacing(6)
        .padding(12)
        .width(SIDEBAR);

        let (w, h) = card_size(self.window);
        let web: Element<Msg> = match &self.handle {
            Some(hnd) => image(hnd.clone()).width(w as f32).height(h as f32).border_radius(10.0).into(),
            None => text("loading…").into(),
        };
        let web = mouse_area(web)
            .on_move(Msg::Move)
            .on_press(Msg::Press)
            .on_release(Msg::Release)
            .on_scroll(Msg::Scroll);
        let card = container(web)
            .width(w as f32)
            .height(h as f32)
            .clip(true)
            .style(|_| container::Style {
                background: Some(Color::WHITE.into()),
                border: Border { radius: 10.0.into(), ..Default::default() },
                shadow: Shadow { color: Color::from_rgba8(0, 0, 0, 0.4), offset: Vector::new(0.0, 4.0), blur_radius: 16.0 },
                ..Default::default()
            });

        let mut content = stack![card];
        if self.bar_open {
            let bar = container(
                text_input("Search or enter URL", &self.bar_text)
                    .id("cmdbar")
                    .on_input(Msg::BarInput)
                    .on_submit(Msg::BarSubmit)
                    .size(18)
                    .padding(12),
            )
            .padding(10)
            .width(560)
            .style(|_| container::Style {
                background: Some(Color::from_rgba8(30, 28, 45, 0.92).into()),
                border: Border { radius: 14.0.into(), ..Default::default() },
                shadow: Shadow { color: Color::from_rgba8(0, 0, 0, 0.5), offset: Vector::new(0.0, 8.0), blur_radius: 30.0 },
                ..Default::default()
            });
            content = content.push(container(bar).center_x(w as f32).padding(iced::Padding { top: 120.0, ..Default::default() }));
        }

        container(iced::widget::row![sidebar, container(content).padding(MARGIN)])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_| container::Style { background: Some(Color::from_rgb8(43, 38, 72).into()), ..Default::default() })
            .into()
    }

    fn subscription(&self) -> Subscription<Msg> {
        Subscription::batch([
            // Event-driven: CEF's on_paint wakes this stream; no polling timer (that kept a
            // software renderer redrawing at 60 Hz even on a static page).
            Subscription::run(|| {
                iced::stream::channel(1, async |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
                    use iced::futures::SinkExt;
                    loop {
                        WAKE.notified().await;
                        let _ = out.send(Msg::Tick).await;
                    }
                })
            }),
            iced::event::listen_with(|event, _status, _id| match event {
                Event::Window(iced::window::Event::Resized(s)) => Some(Msg::Resized(s)),
                Event::Keyboard(iced::keyboard::Event::KeyPressed { key, text, modifiers, .. }) => {
                    Some(Msg::Key { key, text: text.map(|t| t.to_string()), mods: modifiers, down: true })
                }
                Event::Keyboard(iced::keyboard::Event::KeyReleased { key, modifiers, .. }) => {
                    Some(Msg::Key { key, text: None, mods: modifiers, down: false })
                }
                _ => None,
            }),
        ])
    }
}

fn main() -> iced::Result {
    if let Some(code) = cef_osr::run_subprocess_if_needed() {
        std::process::exit(code);
    }
    cef_osr::init();
    let url = std::env::var("SPIKE_URL").unwrap_or_else(|_| "http://127.0.0.1:8765/".into());
    let size = Size::new(1280.0, 800.0);
    let (w, h) = card_size(size);
    let osr = Osr::create(&url, w, h, 1.0);
    osr.set_wake(|| WAKE.notify_one());
    let app = App::boot(osr.clone());
    cef_osr::spawn_stats(osr, app.frames.clone(), app.frame_nanos.clone());
    let slot = std::sync::Mutex::new(Some(app));
    let r = iced::application(move || slot.lock().unwrap().take().expect("boot once"), App::update, App::view)
        .title("spike-iced")
        .subscription(App::subscription)
        .window_size(size)
        .run();
    cef_osr::shutdown();
    r
}
