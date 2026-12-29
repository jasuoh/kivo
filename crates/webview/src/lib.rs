//! CEF browsers rendered off-screen and drawn as GPUI views (decision 0002, mode B).
//!
//! Start-up in `main`: [`run_subprocess`] first (every Chromium sub-process runs this binary),
//! then [`initialize`] before the GPUI application starts and [`shutdown`] after it ended.
//! [`WebView`] draws one page and forwards input; it emits [`Event`]s with the page's URL,
//! title, favicon, loading state, popups and prompts. Trust rules: `docs/contracts/bridge.md`.

mod ask;
mod components;
mod crash;
mod device_names;
mod download;
mod eme;
mod fetch;
mod find;
mod hints;
pub mod keys;
mod local_server;
mod log;
mod menu;
mod notification_click;
mod page;
mod permission;
pub mod policy;
mod print;
mod profile;
mod runtime;
mod shield;
mod storage;
mod view;
mod vim;

pub use components::set_component_opt_ins;
pub use crash::{Crash, CrashWatch, watch_crashes};
pub use download::{DownloadEvent, DownloadEvents, cancel_download, enable_downloads};
pub use fetch::fetch;
pub use hints::Hint;
pub use keys::PageShortcut;
pub use menu::{ContextMenu, Edit, MenuTarget};
pub use page::{DialogKind, Event, FileChooser, JsDialog, Page, Popup, SignIn};
pub use permission::{DeviceRequest, NotificationRequest};
pub use policy::AcceptedTypes;
pub use print::{PrintRequest, Printed};
pub use runtime::{
    CHROMIUM_RELEASED, InitError, Relaunches, cef_version, initialize, initialize_with_profile,
    profile_root, relaunches, run_subprocess, set_extensions, set_protected_content, shutdown,
};
pub use shield::{set_shield, set_shield_enabled, set_shield_off_sites};
pub use storage::{delete_storage, set_notifications, shared_storage_blocked};
pub use suvo_hardening::ComponentOptIns;
pub use view::WebView;
pub use vim::{VimAction, VimMode};
