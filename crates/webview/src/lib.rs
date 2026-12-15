//! CEF browsers rendered off-screen and drawn as GPUI views (decision 0002, mode B).

pub mod keys;
pub mod policy;
mod profile;

pub use profile::{PROFILE_DIR, create_private_dir, root_cache_path};
