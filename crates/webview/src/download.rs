//! Downloads (#100, decision 0007): one download per user gesture, saved under a safe, unique
//! name in the folder the app chose, never opened. Off until [`enable_downloads`] is called.
//! Events go to one app-wide channel, not to a page's, so a download outlives its tab's view.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Instant;

use browser_model::downloads::{
    Download, DownloadState, GestureGate, safe_file_name, unique_file_name,
};
use cef::*;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

/// What the download handler reports to the app.
#[derive(Clone, Debug)]
pub enum DownloadEvent {
    /// A download was accepted and is saved to `download.path`.
    Started(Download),
    Updated {
        id: u32,
        state: DownloadState,
    },
    /// A page tried to download without a fresh user gesture: refused. `origin` is the origin
    /// of the page's main frame (from CEF, not from the page).
    Blocked {
        origin: String,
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
/// Paths handed to running downloads: not free for another one even before the file exists.
static RESERVED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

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
    if let Some(callback) = lock(&RUNNING).get(&id) {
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
    browser_model::origin(&url)
}

/// Reserves a free path for `suggested` in `dir`.
fn reserve_path(dir: &Path, suggested: &str) -> Option<PathBuf> {
    let mut reserved = lock(&RESERVED);
    let name = unique_file_name(&safe_file_name(suggested), |n| {
        let p = dir.join(n);
        reserved.contains(&p) || p.symlink_metadata().is_ok()
    })?;
    let path = dir.join(name);
    reserved.insert(path.clone());
    Some(path)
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
            if lock(&self.gesture).allow_download(Instant::now()) {
                return 1;
            }
            let origin = page_origin(browser);
            eprintln!("webview: download without a user gesture refused ({origin})");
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
            let Some(path) = reserve_path(&enabled.dir, &suggested) else {
                return 0;
            };
            // The file's own origin; the page's for opaque ones (`data:`).
            let url = CefString::from(&item.url()).to_string();
            let mut origin = browser_model::origin(&url);
            if origin == url {
                origin = page_origin(browser);
            }
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            send(DownloadEvent::Started(Download::new(
                item.id(),
                &name.unwrap_or_default(),
                &origin,
                path.clone(),
            )));
            callback.cont(Some(&CefString::from(path.to_string_lossy().as_ref())), 0);
            1
        }

        fn on_download_updated(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>,
        ) {
            let Some(item) = download_item else { return };
            let id = item.id();
            let state = state_of(item);
            if state.is_finished() {
                lock(&RUNNING).remove(&id);
                let path = PathBuf::from(CefString::from(&item.full_path()).to_string());
                if state == DownloadState::Complete {
                    strip_exec(&path);
                }
                lock(&RESERVED).remove(&path);
            } else if let Some(callback) = callback {
                lock(&RUNNING).insert(id, callback.clone());
            }
            send(DownloadEvent::Updated { id, state });
        }
    }
}
