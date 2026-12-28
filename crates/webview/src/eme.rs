//! Notices a page asking for the Widevine key system, so the chrome can offer protected content
//! (#89). One of two signals a page can cause (the other: `notification_click.rs`); it carries nothing:
//!
//! - Renderer process, only while protected content is not allowed (without
//!   [`ALLOWED_SWITCH`]): when a main frame's script context is created, before the page's own
//!   scripts run, `Navigator.prototype.requestMediaKeySystemAccess` is replaced by a `Proxy` of
//!   itself. The first call in that context for a `com.widevine.*` key system calls a native
//!   function that sends the browser process an argument-free [`MESSAGE`]; then the original
//!   method runs unchanged, so the page sees the normal EME result (without a CDM:
//!   `NotSupportedError`). The native function lives only in the wrapper's closure: no global,
//!   nothing a page can enumerate or call directly. Trade-off: a page can tell the method is
//!   wrapped (`toString()` of a proxy names no function, `===` with a saved reference fails);
//!   `docs/privacy.md` says so.
//! - Browser process: `page.rs` accepts this message name ([`accept`]): only from the
//!   browser's current main frame, at most once per page load, origin from CEF's frame URL
//!   (never data from the message). Every renderer message but these two is dropped unread.

use std::sync::atomic::{AtomicU64, Ordering};

use cef::*;

/// The process message a renderer sends when a page asked for Widevine.
pub(crate) const MESSAGE: &str = "suvo.eme-widevine";

/// Page loads get ids unique across every webview of the process, so a replaced webview never
/// reuses the id of a load that already asked.
static NEXT_LOAD: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_load_id() -> u64 {
    NEXT_LOAD.fetch_add(1, Ordering::Relaxed)
}

/// Renderer command-line switch: protected content is allowed, so no wrapper is installed
/// (`runtime.rs` adds it to every child process when the profile allows it at start).
pub(crate) const ALLOWED_SWITCH: &str = "suvo-protected-content-allowed";

/// Whether a renderer message reports a Widevine request the chrome may prompt for: the one
/// accepted name, sent by the browser's current main frame (not an iframe, not a main frame
/// already replaced by a navigation), and the first for page load `load` (`reported` is the
/// load that reported last).
pub(crate) fn accept(
    name: &str,
    from_main_frame: bool,
    frame_id: &str,
    current_main_frame_id: &str,
    load: u64,
    reported: u64,
) -> bool {
    name == MESSAGE && from_main_frame && frame_id == current_main_frame_id && load != reported
}

/// Evaluated in each new main-frame script context; returns the function that installs the
/// wrapper. The `Proxy` keeps the method's name, `length`, property attributes and
/// non-constructor shape; `sent` limits each context to one message.
const WRAPPER: &str = r#"(function (notify) {
  'use strict';
  const proto = typeof Navigator === 'function' ? Navigator.prototype : null;
  const name = 'requestMediaKeySystemAccess';
  const desc = proto && Object.getOwnPropertyDescriptor(proto, name);
  if (!desc || typeof desc.value !== 'function') return;
  let sent = false;
  desc.value = new Proxy(desc.value, {
    apply(target, thisArg, args) {
      const keySystem = args[0];
      if (!sent && typeof keySystem === 'string' && keySystem.startsWith('com.widevine.')) {
        sent = true;
        notify();
      }
      return Reflect.apply(target, thisArg, args);
    },
  });
  Object.defineProperty(proto, name, desc);
})"#;

wrap_render_process_handler! {
    pub(crate) struct EmeRenderProcessHandler;

    impl RenderProcessHandler {
        fn on_context_created(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            context: Option<&mut V8Context>,
        ) {
            let Some(context) = context else { return };
            crate::device_names::install(context);
            // Iframes never prompt (EME's permissions policy defaults to 'self'; the browser
            // drops their messages anyway), so they keep the untouched method.
            if frame.is_none_or(|f| f.is_main() != 1) {
                return;
            }
            crate::notification_click::install(context);
            if !protected_content_allowed() {
                install_with_message(context, WRAPPER, MESSAGE);
            }
        }
    }
}

/// Whether this renderer was started with [`ALLOWED_SWITCH`].
fn protected_content_allowed() -> bool {
    command_line_get_global()
        .is_some_and(|cl| cl.has_switch(Some(&CefString::from(ALLOWED_SWITCH))) == 1)
}

/// Runs the function `wrapper` in `context` with a native function that sends `message` to the
/// browser process. Failures leave the page as it was.
pub(crate) fn install_with_message(context: &mut V8Context, wrapper: &str, message: &'static str) {
    let mut handler = SendMessage::new(message);
    let Some(notify) =
        v8_value_create_function(Some(&CefString::from("notify")), Some(&mut handler))
    else {
        return;
    };
    if let Some(wrapper) = evaluate(context, wrapper) {
        wrapper.execute_function_with_context(Some(context), None, Some(&[Some(notify)]));
    }
}

/// The value of `script` in `context`, or `None` if it throws.
pub(crate) fn evaluate(context: &mut V8Context, script: &str) -> Option<V8Value> {
    let mut value = None;
    let mut exception = None;
    let ok = context.eval(
        Some(&CefString::from(script)),
        Some(&CefString::from("")),
        1,
        Some(&mut value),
        Some(&mut exception),
    );
    value.filter(|_| ok == 1)
}

wrap_v8_handler! {
    struct SendMessage {
        message: &'static str,
    }

    impl V8Handler {
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            _arguments: Option<&[Option<V8Value>]>,
            _retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> i32 {
            // The arguments are ignored: the message says only that it happened in this page.
            if let Some(frame) = v8_context_get_current_context().and_then(|c| c.frame())
                && let Some(mut message) = process_message_create(Some(&CefString::from(self.message)))
            {
                frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_main_frame_reports_once_per_page_load() {
        // The first request of a load from the current main frame.
        assert!(accept(MESSAGE, true, "m1", "m1", 7, 6));
        // Any other message name is dropped unread.
        assert!(!accept("cefQuery", true, "m1", "m1", 7, 6));
        assert!(!accept("", true, "m1", "m1", 7, 6));
        // An iframe (also a cross-origin ad) never prompts.
        assert!(!accept(MESSAGE, false, "f2", "m1", 7, 6));
        // A main frame a navigation already replaced (message raced the unload).
        assert!(!accept(MESSAGE, true, "m0", "m1", 7, 6));
        // This load already reported.
        assert!(!accept(MESSAGE, true, "m1", "m1", 7, 7));
    }
}
