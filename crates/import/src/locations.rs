//! Where the other browsers keep their profiles on Linux: installed by the distribution, as a Snap
//! or as a Flatpak.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use suvo_model::ImportSource;

use crate::chromium::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Chromium,
    Firefox,
}

/// A profile that can be read ([`crate::read`]).
#[derive(Debug, Clone)]
pub struct Source {
    pub info: ImportSource,
    pub(crate) kind: Kind,
    pub(crate) dir: PathBuf,
}

/// The profiles on this machine that have bookmarks or a history. `config` is `$XDG_CONFIG_HOME`,
/// by default `~/.config`. Looks at names only, and reads the names of Chromium's profiles.
pub fn sources(home: &Path, config: &Path) -> Vec<Source> {
    let (snap, flatpak) = (home.join("snap"), home.join(".var/app"));
    let chromium = [
        ("Google Chrome", config.join("google-chrome")),
        (
            "Google Chrome",
            flatpak.join("com.google.Chrome/config/google-chrome"),
        ),
        ("Chromium", config.join("chromium")),
        ("Chromium", snap.join("chromium/common/chromium")),
        (
            "Chromium",
            flatpak.join("org.chromium.Chromium/config/chromium"),
        ),
        ("Brave", config.join("BraveSoftware/Brave-Browser")),
        (
            "Brave",
            snap.join("brave/current/.config/BraveSoftware/Brave-Browser"),
        ),
        (
            "Brave",
            flatpak.join("com.brave.Browser/config/BraveSoftware/Brave-Browser"),
        ),
    ];
    let firefox = [
        home.join(".mozilla/firefox"),
        // New profiles since Firefox 147.
        config.join("mozilla/firefox"),
        snap.join("firefox/common/.mozilla/firefox"),
        flatpak.join("org.mozilla.firefox/.mozilla/firefox"),
        flatpak.join("org.mozilla.firefox/config/mozilla/firefox"),
    ];
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let mut add = |browser: &str, profile: String, kind, dir: PathBuf| {
        // One folder can be reached on two ways, through a link.
        let real = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if seen.insert(real) {
            let info = ImportSource {
                id: dir.to_string_lossy().into_owned(),
                browser: browser.to_owned(),
                profile,
            };
            found.push(Source { info, kind, dir });
        }
    };
    for (browser, root) in chromium {
        let names = json(&root.join("Local State")).ok().flatten();
        for (dir, folder) in folders(&root) {
            // Not Chromium's own "System Profile" and "Guest Profile".
            let is_profile = folder == "Default" || folder.starts_with("Profile ");
            let files = ["Bookmarks", "AccountBookmarks", "History"];
            if is_profile && files.iter().any(|f| dir.join(f).is_file()) {
                let name = names
                    .as_ref()
                    .and_then(|n| n["profile"]["info_cache"][&folder]["name"].as_str())
                    .filter(|name| !name.trim().is_empty())
                    .map_or_else(|| folder.clone(), str::to_owned);
                add(browser, name, Kind::Chromium, dir);
            }
        }
    }
    for root in firefox {
        for (dir, folder) in folders(&root) {
            if dir.join("places.sqlite").is_file() {
                // "abcd1234.default-release"
                let name = folder.split_once('.').map_or(&*folder, |(_, name)| name);
                add("Firefox", name.to_owned(), Kind::Firefox, dir.clone());
            }
        }
    }
    found
}

/// The folders in `root` with their names, sorted by name.
fn folders(root: &Path) -> Vec<(PathBuf, String)> {
    let entries = fs::read_dir(root).into_iter().flatten().flatten();
    let mut found: Vec<_> = entries
        .map(|e| (e.path(), e.file_name().to_string_lossy().into_owned()))
        .filter(|(path, _)| path.is_dir())
        .collect();
    found.sort();
    found
}
