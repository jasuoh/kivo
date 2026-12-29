//! Persisting the state as the session file (JSON).

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::apply::{DEFAULT_COLOR, check_color, new_id};
use crate::input::{is_web_url, loadable_url, origin};
use crate::types::State;

impl State {
    /// Writes the state as JSON to `path` atomically: a temp file next to it, then a rename.
    /// On Unix the file is readable only by the user (0600): it lists every open tab.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        // The parent directory is not fsynced after the rename, so a crash right after a save
        // may bring back the previous session file. That is acceptable: it is complete, only
        // one change older.
        write_atomic(path, &serde_json::to_vec_pretty(self)?)
    }

    /// Reads the state from `path`. A missing file gives the default state
    /// with the onboarding open. A corrupt file
    /// (not valid JSON, no spaces, or an unknown active space) gives the same and
    /// is moved to `<path>.bak`. Other I/O errors are returned.
    ///
    /// The file is not trusted: stale references, duplicate ids, invalid colours and tab URLs
    /// that are not `http(s)` or `about:blank` are repaired (see `sanitize`).
    pub fn load(path: &Path) -> io::Result<State> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(first_run()),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => String::new(),
            Err(e) => return Err(e),
        };
        match serde_json::from_str::<State>(&text) {
            Ok(mut state) if state.spaces.iter().any(|s| s.id == state.active_space_id) => {
                state.sanitize();
                Ok(state)
            }
            _ => {
                fs::rename(path, with_suffix(path, ".bak"))?;
                Ok(first_run())
            }
        }
    }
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
    /// - an active tab that is not in its space is replaced by the first tab of
    ///   `pinned ++ tabs` (or none if the space is empty);
    /// - a split whose tabs are missing or the same, or whose ratio is not a number, is cleared;
    ///   its ratio is clamped to 0.2–0.8;
    /// - a storage id that is not a UUID (it names a folder) or that was seen before is replaced
    ///   by a new one: a separate space never shares another's logins (#10);
    /// - remembered answers about camera and microphone without a storage in use, for something that
    ///   is no web origin, or for a site seen before are dropped;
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
        self.sanitize_extensions();
        self.drop_unused_site_devices();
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
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    name.into()
}
