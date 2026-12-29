//! The browser chrome: sidebar, tabs, spaces, content card and command bar, drawn natively
//! with GPUI. It renders from a `suvo_model::State` and emits `suvo_model::Command`s;
//! it never talks to CEF (`docs/contracts/bridge.md`).

mod assets;
#[cfg(target_os = "linux")]
mod blur;
mod chrome;
mod confirm;
pub mod dialog;
mod favicon;
pub mod in_memory;
pub mod palette;
mod text_input;
pub mod theme;

pub use assets::Assets;
pub use blur::x11_window;
pub use chrome::{
    Chrome, DeviceReply, DownloadAction, ExitFullscreen, FindAction, FindKind, Hint,
    ListImportSources, NotificationReply, PROMPT_INPUT_DELAY, PageMenuAction, PageMenuItem,
    PageMenuReply, ProtectedContentReply, VimLabel,
};
pub use dialog::{DialogKind, DialogReply, DialogRequest};
pub use palette::{BarMode, without_userinfo};
pub use theme::Theme;

/// Registers the text input's key bindings; call once before opening a window.
///
/// Reserved shortcuts (Ctrl+L/T/W/S/D/,/1..9, Ctrl+Shift+T, Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+PgUp/PgDn, Escape while a page is
/// fullscreen, and Escape, Enter, arrows and Tab while the command bar is open) need no binding: each [`Chrome`] installs a keystroke interceptor, which GPUI
/// runs before key bindings and before any element's key listeners, so a webview inside the
/// window never sees them.
pub fn init(cx: &mut gpui::App) {
    text_input::bind_keys(cx);
}
