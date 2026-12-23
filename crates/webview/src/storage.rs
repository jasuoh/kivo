//! Where pages keep cookies, site data, cache and permissions: one CEF request context per
//! storage (#10). `None` is the global context; an id is a space's own folder in the profile.
//! Popups inherit their opener's context from CEF.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};

use cef::{
    Browser, CefString, ContentSettingTypes, ContentSettingValues, Frame, ImplCookieManager,
    ImplRequestContext, ImplRequestContextHandler, Request, RequestContext, RequestContextHandler,
    RequestContextSettings, ResourceRequestHandler, WrapRequestContextHandler, rc::Rc as _,
    request_context_cef_create_context_shared, request_context_create_context,
    request_context_get_global_context, wrap_request_context_handler,
};

use crate::shield::worker_requests;
use crate::{profile, runtime};

/// Chromium keeps the global context's data in `Default`; `profile` is the path we configure.
const SHARED_DIRS: [&str; 2] = ["Default", "profile"];

/// Suffix of the marker file next to a folder that is to be deleted.
const DELETE: &str = ".delete";

/// Creates a browser in the context (`None`: the global one). Not called at all when the
/// storage was deleted meanwhile.
type Waiter = Box<dyn FnOnce(Result<Option<RequestContext>, ()>) + Send>;

enum Context {
    /// CEF is still opening it (kept alive here); these pages wait for it.
    Opening(Option<RequestContext>, Vec<Waiter>),
    Ready(RequestContext),
}

/// The global context.
enum Shared {
    /// Its hardening preferences are not checked yet; these pages wait for it.
    Opening(Vec<Waiter>),
    Ready,
    /// A hardening preference does not hold: no page opens in it.
    Blocked,
}

struct Storages {
    root: PathBuf,
    shared: Shared,
    contexts: HashMap<String, Context>,
    /// Keeps [`SharedContextHandler`] alive ([`watch_shared_workers`]).
    shared_workers: Option<RequestContext>,
}

static STORAGES: Mutex<Option<Storages>> = Mutex::new(None);

fn storages() -> MutexGuard<'static, Option<Storages>> {
    STORAGES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The folder of a space's storage. Chromium keeps a profile on disk only if its folder is a
/// direct child of the root.
fn dir_name(id: &str) -> String {
    format!("space-{id}")
}

/// Before CEF starts: remembers the profile and deletes what [`delete_storage`] left for later.
pub(crate) fn open(root: &Path) {
    remove_marked(root);
    *storages() = Some(Storages {
        root: root.to_owned(),
        shared: Shared::Opening(Vec::new()),
        contexts: HashMap::new(),
        shared_workers: None,
    });
}

/// Puts the shield on the service workers of the global context, once it exists. CEF takes no
/// handler for that context itself, but asks the handler of any context with the same storage
/// about a request without a page: this one, which no page uses.
pub(crate) fn watch_shared_workers() {
    let shared = request_context_get_global_context().and_then(|mut global| {
        let mut handler = SharedContextHandler::new();
        request_context_cef_create_context_shared(Some(&mut global), Some(&mut handler))
    });
    if shared.is_none() {
        eprintln!("webview: requests of service workers are not checked by the shield");
    }
    if let Some(all) = storages().as_mut() {
        all.shared_workers = shared;
    }
}

/// Before `cef::shutdown`: lets go of every context. Returns the profile for [`remove_marked`].
pub(crate) fn close() -> Option<PathBuf> {
    // Taken out first: dropping a context may call back into this module.
    let taken = storages().take();
    taken.map(|s| s.root)
}

/// Calls `waiter` with the context of `storage` once its hardening preferences are applied, or
/// with an error if that is impossible: no page may run without them.
pub(crate) fn with_context(storage: Option<&str>, waiter: Waiter) {
    let mut guard = storages();
    let Some(all) = guard.as_mut() else {
        drop(guard);
        return waiter(Err(()));
    };
    let Some(id) = storage else {
        let context = match &mut all.shared {
            Shared::Opening(waiters) => return waiters.push(waiter),
            Shared::Ready => Ok(None),
            Shared::Blocked => Err(()),
        };
        drop(guard);
        return waiter(context);
    };
    match all.contexts.get_mut(id) {
        Some(Context::Ready(context)) => {
            let context = context.clone();
            drop(guard);
            return waiter(Ok(Some(context)));
        }
        Some(Context::Opening(_, waiters)) => return waiters.push(waiter),
        None => {}
    }
    let dir = all.root.join(dir_name(id));
    all.contexts
        .insert(id.to_owned(), Context::Opening(None, vec![waiter]));
    // CEF may call back before it returns.
    drop(guard);
    let created = profile::create_private_dir(&dir)
        .map_err(|e| eprintln!("webview: cannot create {}: {e}", dir.display()))
        .ok()
        .and_then(|()| {
            let settings = RequestContextSettings {
                cache_path: CefString::from(dir.to_string_lossy().as_ref()),
                ..Default::default()
            };
            let mut handler = SpaceContextHandler::new(id.to_owned());
            request_context_create_context(Some(&settings), Some(&mut handler))
        });
    match created {
        Some(context) => {
            if let Some(Context::Opening(held, _)) =
                storages().as_mut().and_then(|all| all.contexts.get_mut(id))
            {
                *held = Some(context);
            }
        }
        None => ready(id, None),
    }
}

/// The global context has its hardening preferences (`hold`) or not: the waiting pages open or
/// stay closed, and so does every later one.
pub(crate) fn shared_ready(hold: bool) {
    let (state, context) = if hold {
        (Shared::Ready, Ok(None))
    } else {
        eprintln!("webview: the shared storage is not usable: its pages stay closed");
        (Shared::Blocked, Err(()))
    };
    let before = match storages().as_mut() {
        Some(all) => std::mem::replace(&mut all.shared, state),
        None => return,
    };
    if let Shared::Opening(waiters) = before {
        for waiter in waiters {
            waiter(context.clone());
        }
    }
}

/// Whether the pages of the shared storage stay closed because a hardening preference does not
/// hold in it.
pub fn shared_storage_blocked() -> bool {
    storages()
        .as_ref()
        .is_some_and(|all| matches!(all.shared, Shared::Blocked))
}

/// CEF opened the context of `id` (`None`: it failed): the waiting pages get it.
fn ready(id: &str, context: Option<RequestContext>) {
    let opening = {
        let mut guard = storages();
        let Some(all) = guard.as_mut() else { return };
        // Gone: deleted while it was opening.
        let Some(opening) = all.contexts.remove(id) else {
            return;
        };
        if let Some(context) = &context {
            all.contexts
                .insert(id.to_owned(), Context::Ready(context.clone()));
        }
        opening
    };
    if let Context::Opening(_, waiters) = opening {
        for waiter in waiters {
            waiter(context.clone().map(Some).ok_or(()));
        }
    }
}

wrap_request_context_handler! {
    struct SpaceContextHandler {
        id: String,
    }

    impl RequestContextHandler {
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            if runtime::SHUTTING_DOWN.load(Ordering::SeqCst) {
                return;
            }
            let context = context.map(|c| c.clone()).filter(runtime::apply_space_prefs);
            if context.is_none() {
                eprintln!("webview: a space's storage is not usable: its pages stay closed");
            }
            ready(&self.id, context);
        }

        fn resource_request_handler(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            worker_requests(browser, request_initiator)
        }
    }
}

wrap_request_context_handler! {
    struct SharedContextHandler;

    impl RequestContextHandler {
        fn resource_request_handler(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            worker_requests(browser, request_initiator)
        }
    }
}

/// Deletes a storage no space uses any more: its cookies now, its folder when the browser quits
/// (or at the next start), because Chromium has it open. Close its pages first and never use
/// the storage again. An error means the folder will stay.
pub fn delete_storage(storage: Option<&str>) -> io::Result<()> {
    let (root, context) = {
        let mut guard = storages();
        let all = guard
            .as_mut()
            .ok_or_else(|| io::Error::other("the browser is not running"))?;
        let context = storage.and_then(|id| all.contexts.remove(id));
        (all.root.clone(), context)
    };
    let marked = mark(&root, storage);
    let context = match (storage, context) {
        (None, _) => request_context_get_global_context(),
        (_, Some(Context::Ready(context) | Context::Opening(Some(context), _))) => Some(context),
        _ => None,
    };
    if let Some(cookies) = context.and_then(|c| c.cookie_manager(None)) {
        cookies.delete_cookies(None, None, None);
    }
    marked
}

/// Sets whether `origin` may show notifications in `storage`; `None`: it has to ask. Chromium keeps
/// its own copy of the answer in the profile, and this makes it follow the session's. It also counts
/// prompts closed without an answer and then blocks the site for days, unseen: that starts again at 0.
pub fn set_notifications(storage: Option<&str>, origin: &str, allowed: Option<bool>) {
    let origin = origin.to_owned();
    let value = match allowed {
        Some(true) => ContentSettingValues::ALLOW,
        Some(false) => ContentSettingValues::BLOCK,
        None => ContentSettingValues::DEFAULT,
    };
    with_context(
        storage,
        Box::new(move |context| {
            let Ok(context) = context else { return };
            if let Some(context) = context.or_else(request_context_get_global_context) {
                let origin = CefString::from(origin.as_str());
                let kind = ContentSettingTypes::NOTIFICATIONS;
                context.set_content_setting(Some(&origin), Some(&origin), kind, value);
                let count = ContentSettingTypes::PERMISSION_AUTOBLOCKER_DATA;
                context.set_website_setting(Some(&origin), Some(&origin), count, None);
            }
        }),
    );
}

fn mark(root: &Path, storage: Option<&str>) -> io::Result<()> {
    let dirs = match storage {
        Some(id) => vec![dir_name(id)],
        None => SHARED_DIRS.map(str::to_owned).to_vec(),
    };
    for dir in dirs {
        std::fs::File::create(root.join(dir + DELETE))?.sync_all()?;
    }
    Ok(())
}

/// Deletes the marked folders, and a marker only after its folder: what fails is tried again at
/// the next start. Does nothing while another instance runs on the profile.
pub(crate) fn remove_marked(root: &Path) {
    if profile::in_use(root, "kivo") {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(dir) = name.to_str().and_then(|n| n.strip_suffix(DELETE)) else {
            continue;
        };
        if !dir.starts_with("space-") && !SHARED_DIRS.contains(&dir) {
            continue;
        }
        let removed = match std::fs::remove_dir_all(root.join(dir)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
        if let Err(e) = removed.and_then(|()| std::fs::remove_file(entry.path())) {
            eprintln!("webview: cannot delete the site data in {dir}: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("kivo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["Default", "profile", "space-a", "space-b", "WidevineCdm"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("Cookies"), "login").unwrap();
        }
        root
    }

    fn left(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Asks for the shared storage; the receiver gets whether the page may open.
    fn ask_shared() -> std::sync::mpsc::Receiver<bool> {
        let (tx, rx) = std::sync::mpsc::channel();
        with_context(
            None,
            Box::new(move |context| tx.send(context.is_ok()).unwrap()),
        );
        rx
    }

    /// The tests of the shared storage use the one [`STORAGES`] of the process: one at a time.
    static ONE_PROFILE: Mutex<()> = Mutex::new(());

    #[test]
    fn shared_pages_wait_for_the_hardening_check_and_follow_its_result() {
        let _one = ONE_PROFILE.lock().unwrap_or_else(|e| e.into_inner());
        let root = profile("shared");
        for hold in [false, true] {
            open(&root);
            let waiting = ask_shared();
            assert!(waiting.try_recv().is_err(), "opened before the check");
            shared_ready(hold);
            assert_eq!(waiting.try_recv(), Ok(hold));
            assert_eq!(ask_shared().try_recv(), Ok(hold), "a later page");
            assert_eq!(shared_storage_blocked(), !hold);
        }
        close();
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_preference_that_does_not_hold_keeps_shared_pages_closed() {
        let _one = ONE_PROFILE.lock().unwrap_or_else(|e| e.into_inner());
        let _ = cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0);
        let root = profile("unhardened");
        open(&root);
        let waiting = ask_shared();
        // No context to set the preferences in: none of them holds.
        runtime::open_shared_storage(None);
        assert_eq!(waiting.try_recv(), Ok(false));
        assert!(shared_storage_blocked());
        close();
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_marked_storages_are_deleted() {
        let root = profile("marked");
        remove_marked(&root);
        assert_eq!(left(&root).len(), 5, "nothing is marked");

        mark(&root, Some("a")).unwrap();
        // Not a storage: a marker never deletes anything else.
        std::fs::write(root.join("WidevineCdm.delete"), "").unwrap();
        remove_marked(&root);
        assert_eq!(
            left(&root),
            [
                "Default",
                "WidevineCdm",
                "WidevineCdm.delete",
                "profile",
                "space-b"
            ]
        );

        mark(&root, None).unwrap();
        remove_marked(&root);
        assert_eq!(
            left(&root),
            ["WidevineCdm", "WidevineCdm.delete", "space-b"]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_second_launch_deletes_nothing_under_the_running_browser() {
        let root = profile("running");
        mark(&root, Some("a")).unwrap();
        let exe = root.join("kivo");
        std::fs::copy("/bin/sleep", &exe).unwrap();
        let mut running = std::process::Command::new(&exe).arg("60").spawn().unwrap();
        std::os::unix::fs::symlink(format!("host-{}", running.id()), root.join("SingletonLock"))
            .unwrap();
        remove_marked(&root);
        let kept = root.join("space-a").exists();
        running.kill().unwrap();
        running.wait().unwrap();
        assert!(kept);
        remove_marked(&root);
        assert!(!root.join("space-a").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
