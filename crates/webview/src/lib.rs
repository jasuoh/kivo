//! CEF browsers rendered off-screen and drawn as GPUI views (decision 0002, mode B).
//!
//! Start-up in `main`: [`run_subprocess`] first (every Chromium sub-process runs this binary),
//! then [`initialize`] before the GPUI application starts and [`shutdown`] after it ended.
//! [`WebView`] draws one page and forwards input; it emits [`Event`]s with the page's URL,
//! title, favicon, loading state, popups and prompts. Trust rules: `docs/contracts/bridge.md`.

mod download;
mod eme;
pub mod keys;
mod page;
pub mod policy;
mod profile;
mod runtime;
mod shield;
mod view;

pub use download::{DownloadEvent, DownloadEvents, cancel_download, enable_downloads};
pub use page::{DialogKind, Event, JsDialog, Page, Popup};
pub use profile::{PROFILE_DIR, create_private_dir, root_cache_path};
pub use runtime::{
    InitError, Relaunches, initialize, initialize_with_profile, relaunches, run_subprocess,
    set_protected_content, shutdown,
};
pub use shield::{set_shield, set_shield_enabled};
pub use view::WebView;
