//! Tab/space data model of the browser: the single source of truth that the app mutates in
//! response to bridge commands (`docs/contracts/bridge.md`) and persists as the session.

mod input;

pub use input::{DEFAULT_SEARCH_URL, resolve_input};
