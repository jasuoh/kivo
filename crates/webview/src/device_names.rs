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

/// Returns `true` once the list is safe. It takes every built-in it needs before the page can replace
/// it. Apart from the getter named above, nothing the page replaces later gets hold of a real device.
const WRAPPER: &str = r#"(function () {
  'use strict';
  // Only secure pages have it. The names `MediaDevices` and `MediaDeviceInfo` do not exist this early.
  if (!navigator.mediaDevices) return true;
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
    return apply(then, apply(target, self, args), [(stream) => {
      if (apply(getAudioTracks, stream, []).length) audio = true;
      if (apply(getVideoTracks, stream, []).length) video = true;
      return stream;
    }]);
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
  return true;
})"#;

/// Wraps the two methods in `context`, a page's new script context. A page can make that fail: in a
/// frame that may not run scripts (`sandbox`), whose methods the page around it can still call, and
/// with a stack that is almost full. Then the context gets no `enumerateDevices` at all, and if even
/// that fails, the renderer ends, which the user sees as a crashed page.
pub(crate) fn install(context: &mut V8Context) {
    let wrapped = crate::eme::evaluate(context, WRAPPER)
        .and_then(|wrapper| wrapper.execute_function_with_context(Some(context), None, None))
        .is_some_and(|done| done.is_bool() == 1 && done.bool_value() == 1);
    if !wrapped && !remove(context) {
        eprintln!("webview: cannot hide the names of devices from a page, ending it");
        std::process::abort();
    }
}

/// Deletes `enumerateDevices` without running a script; whether it is gone.
fn remove(context: &mut V8Context) -> bool {
    if context.enter() != 1 {
        return false;
    }
    let method = CefString::from("enumerateDevices");
    let get = |object: &V8Value, name: &str| object.value_bykey(Some(&CefString::from(name)));
    let gone = context
        .global()
        .and_then(|window| get(&window, "navigator"))
        .and_then(|navigator| get(&navigator, "mediaDevices"))
        .is_some_and(|devices| {
            if devices.is_object() != 1 {
                // Not a secure page.
                return devices.is_undefined() == 1;
            }
            get(&devices, "__proto__").is_some_and(|methods| {
                methods.is_object() == 1
                    && methods.delete_value_bykey(Some(&method)) == 1
                    && devices.has_value_bykey(Some(&method)) == 0
            })
        });
    context.exit();
    gone
}
