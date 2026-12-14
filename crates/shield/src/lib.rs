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
            set.add_filter_list(preprocess(list), ParseOptions::default());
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

/// Evaluates uBlock Origin's `!#if <token>` / `!#if !<token>` / `!#else` / `!#endif` blocks,
/// which `adblock` would otherwise read as comments (loading every branch). Only
/// `env_chromium` is true for this browser; every other token is false.
fn preprocess(list: &str) -> String {
    // One entry per open `!#if`: is this branch active?
    let mut stack: Vec<bool> = Vec::new();
    let mut out = String::with_capacity(list.len());
    for line in list.lines() {
        let active = stack.last().copied().unwrap_or(true);
        if let Some(condition) = line.strip_prefix("!#if ") {
            let condition = condition.trim();
            let (negated, token) = match condition.strip_prefix('!') {
                Some(token) => (true, token),
                None => (false, condition),
            };
            stack.push(active && ((token == "env_chromium") != negated));
        } else if line.starts_with("!#else") {
            let outer = stack.len() < 2 || stack[stack.len() - 2];
            if let Some(top) = stack.last_mut() {
                *top = outer && !*top;
            }
        } else if line.starts_with("!#endif") {
            stack.pop();
        } else if active {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::preprocess;

    #[test]
    fn keeps_lines_outside_conditionals() {
        assert_eq!(preprocess("a\nb\n"), "a\nb\n");
    }

    #[test]
    fn keeps_true_branch_and_drops_false_branch() {
        let list = "!#if env_chromium\nyes\n!#else\nno\n!#endif\nafter\n";
        assert_eq!(preprocess(list), "yes\nafter\n");
    }

    #[test]
    fn negation_and_unknown_tokens() {
        assert_eq!(preprocess("!#if !env_firefox\nyes\n!#endif\n"), "yes\n");
        assert_eq!(preprocess("!#if cap_html_filtering\nno\n!#endif\n"), "");
        assert_eq!(preprocess("!#if some_future_flag\nno\n!#endif\n"), "");
    }

    #[test]
    fn nested_blocks_inside_a_false_block_stay_dropped() {
        let list =
            "!#if env_mobile\n!#if env_chromium\nno\n!#else\nno2\n!#endif\nno3\n!#endif\nend\n";
        assert_eq!(preprocess(list), "end\n");
    }

    #[test]
    fn unbalanced_endif_is_ignored() {
        assert_eq!(preprocess("a\n!#endif\nb\n"), "a\nb\n");
    }
}
