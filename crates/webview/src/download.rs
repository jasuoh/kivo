//! Downloads (#100, decision 0007): one download per user gesture, saved under a safe, unique
//! name in the folder the app chose, never opened. Off until [`enable_downloads`] is called.
//! Events go to one app-wide channel, not to a page's, so a download outlives its tab's view.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cef::*;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use suvo_model::downloads::{
    Download, DownloadState, GestureGate, part_path, safe_file_name, unique_download_name,
    unique_file_name,
};

use crate::log::address;

/// What the download handler reports to the app.
#[derive(Clone, Debug)]
pub enum DownloadEvent {
    /// A download was accepted and is saved to `download.path`. `browser` is the CEF browser it
    /// belongs to ([`crate::Page::id`]) and ends with.
    Started {
        download: Download,
        browser: Option<i32>,
    },
    Updated {
        id: u32,
        state: DownloadState,
    },
    /// A page tried to download without a fresh user gesture: refused. `origin` is the origin
    /// of the page's main frame (from CEF, not from the page).
    Blocked {
        origin: String,
    },
    /// The finished file got another name than announced: the planned one was taken meanwhile.
    Moved {
        id: u32,
        path: PathBuf,
    },
}

struct Enabled {
    dir: PathBuf,
    tx: UnboundedSender<DownloadEvent>,
}

static ENABLED: OnceLock<Enabled> = OnceLock::new();
/// Cancel handles of running downloads, by id.
static RUNNING: LazyLock<Mutex<HashMap<u32, DownloadItemCallback>>> =
    LazyLock::new(Default::default);
/// Final paths of running downloads, by id: not free for another one before the file exists.
/// The data goes to `<path>.part` ([`part_path`]) until the download completes.
static TARGETS: LazyLock<Mutex<HashMap<u32, PathBuf>>> = LazyLock::new(Default::default);
/// The CEF browser each running download belongs to, by id: it ends with that browser.
static OWNERS: LazyLock<Mutex<HashMap<u32, i32>>> = LazyLock::new(Default::default);

/// The id Suvo gives each download of one page, by CEF's: CEF counts per storage, so downloads of two
/// spaces with their own logins can have the same one.
pub(crate) type DownloadIds = std::sync::Arc<Mutex<HashMap<u32, u32>>>;

/// A download that Chromium starts over keeps its id.
fn new_id(ids: &DownloadIds, cef_id: u32) -> u32 {
    static LAST: AtomicU32 = AtomicU32::new(0);
    *lock(ids)
        .entry(cef_id)
        .or_insert_with(|| LAST.fetch_add(1, Ordering::Relaxed) + 1)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Receives [`DownloadEvent`]s ([`enable_downloads`]).
pub struct DownloadEvents(UnboundedReceiver<DownloadEvent>);

impl DownloadEvents {
    pub async fn next(&mut self) -> Option<DownloadEvent> {
        futures::StreamExt::next(&mut self.0).await
    }
}

/// Turns downloads on, saving into `dir` (created when the first download starts). Returns the
/// event receiver; `None` if downloads were already enabled.
pub fn enable_downloads(dir: PathBuf) -> Option<DownloadEvents> {
    let (tx, rx) = unbounded();
    ENABLED
        .set(Enabled { dir, tx })
        .ok()
        .map(|_| DownloadEvents(rx))
}

/// Cancels a running download; nothing happens for a finished or unknown id.
pub fn cancel_download(id: u32) {
    // Not under the lock: CEF may report the cancel at once, which takes the lock again.
    let callback = lock(&RUNNING).get(&id).cloned();
    if let Some(callback) = callback {
        callback.cancel();
    }
}

fn send(event: DownloadEvent) {
    if let Some(enabled) = ENABLED.get() {
        let _ = enabled.tx.unbounded_send(event);
    }
}

fn page_origin(browser: Option<&mut Browser>) -> String {
    let url = browser
        .and_then(|b| b.main_frame())
        .map(|f| CefString::from(&f.url()).to_string())
        .unwrap_or_default();
    suvo_model::origin(&url)
}

/// Whether one of the running downloads writes to `path`, now or when it is complete.
fn is_planned(path: &Path, targets: &HashMap<u32, PathBuf>) -> bool {
    targets.values().any(|t| t == path || part_path(t) == path)
}

/// A free final path for `name` in `dir`: no file, no `.part` file, not planned by another
/// running download.
fn free_path(dir: &Path, name: &str, targets: &HashMap<u32, PathBuf>) -> Option<PathBuf> {
    let name = unique_download_name(name, |n| {
        let p = dir.join(n);
        is_planned(&p, targets) || p.symlink_metadata().is_ok()
    })?;
    Some(dir.join(name))
}

/// Ends a download whose final path is `target`; `others` are the final paths of the other
/// running downloads. A complete download's `.part` file moves to `target`, or to the next free
/// name if `target` was taken meanwhile; it never replaces a file. Cancelled or failed: the
/// `.part` file is deleted. Returns the end state (`Failed` if the move failed) and where the
/// file is: if the move failed, the `.part` file stays and is reported, never deleted.
fn finish(
    target: &Path,
    state: DownloadState,
    others: &HashMap<u32, PathBuf>,
) -> (DownloadState, PathBuf) {
    let part = part_path(target);
    if state != DownloadState::Complete {
        let _ = std::fs::remove_file(&part);
        return (state, target.to_path_buf());
    }
    match move_part(&part, target, others) {
        Ok(dest) => {
            strip_exec(&dest);
            (DownloadState::Complete, dest)
        }
        Err(e) => {
            eprintln!(
                "webview: could not finish download {}: {e}",
                target.display()
            );
            (DownloadState::Failed, part)
        }
    }
}

/// Claims a free name with an exclusive create (works on every file system, unlike hard
/// links), then renames the `.part` file over that empty placeholder.
fn move_part(
    part: &Path,
    target: &Path,
    others: &HashMap<u32, PathBuf>,
) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    let dir = target
        .parent()
        .ok_or_else(|| Error::from(ErrorKind::InvalidInput))?;
    let name = target
        .file_name()
        .ok_or_else(|| Error::from(ErrorKind::InvalidInput))?
        .to_string_lossy()
        .into_owned();
    for _ in 0..3 {
        let free = unique_file_name(&name, |n| {
            let p = dir.join(n);
            p.symlink_metadata().is_ok()
                || is_planned(&p, others)
                || (p != target && part_path(&p).symlink_metadata().is_ok())
        });
        let dest = dir.join(free.ok_or_else(|| Error::from(ErrorKind::AlreadyExists))?);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
        {
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
        return match std::fs::rename(part, &dest) {
            Ok(()) => Ok(dest),
            Err(e) => {
                let _ = std::fs::remove_file(&dest);
                Err(e)
            }
        };
    }
    Err(Error::from(ErrorKind::AlreadyExists))
}

/// Cancels every running download and deletes its `.part` file; call before CEF shuts down. Returns
/// those files, to delete again after it: until then one can still come ([`delete_late_part`]).
pub(crate) fn cancel_all_downloads() -> Vec<PathBuf> {
    let running: Vec<DownloadItemCallback> = lock(&RUNNING).drain().map(|(_, c)| c).collect();
    for callback in running {
        callback.cancel();
    }
    let targets = std::mem::take(&mut *lock(&TARGETS));
    let parts: Vec<PathBuf> = targets.values().map(|target| part_path(target)).collect();
    delete_files(&parts);
    parts
}

pub(crate) fn delete_files(files: &[PathBuf]) {
    for file in files {
        let _ = std::fs::remove_file(file);
    }
}

/// Whether a download of this CEF browser is running.
pub(crate) fn is_downloading(browser: i32) -> bool {
    lock(&OWNERS).values().any(|owner| *owner == browser)
}

/// Ends the downloads of a browser that is gone. Chromium cancels them with it but reports
/// nothing, so the list would show them as running for ever.
pub(crate) fn browser_closed(browser: i32) {
    let ended: Vec<u32> = lock(&OWNERS)
        .extract_if(|_, owner| *owner == browser)
        .map(|(id, _)| id)
        .collect();
    for id in ended {
        lock(&RUNNING).remove(&id);
        let target = lock(&TARGETS).get(&id).cloned();
        if let Some(target) = target {
            finish(&target, DownloadState::Cancelled, &HashMap::new());
            let state = DownloadState::Cancelled;
            send(DownloadEvent::Updated { id, state });
            std::thread::spawn(move || delete_late_part(id, &target));
        }
    }
}

/// Chromium can still be giving a small, complete download its `.part` name when the browser
/// closes, and says nothing about it: deletes that file when it comes. The name stays taken in
/// [`TARGETS`] meanwhile, so no other download's file is deleted, and quitting deletes it too.
fn delete_late_part(id: u32, target: &Path) {
    const LAST: u64 = 2000;
    for wait in [50, 200, 750, LAST] {
        std::thread::sleep(Duration::from_millis(wait));
        let mut targets = lock(&TARGETS);
        if targets.get(&id).is_none_or(|t| t != target) {
            return;
        }
        let _ = std::fs::remove_file(part_path(target));
        if wait == LAST {
            targets.remove(&id);
        }
    }
}

/// Clears execute bits on a finished file (Chromium does not set them; a belt for the braces).
fn strip_exec(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.is_file()
        && meta.permissions().mode() & 0o111 != 0
    {
        let mode = meta.permissions().mode() & !0o111;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
}

fn state_of(item: &DownloadItem) -> DownloadState {
    if item.is_complete() == 1 {
        DownloadState::Complete
    } else if item.is_canceled() == 1 {
        DownloadState::Cancelled
    } else if item.is_interrupted() == 1 {
        DownloadState::Failed
    } else {
        DownloadState::InProgress {
            received: item.received_bytes().max(0) as u64,
            total: (item.total_bytes() > 0).then(|| item.total_bytes() as u64),
        }
    }
}

wrap_download_handler! {
    pub(crate) struct PageDownloads {
        gesture: std::sync::Arc<Mutex<GestureGate>>,
        ids: DownloadIds,
    }

    impl DownloadHandler {
        fn can_download(
            &self,
            browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> i32 {
            if ENABLED.get().is_none() {
                return 0;
            }
            if lock(&self.gesture).allow(Instant::now()) {
                return 1;
            }
            let origin = page_origin(browser);
            eprintln!("webview: download without a user gesture refused: {}", address(&origin));
            send(DownloadEvent::Blocked { origin });
            0
        }

        fn on_before_download(
            &self,
            browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 {
            let (Some(enabled), Some(item), Some(callback)) =
                (ENABLED.get(), download_item, callback)
            else {
                return 0;
            };
            let suggested = suggested_name.map(|s| s.to_string()).unwrap_or_default();
            if let Err(e) = std::fs::create_dir_all(&enabled.dir) {
                eprintln!("webview: no download folder {}: {e}", enabled.dir.display());
                return 0;
            }
            let id = new_id(&self.ids, item.id());
            let path = {
                let mut targets = lock(&TARGETS);
                // Asked under the lock: `cancel_all_downloads` empties the list after the flag is
                // set, and nobody would delete the `.part` file of a download added later.
                if crate::runtime::SHUTTING_DOWN.load(Ordering::SeqCst) {
                    return 0;
                }
                let Some(path) = free_path(&enabled.dir, &safe_file_name(&suggested), &targets)
                else {
                    return 0;
                };
                targets.insert(id, path.clone());
                path
            };
            let owner = browser.as_ref().map(|b| b.identifier());
            if let Some(owner) = owner {
                lock(&OWNERS).insert(id, owner);
            }
            // The file's own origin; the page's for opaque ones (`data:`).
            let url = CefString::from(&item.url()).to_string();
            let mut origin = suvo_model::origin(&url);
            if origin == url {
                origin = page_origin(browser);
            }
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            send(DownloadEvent::Started {
                download: Download::new(
                    id,
                    &name.unwrap_or_default(),
                    &origin,
                    path.clone(),
                ),
                browser: owner,
            });
            let part = part_path(&path);
            callback.cont(Some(&CefString::from(part.to_string_lossy().as_ref())), 0);
            1
        }

        fn on_download_updated(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>,
        ) {
            let Some(item) = download_item else { return };
            // CEF can report a download before `on_before_download`: nobody knows it yet.
            let Some(id) = lock(&self.ids).get(&item.id()).copied() else { return };
            let mut state = state_of(item);
            if state.is_finished() {
                lock(&self.ids).remove(&item.id());
                lock(&RUNNING).remove(&id);
                lock(&OWNERS).remove(&id);
                // Take the entry first: the guard must not live while `finish` runs.
                let target = lock(&TARGETS).remove(&id);
                if let Some(target) = target {
                    let others = lock(&TARGETS).clone();
                    let (end, path) = finish(&target, state, &others);
                    if path != target {
                        send(DownloadEvent::Moved { id, path });
                    }
                    state = end;
                }
            } else if let Some(callback) = callback {
                lock(&RUNNING).insert(id, callback.clone());
            }
            send(DownloadEvent::Updated { id, state });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("webview-dl-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_complete_download_moves_to_its_free_final_name() {
        let dir = temp_dir("free");
        let target = dir.join("a.pdf");
        std::fs::write(part_path(&target), b"data").unwrap();
        let (state, path) = finish(&target, DownloadState::Complete, &HashMap::new());
        assert_eq!((state, path), (DownloadState::Complete, target.clone()));
        assert_eq!(names(&dir), ["a.pdf"]);
        assert_eq!(std::fs::read(&target).unwrap(), b"data");
    }

    #[test]
    fn a_name_taken_meanwhile_is_never_overwritten() {
        let dir = temp_dir("taken");
        let target = dir.join("a.pdf");
        std::fs::write(part_path(&target), b"new").unwrap();
        std::fs::write(&target, b"old").unwrap();
        // Another running download plans "a (1).pdf".
        let others = HashMap::from([(9, dir.join("a (1).pdf"))]);
        let (state, path) = finish(&target, DownloadState::Complete, &others);
        assert_eq!(
            (state, path),
            (DownloadState::Complete, dir.join("a (2).pdf"))
        );
        assert_eq!(names(&dir), ["a (2).pdf", "a.pdf"]);
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn a_failed_move_keeps_nothing_half_done() {
        // No .part to move (stands in for a move error): reported as failed, no empty
        // placeholder left behind under the final name.
        let dir = temp_dir("nopart");
        let target = dir.join("a.pdf");
        let (state, _) = finish(&target, DownloadState::Complete, &HashMap::new());
        assert_eq!(state, DownloadState::Failed);
        assert!(names(&dir).is_empty());
    }

    #[test]
    fn a_closed_browser_ends_only_its_own_downloads() {
        let dir = temp_dir("closed");
        let (mine, other) = (dir.join("mine.bin"), dir.join("other.bin"));
        for (id, browser, target) in [(901, 71, &mine), (902, 72, &other)] {
            std::fs::write(part_path(target), b"half").unwrap();
            lock(&TARGETS).insert(id, target.clone());
            lock(&OWNERS).insert(id, browser);
        }
        assert!(is_downloading(71));
        browser_closed(71);
        assert!(!is_downloading(71));
        assert!(is_downloading(72));
        assert_eq!(names(&dir), ["other.bin.part"]);
        assert_eq!(
            lock(&TARGETS).get(&901),
            Some(&mine),
            "see delete_late_part"
        );
        browser_closed(72);
    }

    #[test]
    fn cancel_and_failure_delete_the_part_file() {
        for end in [DownloadState::Cancelled, DownloadState::Failed] {
            let dir = temp_dir("cancel");
            let target = dir.join("a.pdf");
            std::fs::write(part_path(&target), b"half").unwrap();
            let (state, _) = finish(&target, end.clone(), &HashMap::new());
            assert_eq!(state, end);
            assert!(names(&dir).is_empty());
        }
    }

    #[test]
    fn a_part_file_that_comes_after_its_browser_closed_is_deleted_too() {
        let dir = temp_dir("late-part");
        let (target, id) = (dir.join("a.bin"), u32::MAX);
        lock(&TARGETS).insert(id, target.clone());
        lock(&OWNERS).insert(id, i32::MAX);
        browser_closed(i32::MAX);
        let part = part_path(&target);
        std::fs::write(&part, "all of it").unwrap();
        let start = Instant::now();
        while part.exists() && start.elapsed().as_secs() < 5 {
            // Until then no other download gets the name: its file would be deleted.
            assert_ne!(
                free_path(&dir, "a.bin", &lock(&TARGETS)),
                Some(target.clone())
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!part.exists());
        while lock(&TARGETS).contains_key(&id) {
            assert!(start.elapsed().as_secs() < 10, "its name is free again");
            std::thread::sleep(Duration::from_millis(50));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_part_name_of_a_running_download_is_taken_too() {
        let dir = temp_dir("part-name");
        let targets = HashMap::from([(1, dir.join("a.bin"))]);
        let free = free_path(&dir, "a.bin.part", &targets).unwrap();
        assert_ne!(free, dir.join("a.bin.part"));
        // Nor when it finishes under a name that was free when it started.
        let target = dir.join("a.bin.part");
        std::fs::write(part_path(&target), "x").unwrap();
        let (state, path) = finish(&target, DownloadState::Complete, &targets);
        assert_eq!(state, DownloadState::Complete);
        assert_ne!(path, target);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn downloads_of_two_storages_with_the_same_id_stay_apart() {
        let (one, two) = (DownloadIds::default(), DownloadIds::default());
        let (first, second) = (new_id(&one, 1), new_id(&two, 1));
        assert_ne!(first, second);
        assert_eq!(new_id(&one, 1), first, "started over");
        assert_eq!(new_id(&two, 1), second);
    }
}
