//! Local browsing history, per space: one JSON object per line in the profile's
//! `history.jsonl` (decision 0006). Nothing here touches the network.
//!
//! A visit is appended as one line when it is recorded; a title that arrives later appends the
//! same visit again with the title (same space, URL and time: the later line wins on load).
//! Clearing and pruning rewrite the file atomically, and so does the append that leaves too many
//! such replaced lines behind. A line that does not parse (a crash during
//! an append) is skipped on load and the file is rewritten without it.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::import::{Added, ImportedVisit, imported_title, imported_url};
use crate::input::{is_web_url, loadable_url};
use crate::session::write_atomic;
use crate::types::State;

/// At most this many visits are kept (all spaces together); the oldest go first.
pub const MAX_HISTORY_VISITS: usize = 20_000;

/// Visits older than this (90 days) are dropped when the history is opened.
pub const MAX_HISTORY_AGE_SECS: u64 = 90 * 86_400;

/// How far past [`MAX_HISTORY_VISITS`] the history may grow before it is pruned and rewritten,
/// so a full history is not rewritten on every visit.
const PRUNE_SLACK: usize = 1_000;

/// How many lines a later one replaced may pile up in the file before it is rewritten: a page
/// that changes its title all the time appends one each time.
const MAX_REPLACED_LINES: usize = 1_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Visit {
    space: String,
    url: String,
    title: String,
    /// Unix seconds.
    at: u64,
}

/// One search result: a URL and its latest title (page text, may be empty).
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryMatch {
    pub url: String,
    pub title: String,
}

/// The visits of every space, oldest first, and the file they are written to (`None`: kept in
/// memory only).
#[derive(Debug, Default)]
pub struct History {
    visits: Vec<Visit>,
    path: Option<PathBuf>,
    /// Lines in the file that a later line replaced.
    replaced: usize,
    /// The file still holds visits that were deleted here (a rewrite failed), or visits that
    /// could not be read ([`History::unreadable`]).
    stale: bool,
    /// The visit each tab's last commit recorded (space, URL, time): only that visit takes the
    /// tab's title, so a title from a page that is being left never lands on another URL.
    recorded: HashMap<String, (String, String, u64)>,
}

impl History {
    /// Memory only, next to a file that could not be read: deleting visits reports an error,
    /// because the file keeps them.
    pub fn unreadable() -> History {
        History {
            stale: true,
            ..History::default()
        }
    }

    /// Reads the history at `path`; a missing file is an empty history. Lines that do not parse
    /// or whose URL is not `http(s)` are skipped, visits older than [`MAX_HISTORY_AGE_SECS`] and
    /// beyond [`MAX_HISTORY_VISITS`] are dropped, and the file is rewritten if anything was.
    /// Other I/O errors are returned (the caller keeps the file and records in memory only).
    pub fn open(path: &Path, now: u64) -> io::Result<History> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut visits: Vec<Visit> = Vec::new();
        let mut index: HashMap<(String, String, u64), usize> = HashMap::new();
        let mut lines = 0;
        for line in text.lines() {
            lines += 1;
            let Ok(mut visit) = serde_json::from_str::<Visit>(line) else {
                continue;
            };
            let Some(url) = loadable_url(&visit.url).filter(|u| is_web_url(u)) else {
                continue;
            };
            visit.url = url;
            let key = (visit.space.clone(), visit.url.clone(), visit.at);
            match index.get(&key) {
                Some(&i) => visits[i].title = visit.title,
                None => {
                    index.insert(key, visits.len());
                    visits.push(visit);
                }
            }
        }
        let mut history = History {
            visits,
            path: Some(path.to_owned()),
            replaced: 0,
            stale: false,
            recorded: HashMap::new(),
        };
        history.prune(now, MAX_HISTORY_VISITS);
        let clean = history.visits.len() == lines && (text.is_empty() || text.ends_with('\n'));
        if !clean {
            history.rewrite()?;
        }
        Ok(history)
    }

    /// Number of visits kept.
    pub fn len(&self) -> usize {
        self.visits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.visits.is_empty()
    }

    /// Records a visit of the tab's committed URL at `now`, if the tab's space records history
    /// and the URL is `http(s)` (never `about:`, `data:`, error pages or other schemes). The
    /// title comes later with [`History::retitle`]; favicons are never stored.
    pub fn record(&mut self, state: &State, tab_id: &str, now: u64) -> io::Result<()> {
        // A new commit ends the tab's old visit, whether or not this one is recorded.
        self.recorded.remove(tab_id);
        let Some(space) = state.space_of(tab_id).filter(|s| s.history) else {
            return Ok(());
        };
        let Some(tab) = space
            .pinned
            .iter()
            .chain(&space.tabs)
            .find(|t| t.id == tab_id)
        else {
            return Ok(());
        };
        if !is_web_url(&tab.url) {
            return Ok(());
        }
        let visit = Visit {
            space: space.id.clone(),
            url: tab.url.clone(),
            title: String::new(),
            at: now,
        };
        self.recorded.insert(
            tab_id.to_owned(),
            (visit.space.clone(), visit.url.clone(), visit.at),
        );
        if self.visits.last() == Some(&visit) {
            return Ok(());
        }
        self.visits.push(visit.clone());
        if self.visits.len() > MAX_HISTORY_VISITS + PRUNE_SLACK {
            self.prune(now, MAX_HISTORY_VISITS);
            return self.rewrite();
        }
        self.append(&visit)
    }

    /// Stores the tab's current title on the visit [`History::record`] stored for the tab's last
    /// commit. Nothing happens if the tab's URL is no longer that visit's URL (a typed
    /// navigation that has not committed yet) or the visit is gone.
    pub fn retitle(&mut self, state: &State, tab_id: &str) -> io::Result<()> {
        let Some(space) = state.space_of(tab_id).filter(|s| s.history) else {
            return Ok(());
        };
        let Some(tab) = space
            .pinned
            .iter()
            .chain(&space.tabs)
            .find(|t| t.id == tab_id)
        else {
            return Ok(());
        };
        let Some((space_id, url, at)) = self.recorded.get(tab_id) else {
            return Ok(());
        };
        if *space_id != space.id || *url != tab.url {
            return Ok(());
        }
        let Some(visit) = self
            .visits
            .iter_mut()
            .rev()
            .find(|v| v.space == *space_id && v.url == *url && v.at == *at)
        else {
            return Ok(());
        };
        if tab.title.is_empty() || visit.title == tab.title {
            return Ok(());
        }
        visit.title = tab.title.clone();
        let visit = visit.clone();
        if self.path.is_some() && self.replaced >= MAX_REPLACED_LINES {
            return self.rewrite();
        }
        self.replaced += 1;
        self.append(&visit)
    }

    /// Adds visits from another browser (#101) that the space does not have yet: the newest first,
    /// up to [`MAX_HISTORY_VISITS`], so they never push out a visit that is already here. Visits
    /// older than [`MAX_HISTORY_AGE_SECS`] or in the future are ignored. On an error nothing is added.
    pub fn import(
        &mut self,
        space_id: &str,
        mut visits: Vec<ImportedVisit>,
        now: u64,
    ) -> io::Result<Added> {
        let oldest = now.saturating_sub(MAX_HISTORY_AGE_SECS);
        visits.retain(|v| (oldest..=now).contains(&v.at));
        visits.sort_by_key(|v| std::cmp::Reverse(v.at));
        let mut result = Added::default();
        let mut new = Vec::new();
        let mut seen = HashSet::new();
        let before: HashSet<(String, u64)> = self
            .visits
            .iter()
            .filter(|v| v.space == space_id)
            .map(|v| (v.url.clone(), v.at))
            .collect();
        for visit in visits {
            let Some(url) = imported_url(&visit.url) else {
                continue;
            };
            let key = (url.clone(), visit.at);
            if seen.contains(&key) {
                continue;
            }
            if before.contains(&key) {
                result.known += 1;
            } else if self.visits.len() + new.len() >= MAX_HISTORY_VISITS {
                result.over_limit += 1;
            } else {
                new.push(Visit {
                    space: space_id.to_owned(),
                    url,
                    title: imported_title(&visit.title),
                    at: visit.at,
                });
            }
            seen.insert(key);
        }
        if new.is_empty() {
            return Ok(result);
        }
        result.added = new.len();
        let old = self.visits.clone();
        self.visits.extend(new);
        self.visits.sort_by_key(|v| v.at);
        if let Err(error) = self.rewrite() {
            self.visits = old;
            return Err(error);
        }
        Ok(result)
    }

    /// Deletes the space's visits at or after `since` (all of them with `None`).
    pub fn clear(&mut self, space_id: &str, since: Option<u64>) -> io::Result<()> {
        let before = self.visits.len();
        self.visits
            .retain(|v| v.space != space_id || since.is_some_and(|since| v.at < since));
        if self.visits.len() == before && !self.stale {
            return Ok(());
        }
        self.rewrite()
    }

    /// Deletes every visit, also those of spaces that no longer exist.
    pub fn clear_all(&mut self) -> io::Result<()> {
        self.visits.clear();
        self.rewrite()
    }

    /// The space's visited pages whose URL or title contains `needle` (case-insensitive), best
    /// first by frecency (visit count weighted by age), at most `limit`. An empty needle finds
    /// nothing.
    pub fn search(
        &self,
        space_id: &str,
        needle: &str,
        now: u64,
        limit: usize,
    ) -> Vec<HistoryMatch> {
        let needle = needle.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        struct Page<'a> {
            score: u64,
            last: u64,
            title: &'a str,
        }
        let mut pages: HashMap<&str, Page> = HashMap::new();
        for v in self.visits.iter().filter(|v| v.space == space_id) {
            let page = pages.entry(&v.url).or_insert(Page {
                score: 0,
                last: 0,
                title: "",
            });
            page.score += weight(now.saturating_sub(v.at));
            page.last = page.last.max(v.at);
            if !v.title.is_empty() {
                page.title = &v.title;
            }
        }
        let mut found: Vec<(&str, Page)> = pages
            .into_iter()
            .filter(|(url, p)| {
                url.to_lowercase().contains(&needle) || p.title.to_lowercase().contains(&needle)
            })
            .collect();
        found.sort_by(|(ua, a), (ub, b)| {
            b.score
                .cmp(&a.score)
                .then(b.last.cmp(&a.last))
                .then(ua.cmp(ub))
        });
        found
            .into_iter()
            .take(limit)
            .map(|(url, p)| HistoryMatch {
                url: url.to_owned(),
                title: p.title.to_owned(),
            })
            .collect()
    }

    /// Drops visits older than [`MAX_HISTORY_AGE_SECS`] and the oldest beyond `max`.
    fn prune(&mut self, now: u64, max: usize) {
        let oldest = now.saturating_sub(MAX_HISTORY_AGE_SECS);
        self.visits.retain(|v| v.at >= oldest);
        self.visits.sort_by_key(|v| v.at);
        let extra = self.visits.len().saturating_sub(max);
        self.visits.drain(..extra);
    }

    fn append(&self, visit: &Visit) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut options = fs::OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut line = serde_json::to_vec(visit)?;
        line.push(b'\n');
        // One write per line: a crash leaves at most one torn line, skipped on load.
        options.open(path)?.write_all(&line)
    }

    fn rewrite(&mut self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return match self.stale {
                true => Err(io::Error::other("the history file could not be read")),
                false => Ok(()),
            };
        };
        self.stale = true;
        let mut text = Vec::new();
        for visit in &self.visits {
            text.extend(serde_json::to_vec(visit)?);
            text.push(b'\n');
        }
        write_atomic(path, &text)?;
        self.replaced = 0;
        self.stale = false;
        Ok(())
    }
}

/// Frecency weight of one visit by its age in seconds.
fn weight(age: u64) -> u64 {
    const DAY: u64 = 86_400;
    match age / DAY {
        0..4 => 100,
        4..14 => 70,
        14..31 => 50,
        31..90 => 30,
        _ => 10,
    }
}
