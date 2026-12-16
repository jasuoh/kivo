//! The shield's filter lists: every `*.txt` in `$DATA_DIR/filters` (default `data/raw/filters`
//! of this checkout, written by `scripts/fetch_filters.py`), compiled once and cached in the
//! profile (mode 0600) for fast startup.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use browser_shield::Shield;

/// `$DATA_DIR/filters`, else `data/raw/filters` of this checkout.
pub fn lists_dir(data_dir: Option<std::ffi::OsString>) -> PathBuf {
    data_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../data/raw")))
        .join("filters")
}

/// The shield for the lists in `dir`, from `cache` when it was built from exactly these files
/// (names, sizes and modification times), else compiled and cached. No lists: a shield that
/// blocks nothing (a warning says so).
pub fn load(dir: &Path, cache: &Path) -> Shield {
    let lists = list_files(dir);
    if lists.is_empty() {
        eprintln!(
            "shield: no filter lists in {} (run scripts/fetch_filters.py): nothing is blocked",
            dir.display()
        );
    }
    let stamp = stamp(&lists);
    let stamp_path = with_suffix(cache, ".stamp");
    if fs::read_to_string(&stamp_path).is_ok_and(|s| s == stamp)
        && let Ok(bytes) = fs::read(cache)
        // Trusted: written by this app into its own private profile (see `save`).
        && let Ok(shield) = Shield::deserialize_trusted_cache(&bytes)
    {
        return shield;
    }
    let texts: Vec<String> = lists
        .iter()
        .filter_map(|p| fs::read_to_string(p).ok())
        .collect();
    let shield = Shield::from_lists(&texts);
    if let Err(error) =
        save(cache, &shield.serialize()).and_then(|_| save(&stamp_path, stamp.as_bytes()))
    {
        eprintln!("shield: cannot cache the compiled lists: {error}");
    }
    shield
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
    use browser_shield::Decision;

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

        let shield = load(&lists, &cache);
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
            load(&lists, &cache).check(AD, PAGE, "script"),
            Decision::Allow
        );
        // ... and rebuilt when they change.
        fs::write(lists.join("b.txt"), "||tracker.example.test^\n").unwrap();
        assert_eq!(
            load(&lists, &cache).check(AD, PAGE, "script"),
            Decision::Block
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_lists_block_nothing() {
        let dir = temp("none");
        let shield = load(&dir.join("missing"), &dir.join("shield.dat"));
        assert_eq!(shield.check(AD, PAGE, "script"), Decision::Allow);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lists_live_under_data_dir() {
        assert_eq!(
            lists_dir(Some("/data".into())),
            PathBuf::from("/data/filters")
        );
        assert!(lists_dir(None).ends_with("data/raw/filters"));
    }
}
