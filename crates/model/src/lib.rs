//! Tab/space data model of the browser: the single source of truth that the app mutates in
//! response to bridge commands (`docs/contracts/bridge.md`) and persists as the session.

mod apply;
mod input;
mod protected;
mod session;
mod types;

pub use apply::{Effect, ModelError};
pub use input::{DEFAULT_SEARCH_URL, loadable_url, origin, resolve_input};
pub use protected::ProtectedContentPrompts;
pub use types::{AppMessage, Command, Icon, ShieldState, Space, Split, State, Tab};
