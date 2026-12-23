//! Camera and microphone (#150): what the user is asked, and which answers count for how long.
//!
//! An answer counts for the page that asked until it is left or reloaded. "Remember" keeps it for
//! the origin in the storage the page uses ([`SiteDevices`] in the session), until the user removes
//! it or that storage is cleared.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// A choice of camera and microphone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Devices {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub camera: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub microphone: bool,
}

impl Devices {
    pub fn any(self) -> bool {
        self.camera || self.microphone
    }

    fn and(self, other: Self) -> Self {
        Self {
            camera: self.camera && other.camera,
            microphone: self.microphone && other.microphone,
        }
    }

    fn or(self, other: Self) -> Self {
        Self {
            camera: self.camera || other.camera,
            microphone: self.microphone || other.microphone,
        }
    }

    fn without(self, other: Self) -> Self {
        Self {
            camera: self.camera && !other.camera,
            microphone: self.microphone && !other.microphone,
        }
    }

    /// "camera and microphone", or the one of them; for text the chrome shows.
    pub fn label(self) -> &'static str {
        match (self.camera, self.microphone) {
            (true, true) => "camera and microphone",
            (true, false) => "camera",
            (false, true) => "microphone",
            (false, false) => "",
        }
    }
}

/// The answers the user had remembered for a site, in one storage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteDevices {
    /// As [`State::storage_of_tab`](crate::State::storage_of_tab) gives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<String>,
    pub origin: String,
    #[serde(default)]
    pub allowed: Devices,
    /// Counts more than `allowed`.
    #[serde(default)]
    pub blocked: Devices,
    /// Whether the site may show notifications; `None`: it has to ask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notifications: Option<bool>,
}

impl SiteDevices {
    pub(crate) fn remember(&mut self, devices: Devices, allow: bool) {
        self.allowed = self.allowed.without(devices);
        self.blocked = self.blocked.without(devices);
        let list = if allow {
            &mut self.allowed
        } else {
            &mut self.blocked
        };
        *list = list.or(devices);
    }
}

/// A site and the devices it asks for, or uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceUse {
    pub origin: String,
    pub devices: Devices,
}

/// What happens to a page's request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Refuse,
    /// The user is asked: hold the request until [`DevicePrompts::answer`].
    Ask,
}

/// The user's answers to the page a tab shows.
#[derive(Debug, Default)]
struct Answers {
    origin: String,
    allowed: Devices,
    refused: Devices,
}

/// The open prompts by tab, and the answers that count until the page goes.
#[derive(Debug, Default)]
pub struct DevicePrompts {
    open: HashMap<String, DeviceUse>,
    answers: HashMap<String, Answers>,
}

impl DevicePrompts {
    /// The page of `tab_id` asks for `devices`. `origin` is the page's, from CEF; `remembered` is
    /// the site's entry in the session. A request while a prompt is open joins it.
    pub fn request(
        &mut self,
        tab_id: &str,
        origin: &str,
        devices: Devices,
        remembered: Option<&SiteDevices>,
    ) -> Decision {
        let (mut allowed, mut refused) = remembered
            .map(|site| (site.allowed, site.blocked))
            .unwrap_or_default();
        if let Some(now) = self.answers.get(tab_id).filter(|a| a.origin == origin) {
            allowed = allowed.or(now.allowed);
            refused = refused.or(now.refused);
        }
        if devices.and(refused).any() {
            return Decision::Refuse;
        }
        let asked = devices.without(allowed);
        if !asked.any() {
            return Decision::Allow;
        }
        let prompt = self
            .open
            .entry(tab_id.to_owned())
            .or_insert_with(|| DeviceUse {
                origin: origin.to_owned(),
                devices: asked,
            });
        prompt.devices = prompt.devices.or(asked);
        Decision::Ask
    }

    /// The open prompts by tab.
    pub fn open(&self) -> &HashMap<String, DeviceUse> {
        &self.open
    }

    /// The user answered the tab's prompt: it closes, and the answer counts until the page goes.
    /// Returns what was asked, or `None` if no prompt was open.
    pub fn answer(&mut self, tab_id: &str, allow: bool) -> Option<DeviceUse> {
        let prompt = self.open.remove(tab_id)?;
        let answers = self.answers.entry(tab_id.to_owned()).or_default();
        answers.origin.clone_from(&prompt.origin);
        let list = if allow {
            &mut answers.allowed
        } else {
            &mut answers.refused
        };
        *list = list.or(prompt.devices);
        Some(prompt)
    }

    /// The page of the tab, or the tab, is gone. Returns whether a prompt closed.
    pub fn page_gone(&mut self, tab_id: &str) -> bool {
        self.answers.remove(tab_id);
        self.open.remove(tab_id).is_some()
    }

    /// The user removed the site's remembered answers: its open pages have to ask again too.
    pub fn forget_site(&mut self, origin: &str) {
        self.answers.retain(|_, answers| answers.origin != origin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAMERA: Devices = Devices {
        camera: true,
        microphone: false,
    };
    const MICROPHONE: Devices = Devices {
        camera: false,
        microphone: true,
    };
    const BOTH: Devices = Devices {
        camera: true,
        microphone: true,
    };
    const NONE: Devices = Devices {
        camera: false,
        microphone: false,
    };
    const SITE: &str = "https://meet.example";

    fn site(allowed: Devices, blocked: Devices) -> SiteDevices {
        SiteDevices {
            storage: None,
            origin: SITE.into(),
            allowed,
            blocked,
            notifications: None,
        }
    }

    fn open(p: &DevicePrompts, tab: &str) -> Option<Devices> {
        p.open().get(tab).map(|prompt| prompt.devices)
    }

    #[test]
    fn labels_name_the_devices() {
        assert_eq!(BOTH.label(), "camera and microphone");
        assert_eq!(CAMERA.label(), "camera");
        assert_eq!(MICROPHONE.label(), "microphone");
    }

    #[test]
    fn an_answer_counts_until_the_page_goes() {
        for allow in [true, false] {
            let after = if allow {
                Decision::Allow
            } else {
                Decision::Refuse
            };
            let mut p = DevicePrompts::default();
            assert_eq!(p.request("t", SITE, BOTH, None), Decision::Ask);
            assert_eq!(p.open()["t"].origin, SITE);
            assert_eq!(open(&p, "t"), Some(BOTH));
            assert_eq!(p.answer("t", allow).unwrap().devices, BOTH);
            assert_eq!(open(&p, "t"), None);
            // Asked again, also for less: the same answer, without a prompt.
            assert_eq!(p.request("t", SITE, BOTH, None), after);
            assert_eq!(p.request("t", SITE, CAMERA, None), after);
            // Another tab and the next page are asked anew.
            assert_eq!(p.request("u", SITE, BOTH, None), Decision::Ask);
            assert!(!p.page_gone("t"), "no prompt was open");
            assert_eq!(p.request("t", SITE, BOTH, None), Decision::Ask);
            assert!(p.page_gone("t"));
            assert_eq!(open(&p, "t"), None);
        }
    }

    #[test]
    fn only_what_is_not_answered_yet_is_asked() {
        let mut p = DevicePrompts::default();
        p.request("t", SITE, CAMERA, None);
        p.answer("t", true);
        assert_eq!(p.request("t", SITE, BOTH, None), Decision::Ask);
        assert_eq!(open(&p, "t"), Some(MICROPHONE));
        p.answer("t", false);
        assert_eq!(p.request("t", SITE, BOTH, None), Decision::Refuse);
        assert_eq!(p.request("t", SITE, CAMERA, None), Decision::Allow);
    }

    #[test]
    fn requests_at_the_same_time_share_one_prompt() {
        let mut p = DevicePrompts::default();
        p.request("t", SITE, CAMERA, None);
        assert_eq!(p.request("t", SITE, MICROPHONE, None), Decision::Ask);
        assert_eq!(open(&p, "t"), Some(BOTH));
        p.answer("t", true);
        assert_eq!(p.request("t", SITE, BOTH, None), Decision::Allow);
    }

    #[test]
    fn a_remembered_answer_needs_no_prompt() {
        let mut p = DevicePrompts::default();
        let allowed = site(CAMERA, NONE);
        assert_eq!(
            p.request("t", SITE, CAMERA, Some(&allowed)),
            Decision::Allow
        );
        assert_eq!(p.request("t", SITE, BOTH, Some(&allowed)), Decision::Ask);
        assert_eq!(open(&p, "t"), Some(MICROPHONE));
        let blocked = site(CAMERA, MICROPHONE);
        for (devices, decision) in [
            (CAMERA, Decision::Allow),
            (MICROPHONE, Decision::Refuse),
            (BOTH, Decision::Refuse),
        ] {
            assert_eq!(p.request("u", SITE, devices, Some(&blocked)), decision);
        }
        // A session file that says both: refused.
        let both = site(CAMERA, CAMERA);
        assert_eq!(p.request("u", SITE, CAMERA, Some(&both)), Decision::Refuse);
    }

    #[test]
    fn removing_a_site_ends_its_answers_in_open_pages() {
        let mut p = DevicePrompts::default();
        p.request("t", SITE, CAMERA, None);
        p.answer("t", true);
        p.forget_site("https://other.example");
        assert_eq!(p.request("t", SITE, CAMERA, None), Decision::Allow);
        p.forget_site(SITE);
        assert_eq!(p.request("t", SITE, CAMERA, None), Decision::Ask);
    }

    #[test]
    fn nothing_open_has_no_answer() {
        let mut p = DevicePrompts::default();
        assert_eq!(p.answer("t", true), None);
        assert_eq!(p.request("t", SITE, CAMERA, None), Decision::Ask);
    }
}
