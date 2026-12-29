//! Reads the sample profiles (`scripts/make_import_samples.py`): fictional data only.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use suvo_import::{Profile, Source, read, sources};
use suvo_model::{ImportedBookmark, ImportedVisit};

/// `NOW` in `scripts/make_import_samples.py`.
const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;

/// A home folder of its own, deleted at the end.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("suvo-import-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// Copies a sample to `to` in the home folder.
    fn install(&self, sample: &str, to: &str) -> PathBuf {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/sample/import");
        let to = self.0.join(to);
        copy_dir(&from.join(sample), &to);
        to
    }

    fn sources(&self) -> Vec<Source> {
        sources(&self.0, &self.0.join(".config"))
    }

    fn names(&self) -> Vec<(String, String)> {
        let names = |s: Source| (s.info.browser, s.info.profile);
        self.sources().into_iter().map(names).collect()
    }

    fn scratch(&self) -> PathBuf {
        self.0.join("scratch")
    }

    /// Reads the only source.
    fn read(&self) -> Profile {
        let sources = self.sources();
        assert_eq!(sources.len(), 1);
        let profile = read(&sources[0], &self.scratch(), true, NOW);
        assert!(!self.scratch().exists(), "the copies are gone");
        profile
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).unwrap();
        }
    }
}

fn mark(url: &str, title: &str) -> ImportedBookmark {
    ImportedBookmark {
        url: url.into(),
        title: title.into(),
    }
}

fn visit(url: &str, title: &str, at: u64) -> ImportedVisit {
    ImportedVisit {
        url: url.into(),
        title: title.into(),
        at,
    }
}

fn pair(browser: &str, profile: &str) -> (String, String) {
    (browser.into(), profile.into())
}

const CHROME: &str = ".config/google-chrome";
const FIREFOX: &str = ".mozilla/firefox";

#[test]
fn finds_the_profiles_of_every_browser() {
    let home = Home::new("find");
    assert_eq!(home.names(), []);
    home.install("chromium", CHROME);
    let chromium = home.install("chromium", "snap/chromium/common/chromium");
    home.install(
        "chromium",
        ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser",
    );
    home.install("firefox", FIREFOX);
    // Firefox 147 and later put new profiles there.
    home.install("firefox", ".config/mozilla/firefox");
    // A second profile without a name, one that was never used, and Chromium's own ones.
    copy_dir(&chromium.join("Default"), &chromium.join("Profile 2"));
    copy_dir(&chromium.join("Default"), &chromium.join("System Profile"));
    fs::create_dir(chromium.join("Profile 3")).unwrap();
    assert_eq!(
        home.names(),
        [
            pair("Google Chrome", "Robin"),
            pair("Chromium", "Robin"),
            pair("Chromium", "Profile 2"),
            pair("Brave", "Robin"),
            pair("Firefox", "default-release"),
            pair("Firefox", "default-release"),
        ]
    );
    let mut ids: Vec<_> = home.sources().into_iter().map(|s| s.info.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 6, "every source has its own id");
}

#[cfg(unix)]
#[test]
fn a_folder_reached_twice_is_listed_once() {
    let home = Home::new("twice");
    home.install("firefox", ".config/mozilla/firefox");
    std::os::unix::fs::symlink(home.0.join(".config/mozilla"), home.0.join(".mozilla")).unwrap();
    assert_eq!(home.names(), [pair("Firefox", "default-release")]);
}

#[test]
fn reads_a_chromium_profile() {
    let home = Home::new("chromium");
    home.install("chromium", CHROME);
    let profile = home.read();
    assert_eq!(
        profile.bookmarks.unwrap(),
        [
            mark("https://garden.example/", "Garden club"),
            mark("https://recipes.example/plum-cake", "Plum cake"),
            mark("javascript:void(0)", "Bookmarklet"),
            mark("https://garden.example/", "Garden club again"),
            // From the account's own file.
            mark("https://library.example/", "Library"),
        ]
    );
    // No frame, no redirect source, nothing older than 90 days.
    assert_eq!(
        profile.visits.unwrap(),
        [
            visit("https://garden.example/", "Garden club", NOW - 60),
            visit("https://news.example/today", "News of today", NOW - 3600),
            visit("https://garden.example/", "Garden club", NOW - 2 * DAY),
        ]
    );
}

#[test]
fn reads_a_firefox_profile() {
    let home = Home::new("firefox");
    home.install("firefox", FIREFOX);
    let profile = home.read();
    // No tag, and the page's title for a bookmark without one.
    assert_eq!(
        profile.bookmarks.unwrap(),
        [
            mark("place:sort=8&maxResults=10", "Most visited"),
            mark("https://trains.example/", "Train times"),
            mark("https://maps.example/", ""),
        ]
    );
    assert_eq!(
        profile.visits.unwrap(),
        [
            visit("https://trains.example/", "Trains", NOW - 60),
            visit("https://maps.example/", "", NOW - 3600),
            visit("https://trains.example/", "Trains", NOW - DAY),
        ]
    );
}

#[test]
fn a_running_browser_keeps_its_lock_and_its_file() {
    let home = Home::new("locked");
    let path = home.install("firefox", FIREFOX);
    let path = path.join("abcd1234.default-release/places.sqlite");
    let running = Connection::open(&path).unwrap();
    // As Firefox: write-ahead log, and what it wrote last is only in there.
    running.pragma_update(None, "journal_mode", "wal").unwrap();
    running
        .pragma_update(None, "locking_mode", "exclusive")
        .unwrap();
    running
        .execute(
            "INSERT INTO moz_historyvisits(place_id, visit_date, visit_type) VALUES (2, ?, 1)",
            [(NOW as i64 - 5) * 1_000_000],
        )
        .unwrap();
    let other = Connection::open(&path).unwrap();
    other.busy_timeout(std::time::Duration::ZERO).unwrap();
    assert!(
        other
            .query_row("SELECT count(*) FROM moz_places", [], |_| Ok(()))
            .is_err(),
        "the original is locked"
    );
    drop(other);
    let before = fs::read(&path).unwrap();
    let profile = home.read();
    assert_eq!(
        profile.visits.unwrap()[0],
        visit("https://maps.example/", "", NOW - 5)
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    running
        .execute("DELETE FROM moz_historyvisits", [])
        .expect("the browser can go on writing");
}

#[test]
fn a_change_that_is_not_finished_is_undone_in_the_copy() {
    let home = Home::new("journal");
    let path = home.install("chromium", CHROME).join("Default");
    let running = Connection::open(path.join("History")).unwrap();
    // So little cache that the change reaches the file before it is committed.
    running.pragma_update(None, "cache_size", 1).unwrap();
    running
        .execute_batch(
            "BEGIN; UPDATE urls SET title = 'half done' || hex(zeroblob(1500));
             DELETE FROM visits;",
        )
        .unwrap();
    assert!(path.join("History-journal").exists());
    let bytes = fs::read(path.join("History")).unwrap();
    assert!(
        bytes.windows(9).any(|w| w == b"half done"),
        "the file holds a part of it"
    );
    let visits = home.read().visits.unwrap();
    assert_eq!(visits.len(), 3);
    assert_eq!(visits[0].title, "Garden club");
}

#[test]
fn history_is_read_only_when_it_is_wanted() {
    let home = Home::new("unwanted");
    home.install("chromium", CHROME);
    let profile = read(&home.sources()[0], &home.scratch(), false, NOW);
    assert_eq!(profile.visits.unwrap(), []);
    assert_eq!(profile.bookmarks.unwrap().len(), 5);
}

#[test]
fn a_damaged_file_does_not_stop_the_other_one() {
    let home = Home::new("damaged");
    let path = home.install("chromium", CHROME).join("Default");
    fs::write(
        path.join("History"),
        "not a database, but long enough to look like one",
    )
    .unwrap();
    let profile = home.read();
    assert!(profile.visits.is_err());
    assert_eq!(profile.bookmarks.unwrap().len(), 5);

    home.install("chromium", CHROME);
    fs::write(path.join("AccountBookmarks"), "{").unwrap();
    let profile = home.read();
    assert!(profile.bookmarks.is_err());
    assert_eq!(profile.visits.unwrap().len(), 3);
}

#[test]
fn a_missing_file_is_an_empty_one() {
    let home = Home::new("missing");
    let path = home.install("chromium", CHROME).join("Default");
    fs::remove_file(path.join("History")).unwrap();
    fs::remove_file(path.join("AccountBookmarks")).unwrap();
    let profile = home.read();
    assert_eq!(profile.visits.unwrap(), []);
    assert_eq!(profile.bookmarks.unwrap().len(), 4);
}

#[test]
fn text_that_is_no_utf8_is_read_anyway() {
    let home = Home::new("utf8");
    let path = home.install("chromium", CHROME).join("Default/History");
    Connection::open(path)
        .unwrap()
        .execute("UPDATE urls SET title = CAST(x'41ff' AS TEXT)", [])
        .unwrap();
    assert_eq!(home.read().visits.unwrap()[0].title, "A\u{fffd}");
}

#[cfg(unix)]
#[test]
fn copies_are_private_and_leftovers_are_removed() {
    use std::os::unix::fs::PermissionsExt as _;
    let home = Home::new("private");
    home.install("chromium", CHROME);
    // Left by a crash.
    fs::create_dir(home.scratch()).unwrap();
    fs::write(home.scratch().join("copy.sqlite-wal"), "old").unwrap();
    assert_eq!(home.read().visits.unwrap().len(), 3);
    let scratch = suvo_import::Scratch::create(&home.scratch()).unwrap();
    let mode = fs::metadata(home.scratch()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    drop(scratch);
    assert!(!home.scratch().exists());
}
