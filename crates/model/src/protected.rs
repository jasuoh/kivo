//! When the chrome asks "Play protected content on <origin>?" (Widevine opt-in, #89).
//!
//! A page asking for the Widevine key system (EME `requestMediaKeySystemAccess`) gets the
//! prompt at most once per page load, and never once the user allowed protected content. The
//! page learns nothing from it: its request fails as it would without a CDM, whatever the user
//! answers.

use std::collections::HashMap;

use crate::input::origin;

/// The open prompts by tab, and which page load of each tab already asked.
#[derive(Debug, Default)]
pub struct ProtectedContentPrompts {
    /// Per tab: the page load that asked last (load ids are unique across webviews).
    asked: HashMap<String, u64>,
    /// Per tab: the origin its open prompt shows.
    open: HashMap<String, String>,
}

impl ProtectedContentPrompts {
    /// A page in `tab_id` asked for Widevine during page load `load`; `page_url` is the main
    /// frame URL CEF reports. Opens the tab's prompt and returns `true`, unless protected content
    /// is already `allowed` or this page load asked before (whatever the answer was).
    pub fn request(&mut self, allowed: bool, tab_id: &str, load: u64, page_url: &str) -> bool {
        if allowed || self.asked.get(tab_id) == Some(&load) {
            return false;
        }
        self.asked.insert(tab_id.to_owned(), load);
        self.open.insert(tab_id.to_owned(), origin(page_url));
        true
    }

    /// The open prompts: tab id to the origin shown.
    pub fn open(&self) -> &HashMap<String, String> {
        &self.open
    }

    /// The user answered the tab's prompt (Allow or Not now): it closes. `false` if none was open.
    pub fn answer(&mut self, tab_id: &str) -> bool {
        self.open.remove(tab_id).is_some()
    }

    /// The user allowed protected content: every open prompt closes.
    pub fn close_all(&mut self) {
        self.open.clear();
    }

    /// The tab committed `url`: a prompt for another origin closes (it would name a page the
    /// tab no longer shows). Returns whether one closed.
    pub fn navigated(&mut self, tab_id: &str, url: &str) -> bool {
        if self.open.get(tab_id).is_some_and(|o| *o != origin(url)) {
            self.open.remove(tab_id);
            return true;
        }
        false
    }

    /// The tab or its webview is gone.
    pub fn forget(&mut self, tab_id: &str) {
        self.asked.remove(tab_id);
        self.open.remove(tab_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://video.example/watch?v=1";

    #[test]
    fn no_prompt_without_a_request_or_once_allowed() {
        let mut p = ProtectedContentPrompts::default();
        assert!(p.open().is_empty());
        assert!(!p.request(true, "t1", 1, PAGE));
        assert!(p.open().is_empty());
    }

    #[test]
    fn a_request_prompts_once_per_page_load_with_the_origin() {
        let mut p = ProtectedContentPrompts::default();
        assert!(p.request(false, "t1", 1, PAGE));
        assert_eq!(
            p.open().get("t1").map(String::as_str),
            Some("https://video.example")
        );
        // The page asks again (a loop): nothing new.
        assert!(!p.request(false, "t1", 1, PAGE));
        assert_eq!(p.open().len(), 1);
    }

    #[test]
    fn not_now_is_not_asked_again_in_the_same_page_load() {
        let mut p = ProtectedContentPrompts::default();
        p.request(false, "t1", 1, PAGE);
        assert!(p.answer("t1"));
        assert!(!p.request(false, "t1", 1, PAGE));
        assert!(p.open().is_empty());
        assert!(!p.answer("t1"));
        // The next page load may ask once more.
        assert!(p.request(false, "t1", 2, PAGE));
    }

    #[test]
    fn allow_closes_every_prompt_and_is_remembered_by_the_caller() {
        let mut p = ProtectedContentPrompts::default();
        p.request(false, "t1", 1, PAGE);
        p.request(false, "t2", 2, "https://other.example/");
        p.close_all();
        assert!(p.open().is_empty());
        // Allowed (the setting in `State`): no prompt in any later page load.
        assert!(!p.request(true, "t1", 3, PAGE));
    }

    #[test]
    fn a_prompt_closes_when_its_tab_leaves_the_origin() {
        let mut p = ProtectedContentPrompts::default();
        p.request(false, "t1", 1, PAGE);
        assert!(!p.navigated("t1", "https://video.example/other"));
        assert!(p.navigated("t1", "https://elsewhere.example/"));
        assert!(p.open().is_empty());
    }

    #[test]
    fn tabs_are_independent_and_forgotten() {
        let mut p = ProtectedContentPrompts::default();
        assert!(p.request(false, "t1", 1, PAGE));
        assert!(p.request(false, "t2", 2, PAGE));
        p.forget("t1");
        assert_eq!(p.open().len(), 1);
        assert!(p.request(false, "t1", 1, PAGE));
    }
}
