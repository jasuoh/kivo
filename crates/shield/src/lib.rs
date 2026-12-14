//! Ad and tracker blocking on top of Brave's `adblock` crate (MPL-2.0).
//!
//! Filter lists are plain text in EasyList / uBlock Origin syntax; `scripts/fetch_filters.py`
//! downloads them. The compiled engine can be cached with [`Shield::serialize`] and reloaded
//! with [`Shield::deserialize`] for fast startup.

use adblock::Engine;
use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;

pub use adblock::engine::DeserializationError;

/// What to do with one network request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Block,
    /// Load this URL instead (for example with a tracking parameter removed).
    Redirect(String),
}

/// A compiled set of filter lists plus an on/off switch.
pub struct Shield {
    engine: Engine,
    enabled: bool,
}

impl Shield {
    /// Compiles the given filter list texts into one engine. Invalid lines are skipped.
    pub fn from_lists(lists: &[String]) -> Shield {
        let mut set = FilterSet::new(false);
        for list in lists {
            set.add_filter_list(list.clone(), ParseOptions::default());
        }
        Shield {
            engine: Engine::new_with_filter_set(set),
            enabled: true,
        }
    }

    /// Decides a request. `request_type` is a resource type such as `"document"`,
    /// `"script"`, `"image"` or `"xmlhttprequest"`; `source_url` is the page that makes it.
    pub fn check(&self, url: &str, source_url: &str, request_type: &str) -> Decision {
        if !self.enabled {
            return Decision::Allow;
        }
        let Ok(request) = Request::new(url, source_url, request_type, "get") else {
            return Decision::Allow;
        };
        let result = self.engine.check_network_request(&request);
        // No redirect resources are loaded (uBlock Origin's are GPL), so `$redirect` rules
        // fall back to a plain block.
        if result.should_block() {
            Decision::Block
        } else if let Some(clean_url) = result.rewritten_url {
            Decision::Redirect(clean_url)
        } else {
            Decision::Allow
        }
    }

    /// CSS that hides the elements the lists want hidden on `url`: site-specific rules plus
    /// generic rules that are not plain `.class` / `#id` selectors. Empty when disabled.
    pub fn cosmetic_css(&self, url: &str) -> String {
        if !self.enabled {
            return String::new();
        }
        let resources = self.engine.url_cosmetic_resources(url);
        let mut selectors: Vec<String> = resources.hide_selectors.into_iter().collect();
        if selectors.is_empty() {
            return String::new();
        }
        selectors.sort();
        format!("{} {{ display: none !important; }}", selectors.join(",\n"))
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// The compiled engine as bytes, for an on-disk cache. Only valid for the same
    /// `adblock` crate version.
    pub fn serialize(&self) -> Vec<u8> {
        self.engine.serialize()
    }

    /// Rebuilds a shield from [`Shield::serialize`] output. The result is enabled.
    pub fn deserialize(bytes: &[u8]) -> Result<Shield, DeserializationError> {
        let mut engine = Engine::default();
        engine.deserialize(bytes)?;
        Ok(Shield {
            engine,
            enabled: true,
        })
    }
}
