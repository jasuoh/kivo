//! Reads the bookmarks and the history of Chrome, Chromium, Brave and Firefox on this machine
//! (#101). Local files only: nothing here touches the network, and passwords and cookies are never
//! opened. The other browser may run meanwhile: its databases are copied first, and only the copy
//! is opened. What is read is page text, untrusted: `suvo_model` decides what of it is kept.

mod chromium;
mod copy;
mod firefox;
mod locations;

pub use copy::Scratch;
pub use locations::{Source, sources};

use std::fmt;
use std::io;
use std::path::Path;

use rusqlite::Row;
use suvo_model::{ImportedBookmark, ImportedVisit, MAX_HISTORY_AGE_SECS};

use locations::Kind;

/// At most this many rows are read from one table.
const MAX_ROWS: u32 = 100_000;

/// What a profile holds. One part can fail without the other.
pub struct Profile {
    pub bookmarks: Result<Vec<ImportedBookmark>, Error>,
    /// The visits of the last [`MAX_HISTORY_AGE_SECS`], newest first.
    pub visits: Result<Vec<ImportedVisit>, Error>,
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Json(serde_json::Error),
    Sqlite(rusqlite::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Json(e) => e.fmt(f),
            Self::Sqlite(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}

/// Reads `source`, its visits only with `history`. The databases are copied to the folder `scratch`,
/// which is created for that and deleted again. Blocks for as long as the disk takes.
pub fn read(source: &Source, scratch: &Path, history: bool, now: u64) -> Profile {
    let since = now.saturating_sub(MAX_HISTORY_AGE_SECS);
    match source.kind {
        Kind::Chromium => Profile {
            bookmarks: chromium::bookmarks(&source.dir),
            visits: match history {
                true => chromium::visits(&source.dir, scratch, since),
                false => Ok(Vec::new()),
            },
        },
        Kind::Firefox => firefox::read(&source.dir, scratch, history, since),
    }
}

/// A text column; NULL is empty, and bytes that are no UTF-8 are replaced.
fn text(row: &Row, index: usize) -> rusqlite::Result<String> {
    let bytes = row.get_ref(index)?.as_bytes_or_null()?;
    Ok(String::from_utf8_lossy(bytes.unwrap_or_default()).into_owned())
}
