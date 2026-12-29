//! Bookmarks and visits read from another browser on this machine (#101), and what they become in
//! a space. Reading them is `crates/import`. All of it is page text: untrusted.

use std::collections::HashSet;
use std::sync::Arc;

use crate::apply::{ModelError, new_id};
use crate::input::{is_web_url, loadable_url};
use crate::types::{Bookmark, State};

/// An import adds bookmarks to a space only up to this many: they are part of the bookmarks file.
pub const MAX_BOOKMARKS: usize = 10_000;

/// Longer addresses are not imported.
pub const MAX_IMPORTED_URL_BYTES: usize = 8 * 1024;

/// Longer titles are cut.
const MAX_TITLE_CHARS: usize = 1000;

/// A profile of another browser that can be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSource {
    /// Names the source in [`crate::Command::Import`].
    pub id: String,
    /// "Google Chrome".
    pub browser: String,
    /// The profile's name in that browser.
    pub profile: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedBookmark {
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedVisit {
    pub url: String,
    pub title: String,
    /// Unix seconds.
    pub at: u64,
}

/// What an import did. Entries that are no web page, too old or twice in the source are not counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Added {
    pub added: usize,
    /// Already there before.
    pub known: usize,
    /// Left out because Suvo keeps no more.
    pub over_limit: usize,
}

/// The URL as Suvo stores it; `None` if it is no web page or too long.
pub(crate) fn imported_url(url: &str) -> Option<String> {
    loadable_url(url).filter(|u| is_web_url(u) && u.len() <= MAX_IMPORTED_URL_BYTES)
}

pub(crate) fn imported_title(title: &str) -> String {
    title.chars().take(MAX_TITLE_CHARS).collect()
}

impl State {
    /// Adds the bookmarks whose URL the space does not have yet, in their order.
    pub fn import_bookmarks(
        &mut self,
        space_id: &str,
        bookmarks: Vec<ImportedBookmark>,
    ) -> Result<Added, ModelError> {
        let space = self
            .spaces
            .iter_mut()
            .find(|s| s.id == space_id)
            .ok_or_else(|| ModelError::UnknownSpace(space_id.to_owned()))?;
        let before: HashSet<String> = space.bookmarks.iter().map(|b| b.url.clone()).collect();
        let list = Arc::make_mut(&mut space.bookmarks);
        let mut seen = HashSet::new();
        let mut result = Added::default();
        for bookmark in bookmarks {
            let Some(url) = imported_url(&bookmark.url) else {
                continue;
            };
            if !seen.insert(url.clone()) {
                continue;
            }
            if before.contains(&url) {
                result.known += 1;
            } else if list.len() >= MAX_BOOKMARKS {
                result.over_limit += 1;
            } else {
                result.added += 1;
                list.push(Bookmark {
                    id: new_id(),
                    url,
                    title: imported_title(&bookmark.title),
                });
            }
        }
        Ok(result)
    }
}
