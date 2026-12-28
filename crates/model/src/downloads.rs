//! Downloads (#100): the pure rules the app and the webview apply. Safe file names in the
//! user's download folder, the one-download-per-gesture rule, and the in-memory download list
//! the chrome shows. Nothing here touches the file system or CEF.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long a user gesture (click, key press, typed navigation) allows one download; the
/// lifespan of Chromium's transient user activation.
pub const GESTURE_WINDOW: Duration = Duration::from_secs(5);

/// Longest file name in bytes (most Linux file systems allow 255; room for " (999)").
const NAME_MAX_BYTES: usize = 200;

/// Types that run code when opened: never opened from the chrome, only shown in the folder.
const DANGEROUS: &[&str] = &[
    "apk",
    "appimage",
    "bash",
    "bat",
    "bin",
    "cmd",
    "com",
    "command",
    "cpl",
    "deb",
    "desktop",
    "dll",
    "elf",
    "exe",
    "flatpakref",
    "hta",
    "htm",
    "html",
    "jar",
    "jnlp",
    "js",
    "jse",
    "ksh",
    "lnk",
    "msc",
    "msi",
    "pif",
    "pl",
    "ps1",
    "py",
    "rb",
    "reg",
    "rpm",
    "run",
    "scr",
    "sh",
    "snap",
    "svg",
    "vbe",
    "vbs",
    "wsf",
    "zsh",
];

/// A file name that stays inside the download folder: the last path segment only, no control,
/// bidi or reserved characters, no leading dots (no hidden files), no trailing dots or spaces,
/// at most [`NAME_MAX_BYTES`] bytes with the extension kept. Empty becomes `download`.
pub fn safe_file_name(suggested: &str) -> String {
    let last = suggested.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control() && !is_bidi(*c))
        .map(|c| match c {
            ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned
        .trim_start_matches(|c: char| c == '.' || c.is_whitespace())
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() {
        return "download".to_owned();
    }
    cap(trimmed)
}

fn is_bidi(c: char) -> bool {
    // Bidi controls, line/paragraph separators and zero-width characters.
    matches!(
        c,
        '\u{061c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    }
}

fn cap(name: &str) -> String {
    if name.len() <= NAME_MAX_BYTES {
        return name.to_owned();
    }
    let (stem, ext) = split_ext(name);
    let ext = if ext.len() <= 16 { ext } else { "" };
    let mut end = NAME_MAX_BYTES - ext.len();
    while !stem.is_char_boundary(end.min(stem.len())) {
        end -= 1;
    }
    let stem =
        stem[..end.min(stem.len())].trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    format!("{stem}{ext}")
}

/// `name`, or `name (1)`, `name (2)`, ... before the extension: the first that `exists` says
/// is free. `None` after 999 tries.
pub fn unique_file_name(name: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    if !exists(name) {
        return Some(name.to_owned());
    }
    let (stem, ext) = split_ext(name);
    (1..1000)
        .map(|n| format!("{stem} ({n}){ext}"))
        .find(|candidate| !exists(candidate))
}

/// Where a running download is written: `<final name>.part` in the same folder. It is renamed
/// to the final name only once complete, and deleted on cancel or failure.
pub fn part_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    path.with_file_name(name)
}

/// [`unique_file_name`] where a name also counts as taken while its `.part` file exists.
pub fn unique_download_name(name: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    unique_file_name(name, |n| exists(n) || exists(&format!("{n}.part")))
}

/// Whether opening a file of this name could run code (by extension, case-insensitive).
pub fn is_dangerous(name: &str) -> bool {
    let (_, ext) = split_ext(name);
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    !ext.is_empty() && DANGEROUS.contains(&ext.as_str())
}

/// The user's download folder: `XDG_DOWNLOAD_DIR` from the content of `user-dirs.dirs`
/// (`$HOME/...` or absolute), else `~/Downloads`. A value that is relative, is the home folder
/// itself or climbs with `..` is ignored.
pub fn download_dir(home: &Path, user_dirs: Option<&str>) -> PathBuf {
    let fallback = home.join("Downloads");
    let Some(value) = user_dirs.and_then(|conf| {
        conf.lines()
            .rev()
            .filter_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))
            .next()
            .map(|v| v.trim().trim_matches('"').to_owned())
    }) else {
        return fallback;
    };
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    let ok =
        path.is_absolute() && path != home && !path.components().any(|c| c == Component::ParentDir);
    if ok { path } else { fallback }
}

/// Allows one download or file chooser per user gesture, within [`GESTURE_WINDOW`] of it. A clone, for the popup
/// the gesture opened, shares the gesture: one of the two pages can use it, later ones are its own.
#[derive(Clone, Debug, Default)]
pub struct GestureGate {
    gesture: Option<(Instant, Arc<AtomicBool>)>,
}

impl GestureGate {
    pub fn note_gesture(&mut self, now: Instant) {
        self.gesture = Some((now, Arc::default()));
    }

    /// Whether a download may start or a file chooser may open now; uses up the gesture either way.
    pub fn allow(&mut self, now: Instant) -> bool {
        self.gesture.take().is_some_and(|(at, used)| {
            now.saturating_duration_since(at) <= GESTURE_WINDOW
                && !used.swap(true, Ordering::SeqCst)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadState {
    InProgress { received: u64, total: Option<u64> },
    Complete,
    Cancelled,
    Failed,
}

impl DownloadState {
    pub fn is_finished(&self) -> bool {
        !matches!(self, DownloadState::InProgress { .. })
    }
}

/// One download as the chrome shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    /// Suvo's own id for it, not CEF's (unique while the browser runs).
    pub id: u32,
    /// The safe file name it is saved under.
    pub file_name: String,
    /// The origin the file comes from (shown in the panel).
    pub origin: String,
    pub path: PathBuf,
    pub state: DownloadState,
}

impl Download {
    pub fn new(id: u32, file_name: &str, origin: &str, path: PathBuf) -> Self {
        Download {
            id,
            file_name: file_name.to_owned(),
            origin: origin.to_owned(),
            path,
            state: DownloadState::InProgress {
                received: 0,
                total: None,
            },
        }
    }
}

/// Whether the chrome may offer "Open": finished, and not a type that runs code.
pub fn can_open(download: &Download) -> bool {
    download.state == DownloadState::Complete && !is_dangerous(&download.file_name)
}

/// The downloads of this run, newest first, in memory only.
#[derive(Clone, Debug, Default)]
pub struct Downloads {
    items: Vec<Download>,
}

impl Downloads {
    /// Most entries kept; the oldest finished ones go first.
    pub const MAX: usize = 50;

    pub fn start(&mut self, download: Download) {
        self.items.retain(|d| d.id != download.id);
        self.items.insert(0, download);
        while self.items.len() > Self::MAX {
            match self.items.iter().rposition(|d| d.state.is_finished()) {
                Some(i) => self.items.remove(i),
                None => break,
            };
        }
    }

    /// New state for `id`; ignored once the download finished (a late update cannot revive it).
    pub fn update(&mut self, id: u32, state: DownloadState) {
        if let Some(d) = self.items.iter_mut().find(|d| d.id == id)
            && !d.state.is_finished()
        {
            d.state = state;
        }
    }

    /// The finished file got another name than planned (the planned one was taken meanwhile).
    pub fn moved(&mut self, id: u32, path: PathBuf) {
        if let Some(d) = self.items.iter_mut().find(|d| d.id == id) {
            if let Some(name) = path.file_name() {
                d.file_name = name.to_string_lossy().into_owned();
            }
            d.path = path;
        }
    }

    pub fn get(&self, id: u32) -> Option<&Download> {
        self.items.iter().find(|d| d.id == id)
    }

    pub fn items(&self) -> &[Download] {
        &self.items
    }
}

/// The panel's status line for a download state, e.g. `46 % · 1.2 MB of 2.6 MB` or `Done`.
pub fn status_text(state: &DownloadState) -> String {
    match state {
        DownloadState::InProgress {
            received,
            total: Some(total),
        } if *total > 0 => format!(
            "{} % \u{b7} {} of {}",
            (received.min(total) * 100 / total),
            bytes(*received),
            bytes(*total)
        ),
        DownloadState::InProgress { received, .. } => bytes(*received),
        DownloadState::Complete => "Done".into(),
        DownloadState::Cancelled => "Cancelled".into(),
        DownloadState::Failed => "Failed".into(),
    }
}

fn bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
    if n < 1000 {
        return format!("{n} B");
    }
    let mut value = n as f64 / 1000.0;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}
