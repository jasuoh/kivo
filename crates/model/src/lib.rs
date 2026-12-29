//! Tab/space data model of the browser: the single source of truth that the app mutates in
//! response to bridge commands (`docs/contracts/bridge.md`) and persists as the session.

mod apply;
mod bookmarks;
mod build_age;
mod devices;
pub mod downloads;
mod extensions;
mod history;
mod import;
mod input;
mod protected;
mod releases;
mod salvage;
mod session;
mod types;

pub use apply::{Effect, ModelError};
pub use build_age::build_outdated;
pub use devices::{Decision, DevicePrompts, DeviceUse, Devices, SiteDevices};
pub use extensions::{Extension, ExtensionInfo, PageAccess};
pub use history::{History, HistoryMatch, MAX_HISTORY_AGE_SECS, MAX_HISTORY_VISITS};
pub use import::{
    Added, ImportSource, ImportedBookmark, ImportedVisit, MAX_BOOKMARKS, MAX_IMPORTED_URL_BYTES,
};
pub use input::{SearchEngine, is_web_url, loadable_url, origin, resolve_input, shield_site};
pub use protected::ProtectedContentPrompts;
pub use releases::{newer_version, release_page};
pub use session::{Loaded, Repair};
pub use types::{
    Appearance, Bookmark, ClosedTab, Command, HistoryRange, Icon, ShieldState, Space, Split, State,
    Tab, Zoom,
};
