//! Persisting the state as the session file (JSON).

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::types::State;

impl State {
    /// Writes the state as JSON to `path` atomically: a temp file next to it, then a rename.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let tmp = with_suffix(path, ".tmp");
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    }

    /// Reads the state from `path`. A missing file gives the default state. A corrupt file
    /// (not valid JSON, no spaces, or an unknown active space) gives the default state too and
    /// is moved to `<path>.bak`. Other I/O errors are returned.
    pub fn load(path: &Path) -> io::Result<State> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(State::default()),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => String::new(),
            Err(e) => return Err(e),
        };
        match serde_json::from_str::<State>(&text) {
            Ok(state) if state.spaces.iter().any(|s| s.id == state.active_space_id) => Ok(state),
            _ => {
                fs::rename(path, with_suffix(path, ".bak"))?;
                Ok(State::default())
            }
        }
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    name.into()
}
