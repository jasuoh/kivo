//! The browser chrome: sidebar, tabs, spaces, content card and command bar, drawn natively
//! with GPUI. It renders from a `browser_model::State` and emits `browser_model::Command`s;
//! it never talks to CEF (`docs/contracts/bridge.md`).

mod assets;
mod chrome;
pub mod in_memory;
pub mod palette;
mod text_input;
pub mod theme;

pub use assets::Assets;
pub use chrome::Chrome;
pub use palette::BarMode;
pub use theme::Theme;

/// Registers the chrome's key bindings; call once before opening a window.
pub fn init(cx: &mut gpui::App) {
    text_input::bind_keys(cx);
}
