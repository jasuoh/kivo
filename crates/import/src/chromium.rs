//! Chrome, Chromium and Brave: `Bookmarks` is JSON, `History` an SQLite database.

use std::io::{self, BufReader, Read as _};
use std::path::Path;

use rusqlite::Connection;
use serde_json::Value;
use suvo_model::{ImportedBookmark, ImportedVisit, MAX_IMPORTED_URL_BYTES};

use crate::copy::{open, with_copy};
use crate::{Error, MAX_ROWS, text};

/// The profile's own bookmarks, and those of the account it is signed in to.
const BOOKMARK_FILES: [&str; 2] = ["Bookmarks", "AccountBookmarks"];

/// A larger JSON file is refused as cut off.
const MAX_JSON_BYTES: u64 = 64 * 1024 * 1024;

/// Seconds from Chromium's epoch, 1601, to 1970.
const EPOCH_SECS: i64 = 11_644_473_600;

/// Reads a JSON file; `None` if it does not exist.
pub fn json(path: &Path) -> Result<Option<Value>, Error> {
    match open(path) {
        Ok(file) => {
            let reader = BufReader::new(file.take(MAX_JSON_BYTES));
            Ok(Some(serde_json::from_reader(reader)?))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// The bookmarks of all folders, in the order the browser shows them.
pub fn bookmarks(dir: &Path) -> Result<Vec<ImportedBookmark>, Error> {
    let mut found = Vec::new();
    for name in BOOKMARK_FILES {
        let Some(file) = json(&dir.join(name))? else {
            continue;
        };
        for root in ["bookmark_bar", "other", "synced"] {
            collect(&file["roots"][root], &mut found);
        }
    }
    Ok(found)
}

/// `serde_json` limits how deep the folders go.
fn collect(node: &Value, found: &mut Vec<ImportedBookmark>) {
    if let (Some("url"), Some(url)) = (node["type"].as_str(), node["url"].as_str()) {
        found.push(ImportedBookmark {
            url: url.to_owned(),
            title: node["name"].as_str().unwrap_or_default().to_owned(),
        });
    }
    for child in node["children"].as_array().into_iter().flatten() {
        collect(child, found);
    }
}

pub fn visits(dir: &Path, scratch: &Path, since: u64) -> Result<Vec<ImportedVisit>, Error> {
    with_copy(&dir.join("History"), scratch, |db| query(db, since))?.unwrap_or(Ok(Vec::new()))
}

/// The pages that were shown: no frames (transition types 3 and 4), and of a chain of redirects
/// only the end (0x20000000).
fn query(db: &Connection, since: u64) -> Result<Vec<ImportedVisit>, Error> {
    let mut statement = db.prepare(
        "SELECT u.url, u.title, v.visit_time / 1000000 - ?1
         FROM visits v JOIN urls u ON u.id = v.url
         WHERE v.visit_time >= (?2 + ?1) * 1000000 AND u.hidden = 0
           AND v.transition & 0xff NOT IN (3, 4) AND v.transition & 0x20000000 != 0
           AND length(u.url) <= ?3
         ORDER BY v.visit_time DESC LIMIT ?4",
    )?;
    let limits = (
        EPOCH_SECS,
        since as i64,
        MAX_IMPORTED_URL_BYTES as i64,
        MAX_ROWS,
    );
    let rows = statement.query_map(limits, |row| {
        Ok(ImportedVisit {
            url: text(row, 0)?,
            title: text(row, 1)?,
            at: row.get::<_, i64>(2)?.max(0) as u64,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
