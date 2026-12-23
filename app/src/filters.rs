//! The shield's filter lists: every `*.txt` in the first of these directories that has any with
//! rules, compiled once and cached in the profile (mode 0600) for fast startup. Only that first
//! directory is used, so a release package, which ships its lists in 1., ignores 2. and 3.
//! A directory another local user could write to, or with such a list, is skipped ([`trusted`]):
//!
//! 1. `filters/` next to the executable: the release package (`scripts/package.sh` puts the
//!    binary at `kivo/kivo`, so the lists go to `kivo/filters/*.txt`);
//! 2. `$DATA_DIR/filters` (written by `scripts/fetch_filters.py`);
//! 3. `filters/` in the profile (`~/.local/share/kivo/filters`);
//! 4. debug builds only: `data/raw/filters` of this checkout. Release builds never look there.

use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use kivo_shield::Shield;

/// The directories searched for filter lists, in order (see the module docs). `exe` is the
/// running executable, `profile` the profile root.
pub fn lists_dirs(exe: Option<&Path>, data_dir: Option<OsString>, profile: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = exe.and_then(Path::parent) {
        dirs.push(dir.join("filters"));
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
pub fn load(dirs: &[PathBuf], cache: &Path) -> Shield {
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
            return shield;
        }
        eprintln!("shield: skipped {}: its lists are empty", dir.display());
    }
    let searched: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
    eprintln!(
        "shield: no filter lists in {} (run scripts/fetch_filters.py): nothing is blocked",
        searched.join(", ")
    );
    Shield::from_lists(&[])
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
    use kivo_shield::Decision;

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

        let shield = load(std::slice::from_ref(&lists), &cache);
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
            load(std::slice::from_ref(&lists), &cache).check(AD, PAGE, "script"),
            Decision::Allow
        );
        // ... and rebuilt when they change.
        fs::write(lists.join("b.txt"), "||tracker.example.test^\n").unwrap();
        assert_eq!(
            load(std::slice::from_ref(&lists), &cache).check(AD, PAGE, "script"),
            Decision::Block
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_lists_block_nothing() {
        let dir = temp("none");
        let shield = load(&[dir.join("missing")], &dir.join("shield.dat"));
        assert_eq!(shield.check(AD, PAGE, "script"), Decision::Allow);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lists_are_searched_next_to_the_binary_then_data_dir_then_profile() {
        let dirs = lists_dirs(
            Some(Path::new("/opt/kivo/kivo")),
            Some("/data".into()),
            Path::new("/home/u/.local/share/kivo"),
        );
        assert_eq!(
            dirs[..3],
            [
                PathBuf::from("/opt/kivo/filters"),
                PathBuf::from("/data/filters"),
                PathBuf::from("/home/u/.local/share/kivo/filters"),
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
        let shield = load(&[bad.clone(), good], &cache);
        assert_eq!(shield.check(AD, PAGE, "script"), Decision::Block);

        // Partly readable: used, but not cached, so the other list counts once it is readable.
        fs::remove_file(&cache).unwrap();
        fs::write(bad.join("a.txt"), "||ads.example-adnet.test^\n").unwrap();
        let shield = load(&[bad], &cache);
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
            load(std::slice::from_ref(&lists), &dir.join("shield.dat")).check(AD, PAGE, "script")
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
        let shield = load(&dirs, &dir.join("shield.dat"));
        assert_eq!(shield.check(AD, PAGE, "script"), Decision::Block);
        fs::remove_dir_all(&dir).unwrap();
    }
}
