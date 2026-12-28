//! Hides which cameras, microphones and speakers the computer has until the page may use them (#173).
//!
//! Chromium asks its embedder whether a page may see them, and CEF always answers yes
//! (`CheckMediaAccessPermission` in `libcef/browser/media_access_query.cc`) with nothing to set it
//! otherwise. So the renderer does it: when a script context is created, in every frame and before
//! the page's own scripts run, [`install`] wraps two methods of `MediaDevices.prototype`:
//!
//! - `getUserMedia` runs unchanged. That it succeeds means the user allowed it, and opens the list for
//!   the kinds of device in the stream, in this document, as the standard has it. The microphone
//!   opens the speakers too, as in Chromium.
//! - `enumerateDevices` does not ask Chromium before that. It answers with one nameless device of each
//!   kind, whether the computer has it or not: Chromium's own list cannot be cleaned safely, because a
//!   page sees it before any wrapper does (a `then` getter on `Array.prototype`).
//!
//! Trade-offs, in `docs/privacy.md` too: a page can tell the methods are wrapped (as in `eme.rs`), and
//! a page that may use only one kind of device can still get at the others with that getter.

use cef::*;

/// Returns nothing. It takes every built-in it needs before the page can replace it, and nothing the
/// page replaced later gets hold of a real device.
const WRAPPER: &str = r#"(function () {
  'use strict';
  // Only secure pages have it. The names `MediaDevices` and `MediaDeviceInfo` do not exist this early.
  if (!navigator.mediaDevices) return;
  const { apply, defineProperty, getPrototypeOf } = Reflect;
  const methods = getPrototypeOf(navigator.mediaDevices);
  const { create } = Object;
  const then = Promise.prototype.then;
  const { getAudioTracks, getVideoTracks } = MediaStream.prototype;
  const input = InputDeviceInfo.prototype;
  const output = getPrototypeOf(input);
  const kindOf = Object.getOwnPropertyDescriptor(output, 'kind').get;
  const field = (value) => ({ __proto__: null, value, configurable: true });
  const nameless = (kind) => {
    const fields = {
      __proto__: null,
      deviceId: field(''),
      kind: field(kind),
      label: field(''),
      groupId: field(''),
      toJSON: field(() => ({ deviceId: '', kind, label: '', groupId: '' })),
    };
    if (kind !== 'audiooutput') fields.getCapabilities = field(() => ({}));
    return create(kind === 'audiooutput' ? output : input, fields);
  };
  let audio = false;
  let video = false;
  const wrap = (name, call) => {
    const desc = Object.getOwnPropertyDescriptor(methods, name);
    desc.value = new Proxy(desc.value, { __proto__: null, apply: call });
    defineProperty(methods, name, desc);
  };
  wrap('getUserMedia', (target, self, args) => {
    const promise = apply(target, self, args);
    // Before the page's own reaction, which may ask for the list at once.
    apply(then, promise, [(stream) => {
      if (apply(getAudioTracks, stream, []).length) audio = true;
      if (apply(getVideoTracks, stream, []).length) video = true;
    }, () => {}]);
    return promise;
  });
  wrap('enumerateDevices', (target, self, args) => {
    if (!audio && !video) {
      return (async () => [nameless('audioinput'), nameless('videoinput'), nameless('audiooutput')])();
    }
    const promise = apply(target, self, args);
    if (audio && video) return promise;
    // `then` reads it, and the page may have a getter there.
    defineProperty(promise, 'constructor', field(undefined));
    return apply(then, promise, [(devices) => {
      const list = [];
      const hidden = { __proto__: null };
      for (let i = 0; i < devices.length; i++) {
        const kind = apply(kindOf, devices[i], []);
        const open = kind === 'videoinput' ? video : audio;
        if (!open && hidden[kind]) continue;
        if (!open) hidden[kind] = true;
        defineProperty(list, list.length, {
          __proto__: null,
          value: open ? devices[i] : nameless(kind),
          configurable: true,
          enumerable: true,
          writable: true,
        });
      }
      return list;
    }]);
  });
})"#;

/// Wraps the two methods in `context`, a page's new script context.
pub(crate) fn install(context: &mut V8Context) {
    if let Some(wrapper) = crate::eme::evaluate(context, WRAPPER) {
        wrapper.execute_function_with_context(Some(context), None, None);
    }
}
