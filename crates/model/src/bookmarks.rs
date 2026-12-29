//! The bookmarks file, `bookmarks.json` next to the session (decision 0006): the bookmarks of each
//! space by the space's id. At a start that finds it changed, a copy goes next to it; the last
//! [`KEPT`] stay, for a file that cannot be read any more.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize as _;
use serde_json::Value;

use crate::session::{with_suffix, write_atomic, write_temp};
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
    // Once there were bookmarks the file stays: without it, `load` takes a copy.
    if marks.is_empty() && !path.exists() && !copy_path(&path, ".copy", 0).exists() {
        return Ok(());
    }
    write_atomic(&path, &serde_json::to_vec(&marks)?)
}

/// Deletes the copies and backups with bookmarks of a space that `written` had and `state` has not:
/// with a space go its bookmarks. One that cannot be read may hold some. A copy also goes for any
/// other unknown space, because the bookmarks in use may have been adopted from it ([`load`]); a
/// backup does not, because it may be all that is left of that space.
pub(crate) fn forget_deleted(state: &State, written: &State, session: &Path) -> io::Result<()> {
    let path = file(session);
    for (suffix, any_unknown) in [(".copy", true), (".bak", false)] {
        for copy in (0..KEPT).map(|n| copy_path(&path, suffix, n)) {
            let bytes = match fs::read(&copy) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            let goes = |id: &String| !state.has_space(id) && (any_unknown || written.has_space(id));
            let spaces = serde_json::from_slice::<BTreeMap<String, Value>>(&bytes);
            if spaces.is_err() || spaces.is_ok_and(|spaces| spaces.keys().any(goes)) {
                fs::remove_file(copy)?;
            }
        }
    }
    Ok(())
}

/// What [`load`] found, and what [`Found::repair`] has to do about it.
#[derive(Debug, Default)]
pub(crate) struct Found {
    /// The file is gone, or something in it was left out.
    pub damaged: bool,
    /// The bookmarks in the state are not what the file holds.
    pub changed: bool,
    /// What the file held, to keep as a copy, or as a backup if it is damaged.
    keep: Option<Vec<u8>>,
}

/// Gives the spaces of `state` their bookmarks; only reads. Those that the state already has come
/// from a session of an older version, which kept them there. Bookmarks of a space that is not in
/// the state go to the first one if the session was lost (`session_lost`). Otherwise an older version
/// deleted the space, or the session that has it was never written: no other space gets them, and
/// the file is kept as a backup.
pub(crate) fn load(state: &mut State, session: &Path, session_lost: bool) -> io::Result<Found> {
    let mut found = Found {
        changed: state.spaces.iter().any(|s| !s.bookmarks.is_empty()),
        ..Found::default()
    };
    let path = file(session);
    let copies = || (0..KEPT).filter_map(|n| fs::read(copy_path(&path, ".copy", n)).ok());
    let bytes = match fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // Once there are bookmarks the file stays, also when the last one goes.
            if copies().next().is_none() {
                return Ok(found);
            }
            None
        }
        Err(e) => return Err(e),
    };
    let held = bytes.as_deref().unwrap_or_default();
    let stored = match serde_json::from_slice::<BySpace>(held) {
        Ok(stored) => {
            let unknown = stored.keys().any(|id| !state.has_space(id));
            found.changed |= unknown;
            found.damaged = unknown && !session_lost;
            if found.damaged || (!stored.is_empty() && copies().next() != bytes) {
                found.keep = bytes;
            }
            stored
        }
        Err(_) => {
            (found.damaged, found.changed) = (true, true);
            let stored = readable(held)
                .or_else(|| copies().find_map(|copy| serde_json::from_slice(&copy).ok()));
            found.keep = bytes;
            stored.unwrap_or_default()
        }
    };
    for (space_id, marks) in stored {
        let index = state.spaces.iter().position(|s| s.id == space_id);
        if index.is_none() && !session_lost {
            continue;
        }
        let Some(space) = state.spaces.get_mut(index.unwrap_or(0)) else {
            continue;
        };
        let mut urls = HashSet::new();
        let bookmarks = Arc::make_mut(&mut space.bookmarks);
        let older = std::mem::replace(bookmarks, marks);
        bookmarks.extend(older);
        bookmarks.retain(|b| urls.insert(b.url.clone()));
    }
    Ok(found)
}

impl Found {
    /// Makes the files hold the bookmarks of `state`, the state [`load`] filled.
    pub(crate) fn repair(&self, state: &State, session: &Path) -> io::Result<()> {
        match &self.keep {
            Some(bytes) if self.damaged => keep_copy(&file(session), ".bak", bytes)?,
            // The bookmarks are fine: a full disk must not keep the browser from using them.
            Some(bytes) => {
                if let Err(error) = keep_copy(&file(session), ".copy", bytes) {
                    eprintln!("model: cannot copy the bookmarks: {error}");
                }
            }
            None => {}
        }
        if self.changed {
            save(state, session)?;
        }
        Ok(())
    }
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

/// Keeps `bytes`, what `path` held, as its newest copy; the oldest of [`KEPT`] goes, but only once
/// the new one is on the disk.
pub(crate) fn keep_copy(path: &Path, suffix: &str, bytes: &[u8]) -> io::Result<()> {
    let newest = copy_path(path, suffix, 0);
    let temp = write_temp(&newest, bytes)?;
    for n in (1..KEPT).rev() {
        match fs::rename(copy_path(path, suffix, n - 1), copy_path(path, suffix, n)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    fs::rename(temp, newest)
}
