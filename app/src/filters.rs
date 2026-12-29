//! The shield's filter lists: every `*.txt` in the first of these directories that has any with
//! rules, compiled once and cached in the profile (mode 0600) for fast startup. Only that first
//! directory is used, so a release package, which ships its lists in 2., ignores 3. and 4.
//! A directory another local user could write to, or with such a list, is skipped ([`trusted`]):
//!
//! 1. `updated-filters/` in the profile: what the user's last "Update filter lists" downloaded
//!    (#82, `filter_update.rs`), unless the lists in 2. have a later date ([`DATE_FILE`]), as
//!    after installing a newer release;
//! 2. `filters/` next to the executable: the release package (`scripts/package.sh` puts the
//!    binary at `suvo/suvo`, so the lists go to `suvo/filters/*.txt`);
//! 3. `$DATA_DIR/filters` (written by `scripts/fetch_filters.py`);
//! 4. `filters/` in the profile (`~/.local/share/suvo/filters`): lists the user put there;
//! 5. debug builds only: `data/raw/filters` of this checkout. Release builds never look there.

use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use suvo_shield::Shield;

/// The lists the user's last update downloaded, in the profile (#82). Not the profile's
/// `filters/`: lists the user put there are theirs, and an update replaces the whole folder.
pub const UPDATED_DIR: &str = "updated-filters";

/// An update being written, and the set it replaces, while it is swapped in.
const NEW_DIR: &str = "updated-filters.new";
const OLD_DIR: &str = "updated-filters.old";

/// In a directory of lists: the day they were downloaded, `YYYY-MM-DD`. Written by an update and
/// by `scripts/package.sh`; file times do not survive unpacking or copying a package.
pub const DATE_FILE: &str = "DATE";

/// The shield for the lists in use, and the day they were downloaded if that is recorded.
pub struct Loaded {
    pub shield: Shield,
    pub date: Option<String>,
}

/// Where this browser's filter lists are, and the place an update goes to.
#[derive(Clone)]
pub struct FilterLists {
    exe: Option<PathBuf>,
    data_dir: Option<OsString>,
    profile: PathBuf,
}

impl FilterLists {
    /// `exe` is the running executable, `data_dir` `$DATA_DIR`, `profile` the profile root.
    pub fn new(exe: Option<PathBuf>, data_dir: Option<OsString>, profile: PathBuf) -> Self {
        Self {
            exe,
            data_dir,
            profile,
        }
    }

    /// The shield for the lists that win ([`lists_dirs`]).
    pub fn load(&self) -> Loaded {
        self.recover();
        load(
            &lists_dirs(self.exe.as_deref(), self.data_dir.clone(), &self.profile),
            &self.profile.join("shield.dat"),
        )
    }

    /// [`load`](Self::load) on its own thread: `install` gets the shield as soon as it is ready,
    /// and the thread ends with the day the lists were downloaded.
    pub fn load_in_background(
        &self,
        install: impl FnOnce(Shield) + Send + 'static,
    ) -> JoinHandle<Option<String>> {
        let lists = self.clone();
        std::thread::spawn(move || {
            let loaded = lists.load();
            install(loaded.shield);
            loaded.date
        })
    }

    /// The date to record for an update made `today`: never before the shipped lists' date, or
    /// a wrong clock would make them win over the update.
    pub fn update_date(&self, today: &str) -> String {
        shipped_dir(self.exe.as_deref())
            .and_then(|dir| recorded_date(&dir))
            .map_or(today.to_owned(), |shipped| shipped.max(today.to_owned()))
    }

    /// Replaces the updated lists by `files` (name and text) as a whole: they are written next
    /// to the old ones and swapped in by renaming, so a failure or crash leaves the old ones.
    pub fn install(&self, files: &[(String, String)], date: &str) -> std::io::Result<()> {
        self.recover();
        let [new, old, current] =
            [NEW_DIR, OLD_DIR, UPDATED_DIR].map(|name| self.profile.join(name));
        for leftover in [&new, &old] {
            if leftover.exists() {
                fs::remove_dir_all(leftover)?;
            }
        }
        fs::create_dir_all(&new)?;
        // Whatever the umask: a folder others can write to is not trusted.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&new, fs::Permissions::from_mode(0o700))?;
        }
        for (name, text) in files {
            save_synced(&new.join(name), text.as_bytes())?;
        }
        save_synced(&new.join(DATE_FILE), format!("{date}\n").as_bytes())?;
        if current.exists() {
            fs::rename(&current, &old)?;
        }
        if let Err(error) = fs::rename(&new, &current) {
            self.recover();
            return Err(error);
        }
        // Left behind, it is only removed by the next update.
        let _ = fs::remove_dir_all(&old);
        Ok(())
    }

    /// Puts the previous updated lists back if an install ended between its two renames.
    fn recover(&self) {
        let (old, current) = (self.profile.join(OLD_DIR), self.profile.join(UPDATED_DIR));
        if old.exists()
            && !current.exists()
            && let Err(error) = fs::rename(&old, &current)
        {
            eprintln!("shield: cannot restore {}: {error}", current.display());
        }
    }
}

/// `filters/` next to the executable: the lists of a release package.
fn shipped_dir(exe: Option<&Path>) -> Option<PathBuf> {
    Some(exe?.parent()?.join("filters"))
}

/// The directories searched for filter lists, in order (see the module docs). `exe` is the
/// running executable, `profile` the profile root.
fn lists_dirs(exe: Option<&Path>, data_dir: Option<OsString>, profile: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let shipped = shipped_dir(exe);
    let updated = profile.join(UPDATED_DIR);
    let shipped_date = shipped.as_deref().and_then(recorded_date);
    dirs.extend(shipped);
    if let Some(date) = recorded_date(&updated) {
        let first = shipped_date.is_none_or(|shipped| shipped <= date);
        // After later shipped ones, in case those are skipped.
        dirs.insert(if first { 0 } else { dirs.len() }, updated);
    }
    if let Some(data_dir) = data_dir {
        dirs.push(PathBuf::from(data_dir).join("filters"));
    }
    dirs.push(profile.join("filters"));
    #[cfg(debug_assertions)]
    dirs.push(PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../data/raw/filters"
    )));
    dirs
}

/// The shield for the lists in the first of `dirs` that has any, from `cache` when it was built
/// from exactly these files (names, sizes and modification times), else compiled and cached.
/// `cache` lies in the profile, whose owner is the user. A directory that is not [`trusted`] or
/// whose lists are all unreadable or empty is passed over.
/// No lists anywhere: a shield that blocks nothing (a warning says so).
fn load(dirs: &[PathBuf], cache: &Path) -> Loaded {
    for dir in dirs {
        let lists = list_files(dir);
        if lists.is_empty() {
            continue;
        }
        let safe = |path: &Path| cache.parent().is_some_and(|profile| trusted(path, profile));
        if !safe(dir) || !lists.iter().all(|list| safe(list)) {
            eprintln!(
                "shield: skipped {0}: another user owns it or a list in it, or can write to one \
                 (if they are yours: chmod -R go-w {0})",
                dir.display()
            );
            continue;
        }
        if let Some(shield) = load_lists(&lists, cache) {
            eprintln!("shield: using the lists in {}", dir.display());
            return Loaded {
                shield,
                date: recorded_date(dir),
            };
        }
        eprintln!("shield: skipped {}: its lists are empty", dir.display());
    }
    let searched: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
    eprintln!(
        "shield: no filter lists in {} (run scripts/fetch_filters.py): nothing is blocked",
        searched.join(", ")
    );
    Loaded {
        shield: Shield::from_lists(&[]),
        date: None,
    }
}

/// The date in `dir`'s [`DATE_FILE`] (`YYYY-MM-DD`, so later dates compare greater).
fn recorded_date(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join(DATE_FILE)).ok()?;
    let date = text.trim();
    let valid = date.len() == 10
        && date.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    valid.then(|| date.to_owned())
}

/// Today's date (UTC) as `YYYY-MM-DD`.
pub fn today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    calendar_date(now / 86_400)
}

/// The date `days` after 1970-01-01.
pub fn calendar_date(mut days: u64) -> String {
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!("{year:04}-{month:02}-{:02}", days + 1)
}

/// Whether only the user (the owner of `profile`) or root can write to `path`, a list or the
/// directory with the lists: a binary run from a shared folder such as `/tmp` must not take lists another user left there. A group
/// may write if it is the owner's private one (same id), the default for new folders on many
/// Linux systems.
#[cfg(unix)]
fn trusted(path: &Path, profile: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    // The link as well as what it leads to, if `path` is one.
    let (Ok(link), Ok(target), Ok(profile)) = (
        fs::symlink_metadata(path),
        fs::metadata(path),
        fs::metadata(profile),
    ) else {
        return false;
    };
    let owned = |uid| uid == 0 || uid == profile.uid();
    owned(link.uid())
        && owned(target.uid())
        && target.mode() & 0o002 == 0
        && (target.mode() & 0o020 == 0 || target.gid() == target.uid())
}

#[cfg(not(unix))]
fn trusted(_path: &Path, _profile: &Path) -> bool {
    true
}

/// The shield for `lists`, from `cache` or compiled and cached; `None` when none has any text.
fn load_lists(lists: &[PathBuf], cache: &Path) -> Option<Shield> {
    let stamp = stamp(lists);
    let stamp_path = with_suffix(cache, ".stamp");
    if fs::read_to_string(&stamp_path).is_ok_and(|s| s == stamp)
        && let Ok(bytes) = fs::read(cache)
        // Trusted: written by this app into its own private profile (see `save`).
        && let Ok(shield) = Shield::deserialize_trusted_cache(&bytes)
    {
        return Some(shield);
    }
    let mut texts = Vec::new();
    for list in lists {
        match fs::read_to_string(list) {
            Ok(text) => texts.push(text),
            Err(error) => eprintln!("shield: cannot read {}: {error}", list.display()),
        }
    }
    if texts.iter().all(|text| text.trim().is_empty()) {
        return None;
    }
    let shield = Shield::from_lists(&texts);
    // An unreadable list may be readable next time, with the same stamp: do not cache.
    if texts.len() < lists.len() {
        return Some(shield);
    }
    if let Err(error) =
        save(cache, &shield.serialize()).and_then(|_| save(&stamp_path, stamp.as_bytes()))
    {
        eprintln!("shield: cannot cache the compiled lists: {error}");
    }
    Some(shield)
}

fn list_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "txt") && p.is_file())
        .collect();
    files.sort();
    files
}

/// What the cache was built from: one line per list with its name, size and modification time.
fn stamp(lists: &[PathBuf]) -> String {
    lists
        .iter()
        .map(|p| {
            let meta = fs::metadata(p).ok();
            let modified = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            let size = meta.map_or(0, |m| m.len());
            format!("{} {size} {modified}\n", p.display())
        })
        .collect()
}

/// [`save`], on disk when it returns: a rename after it never reveals a half-written file.
fn save_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    save(path, bytes)?;
    fs::File::open(path)?.sync_all()
}

/// Writes `bytes` to `path`, readable by the owner only.
fn save(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use suvo_shield::Decision;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("app-filters-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const AD: &str = "https://ads.example-adnet.test/a.js";
    const PAGE: &str = "https://news.example.org/";

    #[test]
    fn compiles_the_lists_then_reuses_the_private_cache() {
        let dir = temp("cache");
        let lists = dir.join("filters");
        fs::create_dir_all(&lists).unwrap();
        fs::write(lists.join("a.txt"), "||ads.example-adnet.test^\n").unwrap();
        fs::write(lists.join("notes.md"), "||news.example.org^\n").unwrap();
        let cache = dir.join("shield.dat");

        let shield = load(std::slice::from_ref(&lists), &cache).shield;
        assert_eq!(shield.check(AD, PAGE, "script"), Decision::Block);
        assert_eq!(
            shield.check(PAGE, PAGE, "document"),
            Decision::Allow,
            "only *.txt"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&cache).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // The cache is used while the lists are unchanged ...
        fs::write(&cache, Shield::from_lists(&[]).serialize()).unwrap();
        assert_eq!(
            load(std::slice::from_ref(&lists), &cache)
                .shield
                .check(AD, PAGE, "script"),
            Decision::Allow
        );
        // ... and rebuilt when they change.
        fs::write(lists.join("b.txt"), "||tracker.example.test^\n").unwrap();
        assert_eq!(
            load(std::slice::from_ref(&lists), &cache)
                .shield
                .check(AD, PAGE, "script"),
            Decision::Block
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_lists_block_nothing() {
        let dir = temp("none");
        let shield = load(&[dir.join("missing")], &dir.join("shield.dat")).shield;
        assert_eq!(shield.check(AD, PAGE, "script"), Decision::Allow);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lists_are_searched_next_to_the_binary_then_data_dir_then_profile() {
        let dirs = lists_dirs(
            Some(Path::new("/opt/suvo/suvo")),
            Some("/data".into()),
            Path::new("/home/u/.local/share/suvo"),
        );
        assert_eq!(
            dirs[..3],
            [
                PathBuf::from("/opt/suvo/filters"),
                PathBuf::from("/data/filters"),
                PathBuf::from("/home/u/.local/share/suvo/filters"),
            ]
        );
        let without = lists_dirs(None, None, Path::new("/p"));
        assert_eq!(without[0], PathBuf::from("/p/filters"));
        // The checkout only as a debug fallback, never baked into a release build.
        let checkout = without.iter().any(|d| d.ends_with("data/raw/filters"));
        assert_eq!(checkout, cfg!(debug_assertions));
    }

    #[test]
    fn unreadable_or_empty_lists_do_not_hide_the_next_directory() {
        let dir = temp("unreadable");
        let (bad, good) = (dir.join("bad"), dir.join("good"));
        for d in [&bad, &good] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(bad.join("a.txt"), "\n").unwrap();
        // Not UTF-8, so reading it fails for every user (root ignores file modes).
        fs::write(bad.join("b.txt"), b"||x.test^\n\xff").unwrap();
        fs::write(good.join("a.txt"), "||ads.example-adnet.test^\n").unwrap();
        let cache = dir.join("shield.dat");
        let shield = load(&[bad.clone(), good], &cache).shield;
        assert_eq!(shield.check(AD, PAGE, "script"), Decision::Block);

        // Partly readable: used, but not cached, so the other list counts once it is readable.
        fs::remove_file(&cache).unwrap();
        fs::write(bad.join("a.txt"), "||ads.example-adnet.test^\n").unwrap();
        let shield = load(&[bad], &cache).shield;
        assert_eq!(shield.check(AD, PAGE, "script"), Decision::Block);
        assert!(!cache.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn directories_other_users_can_write_to_are_skipped() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let dir = temp("trust");
        let lists = dir.join("filters");
        fs::create_dir_all(&lists).unwrap();
        fs::write(lists.join("a.txt"), "||ads.example-adnet.test^\n").unwrap();
        let mode = |mode| fs::set_permissions(&lists, fs::Permissions::from_mode(mode)).unwrap();
        let check = || {
            load(std::slice::from_ref(&lists), &dir.join("shield.dat"))
                .shield
                .check(AD, PAGE, "script")
        };
        mode(0o757);
        assert_eq!(check(), Decision::Allow, "world-writable");
        mode(0o755);
        assert_eq!(check(), Decision::Block);
        mode(0o775);
        let meta = fs::metadata(&lists).unwrap();
        let private = meta.gid() == meta.uid();
        assert_eq!(check() == Decision::Block, private, "group-writable");
        // A list others can write to is as bad, also in a folder they cannot.
        mode(0o755);
        fs::set_permissions(lists.join("a.txt"), fs::Permissions::from_mode(0o666)).unwrap();
        assert_eq!(check(), Decision::Allow, "world-writable list");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_first_directory_with_lists_wins() {
        let dir = temp("order");
        let (empty, first, second) = (dir.join("empty"), dir.join("first"), dir.join("second"));
        for d in [&empty, &first, &second] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(empty.join("notes.md"), "||ads.example-adnet.test^\n").unwrap();
        fs::write(first.join("a.txt"), "||ads.example-adnet.test^\n").unwrap();
        fs::write(second.join("a.txt"), "").unwrap();
        let dirs = [dir.join("missing"), empty, first, second];
        let shield = load(&dirs, &dir.join("shield.dat")).shield;
        assert_eq!(shield.check(AD, PAGE, "script"), Decision::Block);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// `dir` with one list and, if given, a recorded date.
    fn dated(dir: &Path, date: Option<&str>) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("a.txt"), "||ads.example-adnet.test^\n").unwrap();
        if let Some(date) = date {
            fs::write(dir.join(DATE_FILE), format!("{date}\n")).unwrap();
        }
    }

    #[test]
    fn updated_lists_win_unless_the_shipped_ones_have_a_later_date() {
        let dir = temp("dates");
        let (package, profile) = (dir.join("package"), dir.join("profile"));
        let (shipped, updated) = (package.join("filters"), profile.join(UPDATED_DIR));
        let first = || lists_dirs(Some(&package.join("suvo")), None, &profile)[0].clone();
        dated(&shipped, Some("2026-12-20"));
        assert_eq!(first(), shipped, "never updated");
        for (date, expected) in [
            (Some("2026-12-21"), &updated),
            (Some("2026-12-20"), &updated),
            (Some("2026-12-19"), &shipped),
            // Not written by an update: not trusted to be complete.
            (Some("tomorrow"), &shipped),
        ] {
            dated(&updated, date);
            assert_eq!(&first(), expected, "{date:?}");
        }
        // A package from before dates were recorded, or a build without lists.
        dated(&updated, Some("2026-12-19"));
        fs::remove_file(shipped.join(DATE_FILE)).unwrap();
        assert_eq!(first(), updated);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn updated_lists_stay_the_fallback_for_later_shipped_ones() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = temp("fallback");
        let (package, profile) = (dir.join("package"), dir.join("profile"));
        let shipped = package.join("filters");
        dated(&shipped, Some("2026-12-21"));
        dated(&profile.join(UPDATED_DIR), Some("2026-12-20"));
        // Not trusted, so skipped whatever its date says.
        fs::set_permissions(&shipped, fs::Permissions::from_mode(0o777)).unwrap();
        let loaded = FilterLists::new(Some(package.join("suvo")), None, profile).load();
        assert_eq!(loaded.date.as_deref(), Some("2026-12-20"));
        assert_eq!(loaded.shield.check(AD, PAGE, "script"), Decision::Block);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_background_load_installs_the_shield_before_it_reports_the_date() {
        let dir = temp("background");
        dated(&dir.join(UPDATED_DIR), Some("2026-12-20"));
        let (tx, rx) = std::sync::mpsc::channel();
        let loading = FilterLists::new(None, None, dir.clone())
            .load_in_background(move |shield| tx.send(shield).unwrap());
        assert_eq!(loading.join().unwrap().as_deref(), Some("2026-12-20"));
        let shield = rx.try_recv().expect("installed before the load ended");
        assert_eq!(shield.check(AD, PAGE, "script"), Decision::Block);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_reports_the_recorded_date_of_the_lists_it_uses() {
        let dir = temp("date-used");
        let (none, some) = (dir.join("none"), dir.join("some"));
        dated(&none, None);
        dated(&some, Some("2026-12-20"));
        let date = |dirs: &[PathBuf]| load(dirs, &dir.join("shield.dat")).date;
        assert_eq!(
            date(&[some.clone(), none.clone()]).as_deref(),
            Some("2026-12-20")
        );
        // Also from the cache.
        assert_eq!(
            date(&[some.clone(), none.clone()]).as_deref(),
            Some("2026-12-20")
        );
        assert_eq!(date(&[none, some]), None);
        assert_eq!(date(&[]), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_install_replaces_the_updated_lists_as_a_whole() {
        let dir = temp("install");
        let lists = FilterLists::new(None, None, dir.clone());
        let updated = dir.join(UPDATED_DIR);
        let file = |name: &str, text: &str| (name.to_owned(), text.to_owned());
        lists
            .install(
                &[
                    file("a.txt", "||old.test^\n"),
                    file("gone.txt", "||x.test^\n"),
                ],
                "2026-12-20",
            )
            .unwrap();
        // Left by a crash: never mixed into the next install.
        fs::create_dir_all(dir.join(NEW_DIR)).unwrap();
        fs::write(dir.join(NEW_DIR).join("partial.txt"), "||par").unwrap();
        lists
            .install(
                &[file("a.txt", "||ads.example-adnet.test^\n")],
                "2026-12-21",
            )
            .unwrap();
        let mut names: Vec<_> = fs::read_dir(&updated)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, [DATE_FILE, "a.txt"]);
        assert!(!dir.join(NEW_DIR).exists() && !dir.join(OLD_DIR).exists());
        let loaded = lists.load();
        assert_eq!(loaded.date.as_deref(), Some("2026-12-21"));
        assert_eq!(loaded.shield.check(AD, PAGE, "script"), Decision::Block);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&updated), 0o700);
            assert_eq!(mode(&updated.join("a.txt")), 0o600);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_install_keeps_the_previous_lists() {
        let dir = temp("install-fails");
        let lists = FilterLists::new(None, None, dir.clone());
        dated(&dir.join(UPDATED_DIR), Some("2026-12-20"));
        // No file can have this name, so writing the second list fails.
        let bad = [
            ("a.txt".to_owned(), "||new.test^\n".to_owned()),
            ("no/such/folder.txt".to_owned(), String::new()),
        ];
        lists.install(&bad, "2026-12-21").unwrap_err();
        let loaded = lists.load();
        assert_eq!(loaded.date.as_deref(), Some("2026-12-20"));
        assert_eq!(loaded.shield.check(AD, PAGE, "script"), Decision::Block);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_crash_between_the_two_renames_loses_no_lists() {
        let dir = temp("crash");
        let lists = FilterLists::new(None, None, dir.clone());
        // The previous lists were moved away, the new ones not yet in place.
        dated(&dir.join(OLD_DIR), Some("2026-12-20"));
        assert_eq!(lists.load().date.as_deref(), Some("2026-12-20"));
        assert!(dir.join(UPDATED_DIR).exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn updated_lists_are_never_dated_before_the_shipped_ones() {
        // Else a wrong clock would make a fresh update lose to the package at the next start.
        let dir = temp("clock");
        dated(&dir.join("filters"), Some("2026-12-20"));
        let lists = FilterLists::new(Some(dir.join("suvo")), None, dir.join("profile"));
        assert_eq!(lists.update_date("1970-01-01"), "2026-12-20");
        assert_eq!(lists.update_date("2026-12-23"), "2026-12-23");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn days_since_1970_are_calendar_dates() {
        for (days, date) in [
            (0, "1970-01-01"),
            (59, "1970-03-01"),
            (19_782, "2024-02-29"),
            (20_810, "2026-12-23"),
        ] {
            assert_eq!(calendar_date(days), date);
        }
    }
}
