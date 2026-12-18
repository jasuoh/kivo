//! Notices a page asking for the Widevine key system, so the chrome can offer protected content
//! (#89). The only signal any page can send to the browser, and it carries nothing:
//!
//! - Renderer process: when a frame's script context is created, before the page's own scripts
//!   run, `Navigator.prototype.requestMediaKeySystemAccess` is wrapped. A call for a
//!   `com.widevine.*` key system calls a native function that sends the browser process an
//!   argument-free [`MESSAGE`]; then the original method runs unchanged, so the page sees the
//!   normal EME result (without a CDM: `NotSupportedError`). The native function lives only in
//!   the wrapper's closure: no global, nothing a page can enumerate or call directly.
//! - Browser process: `page.rs` accepts this one message name and drops every other renderer
//!   message unread; it reports at most one request per page load, with the main frame URL
//!   CEF reports (never data from the message).

use std::sync::atomic::{AtomicU64, Ordering};

use cef::*;

/// The process message a renderer sends when a page asked for Widevine.
pub(crate) const MESSAGE: &str = "browser.eme-widevine";

/// Page loads get ids unique across every webview of the process, so a replaced webview never
/// reuses the id of a load that already asked.
static NEXT_LOAD: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_load_id() -> u64 {
    NEXT_LOAD.fetch_add(1, Ordering::Relaxed)
}

/// Evaluated in each new script context; returns the function that installs the wrapper.
/// Keeps the original property descriptor (writable, enumerable, configurable) and the
/// method's shape (not a constructor, `length` 2).
const WRAPPER: &str = r#"(function (notify) {
  'use strict';
  const proto = typeof Navigator === 'function' ? Navigator.prototype : null;
  const name = 'requestMediaKeySystemAccess';
  const desc = proto && Object.getOwnPropertyDescriptor(proto, name);
  if (!desc || typeof desc.value !== 'function') return;
  const original = desc.value;
  desc.value = {
    requestMediaKeySystemAccess(keySystem, configs) {
      if (typeof keySystem === 'string' && keySystem.startsWith('com.widevine.')) notify();
      return Reflect.apply(original, this, arguments);
    },
  }.requestMediaKeySystemAccess;
  Object.defineProperty(proto, name, desc);
})"#;

wrap_render_process_handler! {
    pub(crate) struct EmeRenderProcessHandler;

    impl RenderProcessHandler {
        fn on_context_created(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            context: Option<&mut V8Context>,
        ) {
            let Some(context) = context else { return };
            install(context);
        }
    }
}

/// Wraps `requestMediaKeySystemAccess` in `context`. Failures leave the page as it was.
fn install(context: &mut V8Context) {
    let mut handler = EmeNotify::new();
    let Some(notify) =
        v8_value_create_function(Some(&CefString::from("notify")), Some(&mut handler))
    else {
        return;
    };
    let mut wrapper = None;
    let mut exception = None;
    let ok = context.eval(
        Some(&CefString::from(WRAPPER)),
        Some(&CefString::from("")),
        1,
        Some(&mut wrapper),
        Some(&mut exception),
    );
    if let (1, Some(wrapper)) = (ok, wrapper) {
        wrapper.execute_function_with_context(Some(context), None, Some(&[Some(notify)]));
    }
}

wrap_v8_handler! {
    struct EmeNotify;

    impl V8Handler {
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            _arguments: Option<&[Option<V8Value>]>,
            _retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> i32 {
            // The arguments are ignored: the message says only "a page here asked".
            if let Some(frame) = v8_context_get_current_context().and_then(|c| c.frame())
                && let Some(mut message) = process_message_create(Some(&CefString::from(MESSAGE)))
            {
                frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
            }
            1
        }
    }
}
