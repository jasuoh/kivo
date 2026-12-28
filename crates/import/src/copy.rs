//! Private copies of another browser's databases. That browser may hold a lock on the original, and
//! opening it could change it.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, OpenFlags};

use crate::Error;

/// SQLite's files next to a database: changes that are not in it yet, or that must be undone.
const SIDE_FILES: [&str; 2] = ["-wal", "-journal"];

/// Larger files are not copied.
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// How often to try for a copy that the other browser did not write into meanwhile.
const ATTEMPTS: u32 = 10;
const RETRY_DELAY: Duration = Duration::from_millis(200);

/// A folder only the user can read, deleted when dropped.
pub struct Scratch(PathBuf);

impl Scratch {
    /// Creates `dir`, in place of what a crash may have left there.
    pub fn create(dir: &Path) -> io::Result<Self> {
        match fs::remove_dir_all(dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(dir)?;
        Ok(Self(dir.to_owned()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs `read` on a copy of the database at `path`; `None` if there is no such file.
pub fn with_copy<T>(
    path: &Path,
    scratch: &Path,
    read: impl FnOnce(&Connection) -> T,
) -> Result<Option<T>, Error> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let scratch = Scratch::create(scratch)?;
    let copy = scratch.0.join("copy.sqlite");
    copy_database(path, &copy)?;
    // Writable: SQLite first applies what the side files hold.
    let connection = Connection::open_with_flags(
        &copy,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.pragma_update(None, "trusted_schema", false)?;
    Ok(Some(read(&connection)))
}

fn copy_database(from: &Path, to: &Path) -> io::Result<()> {
    let copy = || {
        for suffix in std::iter::once("").chain(SIDE_FILES) {
            copy_file(&with_suffix(from, suffix), &with_suffix(to, suffix))?;
        }
        Ok(())
    };
    until_unchanged(|| stamps(from), copy, RETRY_DELAY)
}

/// Copies again until the source had the same `stamp` before and after.
fn until_unchanged<T: PartialEq>(
    mut stamp: impl FnMut() -> io::Result<T>,
    mut copy: impl FnMut() -> io::Result<()>,
    delay: Duration,
) -> io::Result<()> {
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(delay);
        }
        let before = stamp()?;
        copy()?;
        if stamp()? == before {
            return Ok(());
        }
    }
    Err(io::Error::other("the other browser is writing to it"))
}

/// Size and time of the last change of the database and its side files.
fn stamps(path: &Path) -> io::Result<Vec<Option<(u64, SystemTime)>>> {
    std::iter::once("")
        .chain(SIDE_FILES)
        .map(|suffix| match fs::metadata(with_suffix(path, suffix)) {
            Ok(m) => Ok(Some((m.len(), m.modified()?))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        })
        .collect()
}

/// Copies the content only: the copy must be writable. A missing file leaves none at `to`.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    match fs::remove_file(to) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut source = match open(from) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        file => file?,
    };
    io::copy(&mut source, &mut File::create_new(to)?).map(|_| ())
}

/// Opens a regular file of a sensible size (opening a pipe would wait forever).
pub fn open(path: &Path) -> io::Result<File> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err(io::Error::other("not a file, or too large"));
    }
    File::open(path)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many copies it takes if the source changes during the first `changes`.
    fn copies(changes: u32) -> io::Result<u32> {
        let written = std::cell::Cell::new(0);
        let mut copies = 0;
        let copy = || {
            copies += 1;
            written.set(written.get().max(copies.min(changes)));
            Ok(())
        };
        until_unchanged(|| Ok(written.get()), copy, Duration::ZERO)?;
        Ok(copies)
    }

    #[test]
    fn a_copy_the_browser_wrote_into_is_made_again() {
        assert_eq!(copies(0).unwrap(), 1);
        assert_eq!(copies(2).unwrap(), 3);
        assert!(copies(u32::MAX).is_err(), "it gives up");
    }
}
