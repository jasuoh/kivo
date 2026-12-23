//! Asks Chromium's component updater for the components the user opted in to, and for no other
//! (#29, #103, decision 0011). The updater's own check names every registered component, so
//! `kivo_hardening::switches_for` puts it off for good; CEF's on-demand update sends one check
//! per id instead. Chromium verifies and installs what it gets (signed check, CRX3 signature).

use std::sync::Mutex;

use cef::{
    CefString, ComponentUpdateCallback, ComponentUpdateError, ComponentUpdatePriority,
    ImplComponentUpdateCallback, ImplComponentUpdater, ImplTask, Task, ThreadId,
    WrapComponentUpdateCallback, WrapTask, rc::Rc as _, wrap_component_update_callback, wrap_task,
};
use kivo_hardening::ComponentOptIns;

/// Chromium's own rhythm (`components/component_updater/configurator_impl.cc`): the first check
/// one minute after the start, when every component is registered, then every five hours.
const FIRST_CHECK_MS: i64 = 60 * 1000;
const NEXT_CHECK_MS: i64 = 5 * 60 * 60 * 1000;

static OPT_INS: Mutex<ComponentOptIns> = Mutex::new(ComponentOptIns {
    protected_content: false,
    security_updates: false,
});

/// What the user allows the component updater to fetch; nothing until this is called. Call before
/// [`crate::initialize`] and after every change. An opt-in taken back counts from the next check
/// on. If there was none at the start, the updater is off and a new one takes effect at the next
/// start.
pub fn set_component_opt_ins(opt_ins: ComponentOptIns) {
    *OPT_INS.lock().unwrap_or_else(|e| e.into_inner()) = opt_ins;
}

pub(crate) fn opt_ins() -> ComponentOptIns {
    *OPT_INS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Schedules the checks if the updater runs in this process (some opt-in at the start). On the CEF
/// UI thread, once the context exists.
pub(crate) fn start() {
    if !opt_ins().components().is_empty() {
        schedule(FIRST_CHECK_MS);
    }
}

fn schedule(delay_ms: i64) {
    cef::post_delayed_task(ThreadId::UI, Some(&mut Check::new()), delay_ms);
}

wrap_task! {
    struct Check;

    impl Task {
        fn execute(&self) {
            schedule(NEXT_CHECK_MS);
            let Some(updater) = cef::component_updater_get() else {
                return;
            };
            for component in opt_ins().components() {
                updater.update(
                    Some(&CefString::from(component.id)),
                    ComponentUpdatePriority::BACKGROUND,
                    Some(&mut Checked::new(component.name)),
                );
            }
        }
    }
}

wrap_component_update_callback! {
    struct Checked {
        name: &'static str,
    }

    impl ComponentUpdateCallback {
        fn on_complete(&self, _component_id: Option<&CefString>, error: ComponentUpdateError) {
            if error != ComponentUpdateError::NONE {
                eprintln!("webview: component {} not updated: {error:?}", self.name);
            }
        }
    }
}
