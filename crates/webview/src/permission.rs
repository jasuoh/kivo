//! What a page asks to use. Camera, microphone and notifications go to the user
//! ([`Event::DeviceRequest`], [`Event::NotificationRequest`]);
//! everything else is refused here (`docs/contracts/bridge.md`, Trust, "Permissions").

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use cef::*;
use kivo_model::Devices;

use crate::log::address;
use crate::page::{Event, Shared, lock, main_frame_url, text};

struct Reply {
    /// The bits CEF asked for: it wants exactly these back.
    requested: u32,
    callback: Mutex<Option<MediaAccessCallback>>,
}

impl Drop for Reply {
    fn drop(&mut self) {
        if let Some(callback) = lock(&self.callback).take() {
            callback.cancel();
        }
    }
}

/// A page asks for the camera, the microphone or both. Answer with [`DeviceRequest::allow`];
/// dropping every clone unanswered refuses it.
#[derive(Clone)]
pub struct DeviceRequest {
    /// The origin of the page, from CEF: the tab's own, never another site's frame.
    pub origin: String,
    pub devices: Devices,
    shared: Arc<Shared>,
    /// The page load that asked: a later document gets nothing.
    load: u64,
    reply: Arc<Reply>,
}

impl std::fmt::Debug for DeviceRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceRequest").finish_non_exhaustive()
    }
}

impl DeviceRequest {
    pub fn allow(&self) {
        let Some(callback) = lock(&self.reply.callback).take() else {
            return;
        };
        if self.shared.load.load(Ordering::SeqCst) == self.load {
            callback.cont(self.reply.requested);
        } else {
            callback.cancel();
        }
    }
}

struct PromptReply(Mutex<Option<PermissionPromptCallback>>);

impl PromptReply {
    fn send(&self, result: PermissionRequestResult) {
        if let Some(callback) = lock(&self.0).take() {
            callback.cont(result);
        }
    }
}

impl Drop for PromptReply {
    fn drop(&mut self) {
        self.send(PermissionRequestResult::DISMISS);
    }
}

/// A page asks to show notifications. Chromium keeps the [`answer`](NotificationRequest::answer) in
/// the profile, see [`set_notifications`](crate::set_notifications). Dropping every clone
/// unanswered refuses it only this time.
#[derive(Clone)]
pub struct NotificationRequest {
    /// The origin of the page, from CEF: the tab's own, never another site's frame.
    pub origin: String,
    shared: Arc<Shared>,
    /// The page load that asked, as in [`DeviceRequest`].
    load: u64,
    reply: Arc<PromptReply>,
}

impl std::fmt::Debug for NotificationRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotificationRequest")
            .finish_non_exhaustive()
    }
}

impl NotificationRequest {
    pub fn answer(&self, allow: bool) {
        let current = self.shared.load.load(Ordering::SeqCst) == self.load;
        self.reply.send(match (current, allow) {
            (false, _) => PermissionRequestResult::DISMISS,
            (true, true) => PermissionRequestResult::ACCEPT,
            (true, false) => PermissionRequestResult::DENY,
        });
    }
}

/// Whether the page itself asks for notifications and nothing else; the arguments are as in
/// [`devices`].
fn notifications(requested: u32, asking: &str, page: &str) -> bool {
    use sys::cef_permission_request_types_t as Kind;
    requested == Kind::CEF_PERMISSION_TYPE_NOTIFICATIONS as u32
        && kivo_model::is_web_url(page)
        && kivo_model::origin(asking) == kivo_model::origin(page)
}

/// The devices to ask the user about, or `None`: refused. `requested` are CEF's media bits,
/// `asking` is the origin of the frame that asks and `page` the URL of the main frame.
fn devices(requested: u32, asking: &str, page: &str) -> Option<Devices> {
    use sys::cef_media_access_permission_types_t as Kind;
    let microphone = Kind::CEF_MEDIA_PERMISSION_DEVICE_AUDIO_CAPTURE as u32;
    let camera = Kind::CEF_MEDIA_PERMISSION_DEVICE_VIDEO_CAPTURE as u32;
    // Nothing else, so no part of the screen.
    if requested == 0 || requested & !(camera | microphone) != 0 {
        return None;
    }
    // A frame of another site would ask in the name of the page around it.
    if !kivo_model::is_web_url(page) || kivo_model::origin(asking) != kivo_model::origin(page) {
        return None;
    }
    Some(Devices {
        camera: requested & camera != 0,
        microphone: requested & microphone != 0,
    })
}

wrap_permission_handler! {
    pub(crate) struct PagePermissions {
        shared: Arc<Shared>,
    }

    impl PermissionHandler {
        fn on_request_media_access_permission(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> i32 {
            let Some(callback) = callback else { return 1 };
            let (asking, page) = (text(requesting_origin), main_frame_url(browser));
            let Some(devices) = devices(requested_permissions, &asking, &page) else {
                eprintln!("webview: media access denied for {}", address(asking));
                callback.cancel();
                return 1;
            };
            self.shared.send(Event::DeviceRequest(DeviceRequest {
                origin: kivo_model::origin(&page),
                devices,
                shared: self.shared.clone(),
                load: self.shared.load.load(Ordering::SeqCst),
                reply: Arc::new(Reply {
                    requested: requested_permissions,
                    callback: Mutex::new(Some(callback.clone())),
                }),
            }));
            1
        }

        fn on_show_permission_prompt(
            &self,
            browser: Option<&mut Browser>,
            _prompt_id: u64,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> i32 {
            let Some(callback) = callback else { return 1 };
            let (asking, page) = (text(requesting_origin), main_frame_url(browser));
            if notifications(requested_permissions, &asking, &page) {
                self.shared.send(Event::NotificationRequest(NotificationRequest {
                    origin: kivo_model::origin(&page),
                    shared: self.shared.clone(),
                    load: self.shared.load.load(Ordering::SeqCst),
                    reply: Arc::new(PromptReply(Mutex::new(Some(callback.clone())))),
                }));
                return 1;
            }
            // Location, clipboard, MIDI and everything else.
            eprintln!("webview: permission denied for {}", address(asking));
            callback.cont(PermissionRequestResult::DENY);
            1
        }

        fn on_dismiss_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            _prompt_id: u64,
            _result: PermissionRequestResult,
        ) {
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://meet.example/room?id=1";
    const ORIGIN: &str = "https://meet.example/";

    #[test]
    fn camera_and_microphone_are_asked_for_the_page_itself() {
        for (bits, camera, microphone) in [(1, false, true), (2, true, false), (3, true, true)] {
            let asked = Devices { camera, microphone };
            assert_eq!(devices(bits, ORIGIN, PAGE), Some(asked), "{bits}");
        }
    }

    #[test]
    fn the_screen_and_unknown_requests_are_refused() {
        for bits in [0, 4, 8, 12, 1 | 4, 2 | 8, 3 | 16, u32::MAX] {
            assert_eq!(devices(bits, ORIGIN, PAGE), None, "{bits}");
        }
    }

    #[test]
    fn only_notifications_alone_are_asked_for_the_page_itself() {
        const BIT: u32 = 1 << 15;
        assert!(notifications(BIT, ORIGIN, PAGE));
        for bits in [0, 1 << 8, BIT | 1 << 8, BIT | 1, u32::MAX] {
            assert!(!notifications(bits, ORIGIN, PAGE), "{bits}");
        }
        for origin in ["https://ads.example/", "http://meet.example/", "null", ""] {
            assert!(!notifications(BIT, origin, PAGE), "{origin}");
        }
        assert!(!notifications(BIT, "about:blank", "about:blank"));
    }

    #[test]
    fn a_frame_of_another_origin_is_refused() {
        for origin in [
            "https://ads.example/",
            "http://meet.example/",
            "https://meet.example:8443/",
            "null",
            "",
        ] {
            assert_eq!(devices(3, origin, PAGE), None, "{origin}");
        }
        // Not even when both are opaque.
        for page in ["about:blank", "", "data:text/html,x"] {
            assert_eq!(devices(3, page, page), None, "{page}");
        }
    }
}
