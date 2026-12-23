//! Tab/space data model of the browser: the single source of truth that the app mutates in
//! response to bridge commands (`docs/contracts/bridge.md`) and persists as the session.

mod apply;
mod build_age;
pub mod downloads;
mod history;
mod input;
mod protected;
mod session;
mod types;

pub use apply::{Effect, ModelError};
pub use build_age::build_outdated;
pub use history::{History, HistoryMatch, MAX_HISTORY_AGE_SECS, MAX_HISTORY_VISITS};
pub use input::{DEFAULT_SEARCH_URL, loadable_url, origin, resolve_input};
pub use protected::ProtectedContentPrompts;
pub use types::{
    AppMessage, Bookmark, Command, HistoryRange, Icon, ShieldState, Space, Split, State, Tab,
};
