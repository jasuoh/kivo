//! Firefox: bookmarks and history are both in the SQLite database `places.sqlite`.

use std::path::Path;

use rusqlite::Connection;
use suvo_model::{ImportedBookmark, ImportedVisit, MAX_IMPORTED_URL_BYTES};

use crate::copy::with_copy;
use crate::{Error, MAX_ROWS, Profile, text};

pub fn read(dir: &Path, scratch: &Path, history: bool, since: u64) -> Profile {
    let read = with_copy(&dir.join("places.sqlite"), scratch, |db| Profile {
        bookmarks: bookmarks(db),
        visits: match history {
            true => visits(db, since),
            false => Ok(Vec::new()),
        },
    });
    match read {
        Ok(Some(profile)) => profile,
        Ok(None) => Profile {
            bookmarks: Ok(Vec::new()),
            visits: Ok(Vec::new()),
        },
        Err(error) => Profile {
            visits: Err(Error::Io(std::io::Error::other(error.to_string()))),
            bookmarks: Err(error),
        },
    }
}

/// Folder by folder. A tag is stored as a folder below `tags________` with a nameless copy of the
/// bookmark in it: not a bookmark.
fn bookmarks(db: &Connection) -> Result<Vec<ImportedBookmark>, Error> {
    let mut statement = db.prepare(
        "SELECT p.url, coalesce(b.title, p.title)
         FROM moz_bookmarks b JOIN moz_places p ON p.id = b.fk
         LEFT JOIN moz_bookmarks folder ON folder.id = b.parent
         LEFT JOIN moz_bookmarks above ON above.id = folder.parent
         WHERE b.type = 1 AND above.guid IS NOT 'tags________' AND length(p.url) <= ?1
         ORDER BY b.parent, b.position LIMIT ?2",
    )?;
    let rows = statement.query_map((MAX_IMPORTED_URL_BYTES as i64, MAX_ROWS), |row| {
        Ok(ImportedBookmark {
            url: text(row, 0)?,
            title: text(row, 1)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The pages that were shown: `hidden` marks frames and pages that only redirected; visit types 4
/// and 8 are frames, 7 is a download.
fn visits(db: &Connection, since: u64) -> Result<Vec<ImportedVisit>, Error> {
    let mut statement = db.prepare(
        "SELECT p.url, p.title, v.visit_date / 1000000
         FROM moz_historyvisits v JOIN moz_places p ON p.id = v.place_id
         WHERE v.visit_date >= ?1 * 1000000 AND p.hidden = 0 AND v.visit_type NOT IN (4, 7, 8)
           AND length(p.url) <= ?2
         ORDER BY v.visit_date DESC LIMIT ?3",
    )?;
    let limits = (since as i64, MAX_IMPORTED_URL_BYTES as i64, MAX_ROWS);
    let rows = statement.query_map(limits, |row| {
        Ok(ImportedVisit {
            url: text(row, 0)?,
            title: text(row, 1)?,
            at: row.get::<_, i64>(2)?.max(0) as u64,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
