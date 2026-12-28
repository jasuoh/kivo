//! Downloads one file for the app itself, not for a page (#82), through Chromium's network
//! stack: its certificate checks and the user's proxy apply. No cookies or logins are sent or
//! stored, nothing is cached and redirects are not followed. Runs only when the app calls
//! [`fetch`], which it does only for a user's command (decision 0003) or
//! while a switch of the user is on (#191).

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use cef::*;
use futures::channel::oneshot;

use crate::runtime::SHUTTING_DOWN;

/// The body of `url` (`https:` only). The error says why there is none, in words for the user:
/// not reachable, any status but 200, more than `max_bytes`, or not done after `timeout`.
/// Dropping the future cancels the request.
pub async fn fetch(url: &str, max_bytes: usize, timeout: Duration) -> Result<Vec<u8>, String> {
    if !allowed(url) {
        return Err("only https addresses are downloaded".into());
    }
    let (done, result) = oneshot::channel();
    let shared = Arc::new(Shared {
        url: url.to_owned(),
        max_bytes,
        state: Mutex::new(State {
            done: Some(done),
            ..State::default()
        }),
    });
    let _cancel = CancelOnDrop(shared.clone());
    {
        let mut running = lock(&RUNNING);
        running.retain(|r| r.strong_count() > 0);
        running.push(Arc::downgrade(&shared));
    }
    // CEF wants the request made, answered and cancelled on one of its own threads.
    post_task(ThreadId::UI, Some(&mut Start::new(shared.clone())));
    let delay = i64::try_from(timeout.as_millis()).unwrap_or(i64::MAX);
    post_delayed_task(ThreadId::UI, Some(&mut Cancel::new(shared, true)), delay);
    result.await.unwrap_or_else(|_| Err(FAILED.into()))
}

/// Cancels every running request; call before CEF shuts down.
pub(crate) fn cancel_all_fetches() {
    for shared in lock(&RUNNING).drain(..).filter_map(|r| r.upgrade()) {
        post_task(ThreadId::UI, Some(&mut Cancel::new(shared, false)));
    }
}

const FAILED: &str = "the connection failed";

static RUNNING: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `https:`; debug builds also take `http:` from this machine, for the local test server.
fn allowed(url: &str) -> bool {
    let Ok(url) = url::Url::parse(url) else {
        return false;
    };
    let loopback = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    url.scheme() == "https" || (cfg!(debug_assertions) && url.scheme() == "http" && loopback)
}

/// How a request ended.
#[derive(Clone, Copy)]
struct Outcome {
    success: bool,
    /// The HTTP status, 0 without an answer.
    status: i32,
    too_large: bool,
    timed_out: bool,
}

impl Outcome {
    fn result(self) -> Result<(), String> {
        if self.timed_out {
            Err("the server took too long".into())
        } else if self.too_large {
            Err("the file is too large".into())
        } else if !matches!(self.status, 0 | 200) {
            Err(format!("HTTP {}", self.status))
        } else if !self.success {
            // Also a body shorter than announced.
            Err(FAILED.into())
        } else {
            Ok(())
        }
    }
}

struct Shared {
    url: String,
    max_bytes: usize,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The running request, to cancel it.
    request: Option<Urlrequest>,
    body: Vec<u8>,
    too_large: bool,
    timed_out: bool,
    /// Taken when the request ended.
    done: Option<oneshot::Sender<Result<Vec<u8>, String>>>,
}

impl Shared {
    /// Ends the fetch with `result`; only the first call counts.
    fn finish(&self, result: Result<Vec<u8>, String>) {
        // The request holds its client, which holds `self`: dropping it here ends that cycle.
        let (request, done) = {
            let mut state = lock(&self.state);
            (state.request.take(), state.done.take())
        };
        drop(request);
        if let Some(done) = done {
            let _ = done.send(result);
        }
    }

    /// Cancels a running request (on CEF's UI thread). Without the lock: CEF may report the end
    /// at once.
    fn cancel(&self) {
        let request = lock(&self.state).request.clone();
        match request {
            Some(request) => request.cancel(),
            None => self.finish(Err(FAILED.into())),
        }
    }
}

struct CancelOnDrop(Arc<Shared>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if lock(&self.0.state).done.is_some() {
            post_task(ThreadId::UI, Some(&mut Cancel::new(self.0.clone(), false)));
        }
    }
}

wrap_task! {
    struct Start {
        shared: Arc<Shared>,
    }

    impl Task {
        fn execute(&self) {
            let shared = &self.shared;
            // Cancelled before it started, or the browser is quitting.
            if lock(&shared.state).done.is_none() || SHUTTING_DOWN.load(Ordering::SeqCst) {
                return shared.finish(Err(FAILED.into()));
            }
            let Some(mut request) = request_create() else {
                return shared.finish(Err(FAILED.into()));
            };
            request.set_url(Some(&CefString::from(shared.url.as_str())));
            request.set_method(Some(&CefString::from("GET")));
            // Without `UR_FLAG_ALLOW_STORED_CREDENTIALS` no cookie is sent or saved.
            use sys::cef_urlrequest_flags_t as flag;
            let flags = flag::UR_FLAG_DISABLE_CACHE.0
                | flag::UR_FLAG_NO_RETRY_ON_5XX.0
                | flag::UR_FLAG_STOP_ON_REDIRECT.0;
            request.set_flags(flags as i32);
            let mut client = Client::new(shared.clone());
            match urlrequest_create(Some(&mut request), Some(&mut client), None) {
                Some(running) => {
                    let mut state = lock(&shared.state);
                    if state.done.is_some() {
                        state.request = Some(running);
                    }
                }
                None => shared.finish(Err(FAILED.into())),
            }
        }
    }
}

wrap_task! {
    struct Cancel {
        shared: Arc<Shared>,
        timed_out: bool,
    }

    impl Task {
        fn execute(&self) {
            {
                let mut state = lock(&self.shared.state);
                if state.done.is_none() {
                    return;
                }
                state.timed_out |= self.timed_out;
            }
            self.shared.cancel();
        }
    }
}

wrap_urlrequest_client! {
    struct Client {
        shared: Arc<Shared>,
    }

    impl UrlrequestClient {
        fn on_request_complete(&self, request: Option<&mut Urlrequest>) {
            let (body, too_large, timed_out) = {
                let mut state = lock(&self.shared.state);
                (std::mem::take(&mut state.body), state.too_large, state.timed_out)
            };
            let outcome = Outcome {
                success: request
                    .as_ref()
                    .is_some_and(|r| r.request_status() == UrlrequestStatus::SUCCESS),
                status: request
                    .and_then(|r| r.response())
                    .map_or(0, |r| r.status()),
                too_large,
                timed_out,
            };
            self.shared.finish(outcome.result().map(|()| body));
        }

        fn on_download_data(
            &self,
            request: Option<&mut Urlrequest>,
            data: *const u8,
            data_length: usize,
        ) {
            if data.is_null() || data_length == 0 {
                return;
            }
            {
                let mut state = lock(&self.shared.state);
                // Counted after decompression, so a small compressed file cannot fill memory.
                if state.body.len().saturating_add(data_length) <= self.shared.max_bytes {
                    // SAFETY: cef-rs hands over CEF's raw buffer; CEF guarantees it holds
                    // `data_length` bytes for the duration of this call. Copied right away.
                    #[allow(unsafe_code)]
                    let data = unsafe { std::slice::from_raw_parts(data, data_length) };
                    state.body.extend_from_slice(data);
                    return;
                }
                state.too_large = true;
                state.body = Vec::new();
            }
            if let Some(request) = request {
                request.cancel();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_is_fetched() {
        assert!(allowed("https://example.org/list.txt"));
        for url in [
            "http://example.org/list.txt",
            "http://localhost.example.org/",
            "http://10.0.0.1/",
            "file:///etc/passwd",
            "data:text/plain,x",
            "chrome://version",
            "list.txt",
            "",
        ] {
            assert!(!allowed(url), "{url}");
        }
        // The local test server (scripts/check_filter_update.py), never in a release build.
        for url in ["http://127.0.0.1:8000/list.txt", "http://[::1]:8000/"] {
            assert_eq!(allowed(url), cfg!(debug_assertions), "{url}");
        }
    }

    #[test]
    fn every_failed_request_says_why() {
        let ok = Outcome {
            success: true,
            status: 200,
            too_large: false,
            timed_out: false,
        };
        assert_eq!(ok.result(), Ok(()));
        for (outcome, expected) in [
            (
                Outcome {
                    success: false,
                    status: 200,
                    ..ok
                },
                "the connection failed",
            ),
            (
                Outcome {
                    success: false,
                    status: 0,
                    ..ok
                },
                "the connection failed",
            ),
            (Outcome { status: 404, ..ok }, "HTTP 404"),
            // Redirects are not followed.
            (
                Outcome {
                    success: false,
                    status: 302,
                    ..ok
                },
                "HTTP 302",
            ),
            (Outcome { status: 206, ..ok }, "HTTP 206"),
            (
                Outcome {
                    success: false,
                    too_large: true,
                    ..ok
                },
                "the file is too large",
            ),
            (
                Outcome {
                    success: false,
                    status: 0,
                    timed_out: true,
                    ..ok
                },
                "the server took too long",
            ),
        ] {
            assert_eq!(outcome.result(), Err(expected.to_owned()));
        }
    }
}
