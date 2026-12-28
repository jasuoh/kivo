//! Tells the app that the user clicked a notification of a page, so that its tab is shown (#174).
//! CEF reports neither the click nor the page's `window.focus()`, which does nothing off-screen.
//!
//! As in `eme.rs`: in a main frame, before the page's own scripts run, `Notification` is replaced by
//! a `Proxy` of itself that listens for the click on each notification the page makes. Only a click
//! that the browser reports counts (`isTrusted`), not one the page made up. Once the page has handled
//! it, and unless it called `preventDefault()`, as the standard has it, a native function sends the
//! browser process an argument-free [`MESSAGE`]. The browser process takes it only from the current
//! main frame ([`accept`]), and the app only for a site that may show notifications.
//!
//! Not covered: notifications of a service worker (`showNotification`), whose click goes to the
//! worker, where no script context of ours is; and cancelling the click in another way than
//! `event.preventDefault()`, such as `return false`, which still shows the tab. Trade-off, in `docs/privacy.md` too: a page can tell
//! that `Notification` is wrapped.

use cef::*;

/// The process message a renderer sends when the user clicked a notification of its page.
pub(crate) const MESSAGE: &str = "suvo.notification-clicked";

/// Whether a renderer message is such a click: from the browser's current main frame, not an iframe
/// or a main frame that a navigation replaced.
pub(crate) fn accept(
    name: &str,
    from_main_frame: bool,
    frame_id: &str,
    current_main_frame_id: &str,
) -> bool {
    name == MESSAGE && from_main_frame && frame_id == current_main_frame_id
}

/// Takes every built-in it needs before the page's own scripts can replace it. Only `Notification`
/// comes later, and a page of the same site that opened this one could replace it first: it would still
/// need a real click on something of that site, and never gets hold of `notify`. A message channel runs the last step after the page's own listeners; a timer would be held back in a hidden tab.
const WRAPPER: &str = r#"(function (notify) {
  'use strict';
  const { apply, construct, defineProperty, getOwnPropertyDescriptor } = Reflect;
  const listen = EventTarget.prototype.addEventListener;
  const prevent = Event.prototype.preventDefault;
  const Channel = MessageChannel;
  const Wrapped = Proxy;
  const page = globalThis;
  const port = (name) => getOwnPropertyDescriptor(Channel.prototype, name).get;
  const [port1, port2] = [port('port1'), port('port2')];
  const onmessage = getOwnPropertyDescriptor(MessagePort.prototype, 'onmessage').set;
  const post = MessagePort.prototype.postMessage;
  const clicked = (event) => {
    if (!event.isTrusted) return;
    // Chromium's click is not cancelable: `defaultPrevented` stays false whatever the page does.
    let prevented = false;
    defineProperty(event, 'preventDefault', {
      __proto__: null,
      value() {
        prevented = true;
        apply(prevent, this, []);
      },
      configurable: true,
      writable: true,
    });
    const channel = new Channel();
    const end = apply(port1, channel, []);
    apply(onmessage, end, [() => {
      apply(onmessage, end, [null]);
      if (!prevented) notify();
    }]);
    apply(post, apply(port2, channel, []), [0]);
  };
  // The name `Notification` does not exist this early. It does once the document gets its first
  // node, and the observer runs before the page's first script.
  const observer = new MutationObserver(() => {
    observer.disconnect();
    const desc = getOwnPropertyDescriptor(page, 'Notification');
    if (!desc || typeof desc.value !== 'function') return;
    desc.value = new Wrapped(desc.value, {
      __proto__: null,
      construct(target, args, newTarget) {
        const shown = construct(target, args, newTarget);
        apply(listen, shown, ['click', clicked]);
        return shown;
      },
    });
    defineProperty(page, 'Notification', desc);
    defineProperty(desc.value.prototype, 'constructor', desc);
  });
  observer.observe(document, { childList: true });
})"#;

/// Wraps `Notification` in `context`, a main frame's new script context. If it fails, a click only
/// reaches the page.
pub(crate) fn install(context: &mut V8Context) {
    crate::eme::install_with_message(context, WRAPPER, MESSAGE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_main_frame_reports_a_click() {
        assert!(accept(MESSAGE, true, "m1", "m1"));
        assert!(!accept(crate::eme::MESSAGE, true, "m1", "m1"));
        assert!(!accept(MESSAGE, false, "f2", "m1"), "an iframe");
        assert!(!accept(MESSAGE, true, "m0", "m1"), "a replaced page");
    }
}
