//! The bookmarks file, `bookmarks.json` next to the session (decision 0006): the bookmarks of each
//! space by the space's id. At a start that finds it changed, a copy goes next to it; the last
//! [`KEPT`] stay, for a file that cannot be read any more.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize as _;
use serde_json::Value;

use crate::session::{with_suffix, write_atomic};
use crate::types::{Bookmark, State};

/// How many copies of a file are kept, the newest first.
const KEPT: usize = 3;

type BySpace = BTreeMap<String, Vec<Bookmark>>;

/// The bookmarks file that belongs to the session file at `session`.
fn file(session: &Path) -> PathBuf {
    session.with_file_name("bookmarks.json")
}

/// Writes the bookmarks of `state` next to `session`.
pub(crate) fn save(state: &State, session: &Path) -> io::Result<()> {
    let marks: BTreeMap<&str, &[Bookmark]> = state
        .spaces
        .iter()
        .filter(|s| !s.bookmarks.is_empty())
        .map(|s| (s.id.as_str(), &s.bookmarks[..]))
        .collect();
    let path = file(session);
    if marks.is_empty() && !path.try_exists()? {
        return Ok(());
    }
    write_atomic(&path, &serde_json::to_vec(&marks)?)
}

/// Deletes the copies: a space was deleted, and its bookmarks with it.
pub(crate) fn forget_copies(session: &Path) -> io::Result<()> {
    for n in 0..KEPT {
        match fs::remove_file(copy_path(&file(session), ".copy", n)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// What [`load`] found.
#[derive(Default)]
pub(crate) struct Found {
    /// The file, or a part of it, could not be read.
    pub damaged: bool,
    /// The bookmarks in the state are not what the file holds.
    pub changed: bool,
}

/// Gives the spaces of `state` their bookmarks. Those that the state already has come from a session
/// of an older version, which kept them there. Bookmarks of a space that is not in the state go to
/// the first one: the session was lost, not they.
pub(crate) fn load(state: &mut State, session: &Path) -> io::Result<Found> {
    let mut found = Found {
        changed: state.spaces.iter().any(|s| !s.bookmarks.is_empty()),
        ..Found::default()
    };
    let path = file(session);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(found),
        Err(e) => return Err(e),
    };
    let stored = match serde_json::from_slice::<BySpace>(&bytes) {
        Ok(stored) => {
            let newest = fs::read(copy_path(&path, ".copy", 0)).ok();
            if !stored.is_empty() && newest.as_deref() != Some(&bytes) {
                // The bookmarks are fine: a full disk must not keep the browser from using them.
                if let Err(error) = keep_copy(&path, ".copy", &bytes) {
                    eprintln!("model: cannot copy the bookmarks: {error}");
                }
            }
            stored
        }
        Err(_) => {
            (found.damaged, found.changed) = (true, true);
            keep_copy(&path, ".bak", &bytes)?;
            readable(&bytes)
                .or_else(|| {
                    (0..KEPT).find_map(|n| {
                        let copy = fs::read(copy_path(&path, ".copy", n)).ok()?;
                        serde_json::from_slice(&copy).ok()
                    })
                })
                .unwrap_or_default()
        }
    };
    for (space_id, marks) in stored {
        let index = state.spaces.iter().position(|s| s.id == space_id);
        found.changed |= index.is_none();
        let Some(space) = state.spaces.get_mut(index.unwrap_or(0)) else {
            continue;
        };
        let mut urls = HashSet::new();
        space.bookmarks = marks
            .into_iter()
            .chain(std::mem::take(&mut space.bookmarks))
            .filter(|b| urls.insert(b.url.clone()))
            .collect();
    }
    Ok(found)
}

/// The entries that are bookmarks in a file of which some are not; `None` if it has none.
fn readable(bytes: &[u8]) -> Option<BySpace> {
    let spaces: BTreeMap<String, Value> = serde_json::from_slice(bytes).ok()?;
    let marks: BySpace = spaces
        .into_iter()
        .filter_map(|(id, list)| {
            let marks = list.as_array()?.iter();
            let marks: Vec<_> = marks
                .filter_map(|b| Bookmark::deserialize(b).ok())
                .collect();
            (!marks.is_empty()).then_some((id, marks))
        })
        .collect();
    (!marks.is_empty()).then_some(marks)
}

/// Where the `n`th newest copy of `path` is: `<path><suffix>`, `<path><suffix>.2`, ...
fn copy_path(path: &Path, suffix: &str, n: usize) -> PathBuf {
    let newest = with_suffix(path, suffix);
    match n {
        0 => newest,
        n => with_suffix(&newest, &format!(".{}", n + 1)),
    }
}

/// Keeps `bytes`, what `path` held, as its newest copy; the oldest of [`KEPT`] goes.
pub(crate) fn keep_copy(path: &Path, suffix: &str, bytes: &[u8]) -> io::Result<()> {
    for n in (1..KEPT).rev() {
        match fs::rename(copy_path(path, suffix, n - 1), copy_path(path, suffix, n)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    write_atomic(&copy_path(path, suffix, 0), bytes)
}
