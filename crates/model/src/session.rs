//! Persisting the state: the session file and, next to it, the bookmarks (both JSON).

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::apply::{DEFAULT_COLOR, check_color, new_id};
use crate::bookmarks;
use crate::input::{is_web_url, loadable_url, origin};
use crate::salvage;
use crate::types::{Bookmark, State};

/// What [`State::load`] read.
#[derive(Debug)]
pub struct Loaded {
    pub state: State,
    /// Something in the files was left out, mostly because it could not be read.
    pub damaged: bool,
    /// To run before the first [`State::save`].
    pub repair: Repair,
}

/// What the files need after [`State::load`]: a backup of what could not be read, a copy of the
/// bookmarks, the format of this version. Apart from the reading, because only the browser that has
/// the profile may write to it, and a second launch does not know yet that it is one.
#[derive(Debug)]
pub struct Repair {
    /// A session that could not be read, or not completely.
    damaged: Option<Vec<u8>>,
    /// Nothing of the session could be read, or there is none.
    reset: bool,
    marks: bookmarks::Found,
}

impl Repair {
    /// Makes the files hold `state`, the state that came with this. On an error nothing may be
    /// saved: the files still hold what the user had.
    pub fn run(self, state: &State, path: &Path) -> io::Result<()> {
        if let Some(bytes) = &self.damaged {
            bookmarks::keep_copy(path, ".bak", bytes)?;
        }
        self.marks.repair(state, path)?;
        match (self.reset, &self.damaged) {
            (true, Some(_)) => fs::remove_file(path),
            (false, damaged) if damaged.is_some() || self.marks.changed => {
                state.save(path, Some(state))
            }
            _ => Ok(()),
        }
    }
}

impl State {
    /// Writes the state to `path` (JSON) and its bookmarks to `bookmarks.json` next to it, each
    /// atomically: a temp file next to it, then a rename. `written` is the state those files hold;
    /// bookmarks that did not change since are not written again. `None`: that is not known.
    /// On Unix the files are readable only by the user (0600): they list every open tab.
    pub fn save(&self, path: &Path, written: Option<&State>) -> io::Result<()> {
        // The bookmarks first: the session of an older version still holds them until they are safe.
        if written.is_none_or(|w| !same_bookmarks(self, w)) {
            bookmarks::save(self, path)?;
        }
        // The parent directory is not fsynced after the rename, so a crash right after a save
        // may bring back the previous session file. That is acceptable: it is complete, only
        // one change older.
        write_atomic(path, &serde_json::to_vec_pretty(self)?)
    }

    /// After [`State::save`]: if a space of `written`, the state before, is gone, deletes the copies
    /// and backups that hold its bookmarks.
    pub fn forget_deleted_spaces(&self, path: &Path, written: &State) -> io::Result<()> {
        if written.spaces.iter().all(|s| self.has_space(&s.id)) {
            return Ok(());
        }
        bookmarks::forget_deleted(self, written, path)
    }

    /// Reads the state from `path` and the bookmarks next to it, and writes nothing. A missing file
    /// gives the default state with the onboarding open. What does not fit the types (a value of a
    /// newer version, a damaged entry) is left out and the rest kept; a file that is no JSON or has
    /// no space gives the default state too. [`Repair`] keeps the old file as `<path>.bak`. Other
    /// I/O errors are returned: then nothing may be written.
    ///
    /// The files are not trusted: stale references, duplicate ids, invalid colours and tab URLs
    /// that are not `http(s)` or `about:blank` are repaired (see `sanitize`).
    pub fn load(path: &Path) -> io::Result<Loaded> {
        let bytes = match fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let text = String::from_utf8_lossy(bytes.as_deref().unwrap_or_default());
        let whole = serde_json::from_str::<State>(&text)
            .ok()
            .filter(|state| !state.spaces.is_empty());
        let lost = whole.is_none();
        let read = whole.or_else(|| salvage::state(&text));
        let reset = read.is_none();
        let mut state = read.unwrap_or_else(first_run);
        let marks = bookmarks::load(&mut state, path, lost)?;
        state.sanitize();
        // A lost session leaves its backup but no file until the first save: still unread.
        let damaged = lost && (bytes.is_some() || with_suffix(path, ".bak").exists());
        Ok(Loaded {
            state,
            damaged: damaged || marks.damaged,
            repair: Repair {
                damaged: bytes.filter(|_| lost),
                reset,
                marks,
            },
        })
    }

    pub(crate) fn has_space(&self, id: &str) -> bool {
        self.spaces.iter().any(|s| s.id == id)
    }
}

/// Whether both states have the same bookmarks in the same spaces.
fn same_bookmarks(a: &State, b: &State) -> bool {
    fn marks(state: &State) -> impl Iterator<Item = (&String, &Arc<Vec<Bookmark>>)> {
        let spaces = state.spaces.iter().filter(|s| !s.bookmarks.is_empty());
        spaces.map(|s| (&s.id, &s.bookmarks))
    }
    marks(a).eq(marks(b))
}

fn first_run() -> State {
    State {
        onboarding: true,
        ..State::default()
    }
}

impl State {
    /// Repairs a restored state so that it holds what `apply` would allow:
    /// - spaces and tabs with an id seen before are dropped (the first one wins);
    /// - a tab URL that is not `http(s)` with a host (WHATWG parsing) or `about:blank` becomes
    ///   `about:blank` (trust rule); a valid one is stored serialized;
    /// - a bookmark with an id seen before in its space, or whose URL is not `http(s)` with a
    ///   host, is dropped;
    /// - an invalid space colour becomes the default colour;
    /// - a favicon that is not a `data:image/` URL (ASCII case-insensitive) is dropped;
    /// - an active space that does not exist is replaced by the first one;
    /// - an active tab that is not in its space is replaced by the first tab of
    ///   `pinned ++ tabs` (or none if the space is empty);
    /// - a split whose tabs are missing or the same, or whose ratio is not a number, is cleared;
    ///   its ratio is clamped to 0.2–0.8;
    /// - a storage id that is not a UUID (it names a folder) or that was seen before is replaced
    ///   by a new one: a separate space never shares another's logins (#10);
    /// - remembered answers about camera and microphone without a storage in use, for something that
    ///   is no web origin, or for a site seen before are dropped;
    /// - a site without blocking that is no [`crate::shield_site`] or was seen before is dropped;
    /// - an extension whose folder is no full path, has a comma or was seen before is dropped.
    fn sanitize(&mut self) {
        let mut space_ids = HashSet::new();
        self.spaces.retain(|s| space_ids.insert(s.id.clone()));
        let mut storages = HashSet::new();
        for id in self
            .spaces
            .iter_mut()
            .filter_map(|s| s.storage.as_mut())
            .chain(&mut self.shared_storage)
        {
            let valid = uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == *id);
            if !valid || !storages.insert(id.clone()) {
                *id = new_id();
            }
        }
        let mut tab_ids = HashSet::new();
        for space in &mut self.spaces {
            for list in [&mut space.pinned, &mut space.tabs] {
                list.retain(|t| tab_ids.insert(t.id.clone()));
                for tab in list.iter_mut() {
                    tab.url = loadable_url(&tab.url).unwrap_or_else(|| "about:blank".into());
                    if tab.favicon.as_deref().is_some_and(|f| {
                        !f.get(..11)
                            .is_some_and(|p| p.eq_ignore_ascii_case("data:image/"))
                    }) {
                        tab.favicon = None;
                    }
                }
            }
            let mut mark_ids = HashSet::new();
            Arc::make_mut(&mut space.bookmarks).retain_mut(|b| {
                match loadable_url(&b.url).filter(|u| is_web_url(u)) {
                    Some(url) if mark_ids.insert(b.id.clone()) => {
                        b.url = url;
                        true
                    }
                    _ => false,
                }
            });
            if check_color(&space.color).is_err() {
                space.color = DEFAULT_COLOR.into();
            }
            let has = |id: &str| space.pinned.iter().chain(&space.tabs).any(|t| t.id == id);
            if !space.active_tab_id.as_deref().is_some_and(has) {
                space.active_tab_id = space
                    .pinned
                    .iter()
                    .chain(&space.tabs)
                    .next()
                    .map(|t| t.id.clone());
            }
            let split_ok = space.split.as_ref().is_some_and(|s| {
                has(&s.left) && has(&s.right) && s.left != s.right && s.ratio.is_finite()
            });
            if split_ok {
                if let Some(split) = &mut space.split {
                    split.ratio = split.ratio.clamp(0.2, 0.8);
                }
            } else {
                space.split = None;
            }
        }
        if !self.has_space(&self.active_space_id)
            && let Some(first) = self.spaces.first()
        {
            self.active_space_id = first.id.clone();
        }
        self.sanitize_extensions();
        self.drop_unused_site_devices();
        let mut off = HashSet::new();
        self.shield.off_sites.retain(|s| {
            crate::shield_site(&format!("http://{s}")).as_ref() == Some(s) && off.insert(s.clone())
        });
        let mut sites = HashSet::new();
        self.site_devices.retain(|s| {
            is_web_url(&s.origin)
                && origin(&s.origin) == s.origin
                && sites.insert((s.storage.clone(), s.origin.clone()))
        });
    }
}

/// Writes `bytes` to `path` atomically: a new temp file next to it (0600 on Unix), fsynced, then
/// renamed over `path`.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::rename(write_temp(path, bytes)?, path)
}

/// The first half of [`write_atomic`]: returns the temp file.
pub(crate) fn write_temp(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let tmp = with_suffix(path, ".tmp");
    // A leftover temp file would keep its mode: start from a new one.
    match fs::remove_file(&tmp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&tmp)?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(tmp)
}

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    name.into()
}
