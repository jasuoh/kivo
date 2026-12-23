//! "Update filter lists" (#82): downloads the shield's lists when the user asks, and only then
//! (decision 0003). The same sources and `!#include` rules as `scripts/fetch_filters.py`. All or
//! nothing: the lists in use stay unless every file arrived and looks like a filter list.

use std::pin::Pin;
use std::time::{Duration, Instant};

use crate::filters::{FilterLists, Loaded, today};

const EASYLIST: &str = "https://raw.githubusercontent.com/easylist/easylist/gh-pages";
const UASSETS: &str = "https://raw.githubusercontent.com/uBlockOrigin/uAssets/master";

/// The largest file accepted, as in the fetch script; the largest list is about 2.5 MB.
const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;
/// All files of an update together (about 6.4 MB in December 2026).
const MAX_TOTAL_BYTES: usize = 40 * 1024 * 1024;
/// Requests per update, includes too (16 in December 2026).
const MAX_FILES: usize = 40;
/// How deep includes may nest, as in the fetch script.
const MAX_INCLUDE_DEPTH: usize = 3;
/// How long one file may take, and after how long an update asks for no further file.
const FILE_TIMEOUT: Duration = Duration::from_secs(60);
const UPDATE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

const EASYLIST_CREDIT: &str = "The EasyList authors, https://easylist.to/ - GPLv3 (GPLv3 option \
    of the GPLv3 / CC BY-SA 3.0 dual licence, https://easylist.to/pages/licence.html); from \
    https://github.com/easylist/easylist";
const UASSETS_CREDIT: &str =
    "uBlock Origin / uAssets contributors, https://github.com/uBlockOrigin/uAssets - GPLv3";

/// One list: its file name, where it comes from and whom to credit.
struct Source {
    name: &'static str,
    url: String,
    credit: &'static str,
}

/// The lists of `data/README.md`, below the base URLs of the two projects.
fn sources(easylist: &str, uassets: &str) -> Vec<Source> {
    let source = |name, url, credit| Source { name, url, credit };
    let easy = |name| source(name, format!("{easylist}/{name}"), EASYLIST_CREDIT);
    let ubo = |name, file| source(name, format!("{uassets}/filters/{file}"), UASSETS_CREDIT);
    vec![
        easy("easylist.txt"),
        easy("easyprivacy.txt"),
        ubo("ubo-filters.txt", "filters.txt"),
        ubo("ubo-privacy.txt", "privacy.txt"),
        ubo("ubo-badware.txt", "badware.txt"),
    ]
}

/// Downloads the lists, installs them and returns the shield built from them. The error says why
/// nothing changed.
pub async fn update(lists: &FilterLists) -> Result<Loaded, String> {
    // Debug builds only: a local server instead (scripts/check_filter_update.py).
    #[cfg(debug_assertions)]
    let local = std::env::var("KIVO_FILTERS_URL").ok();
    #[cfg(not(debug_assertions))]
    let local: Option<String> = None;
    let sources = match &local {
        Some(base) => sources(base, base),
        None => sources(EASYLIST, UASSETS),
    };
    update_from(lists, &sources, &|url: String| async move {
        kivo_webview::fetch(&url, MAX_FILE_BYTES, FILE_TIMEOUT).await
    })
    .await
}

async fn update_from<F>(
    lists: &FilterLists,
    sources: &[Source],
    get: &(impl Fn(String) -> F + Sync),
) -> Result<Loaded, String>
where
    F: Future<Output = Result<Vec<u8>, String>> + Send,
{
    let mut files = download(sources, get).await?;
    let date = lists.update_date(&today());
    // Not `*.txt`: only lists end in that.
    files.push((
        "COPYING".into(),
        include_str!("../../data/licenses/GPL-3.0.txt").into(),
    ));
    files.push(("CREDITS".into(), credits(sources, &date)));
    lists
        .install(&files, &date)
        .map_err(|error| format!("cannot save them: {error}"))?;
    Ok(lists.load())
}

/// The credits next to the lists, as `scripts/package.sh` writes them for the shipped ones.
fn credits(sources: &[Source], date: &str) -> String {
    let mut text = String::from(
        "Filter lists in this directory, downloaded by \"Update filter lists\". The uBlock Origin\n\
         lists are modified: their !#include lines are replaced by the included files (GPLv3\n\
         section 5a); all other lists are unmodified. GPLv3 text: COPYING.\n\n",
    );
    for Source { name, credit, .. } in sources {
        let modified = if *credit == UASSETS_CREDIT {
            format!(", modified {date}: !#include lines inlined")
        } else {
            String::new()
        };
        text.push_str(&format!("- {name} (fetched {date}{modified}): {credit}\n"));
    }
    text
}

/// Every list's name and text, or why one of them cannot be used.
async fn download<F>(
    sources: &[Source],
    get: &(impl Fn(String) -> F + Sync),
) -> Result<Vec<(String, String)>, String>
where
    F: Future<Output = Result<Vec<u8>, String>> + Send,
{
    let mut budget = Budget {
        files: MAX_FILES,
        bytes: MAX_TOTAL_BYTES,
        until: Instant::now() + UPDATE_TIMEOUT,
    };
    let mut lists = Vec::new();
    for Source { name, url, .. } in sources {
        let text = with_includes(get, url.clone(), 0, &mut budget)
            .await
            .map_err(|error| format!("{name}: {error}"))?;
        if !is_list(&text) {
            return Err(format!("{name}: not a filter list"));
        }
        lists.push(((*name).to_owned(), text));
    }
    Ok(lists)
}

/// What an update may still use.
struct Budget {
    files: usize,
    bytes: usize,
    until: Instant,
}

/// The file at `url` with each `!#include name` replaced by that file's text.
fn with_includes<'a, F>(
    get: &'a (impl Fn(String) -> F + Sync),
    url: String,
    depth: usize,
    budget: &'a mut Budget,
) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>
where
    F: Future<Output = Result<Vec<u8>, String>> + Send + 'a,
{
    Box::pin(async move {
        if budget.files == 0 {
            return Err("too many included files".into());
        }
        if Instant::now() >= budget.until {
            return Err("the download took too long".into());
        }
        budget.files -= 1;
        let body = get(url.clone()).await?;
        budget.bytes = budget
            .bytes
            .checked_sub(body.len())
            .ok_or("the lists are too large")?;
        let body = String::from_utf8(body).map_err(|_| "not a filter list")?;
        // A web page (an error or login page) instead of the file.
        if body.trim_start().starts_with('<') {
            return Err("not a filter list".into());
        }
        let folder = url.rsplit_once('/').map_or("", |(folder, _)| folder);
        let mut text = String::with_capacity(body.len());
        for line in body.lines() {
            if let Some(name) = line.strip_prefix("!#include ").map(str::trim) {
                if depth >= MAX_INCLUDE_DEPTH || !is_include_name(name) {
                    return Err(format!("refused include {name:?}"));
                }
                let included =
                    with_includes(get, format!("{folder}/{name}"), depth + 1, budget).await?;
                text.push_str(&format!("! --- begin include {name} ---\n{included}"));
                text.push_str(&format!("! --- end include {name} ---\n"));
            } else {
                text.push_str(line);
                text.push('\n');
            }
        }
        Ok(text)
    })
}

/// A plain `*.txt` file name: an include never leaves its list's directory.
fn is_include_name(name: &str) -> bool {
    name.strip_suffix(".txt").is_some_and(|stem| {
        !stem.is_empty()
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    })
}

/// Whether `text` starts like a filter list (`[Adblock …]` or a comment) and has a rule.
fn is_list(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    lines
        .next()
        .is_some_and(|first| first.starts_with(['!', '[']))
        && lines.any(|line| !line.starts_with('!'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kivo_shield::Decision;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::task::{Context, Poll, Waker};

    /// Runs a future whose requests are answered at once.
    fn now<T>(future: impl Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("waits for something"),
        }
    }

    const RULE: &str = "! Title: test\n||ads.example-adnet.test^\n";

    type Files<'a> = &'a [(&'static str, &'a [u8])];

    /// A server that has `RULE` for every list, except for `files` (URL path to body).
    struct Server {
        files: HashMap<&'static str, Vec<u8>>,
        asked: Mutex<Vec<String>>,
    }

    impl Server {
        fn new(files: Files) -> Self {
            Self {
                files: files.iter().map(|(k, v)| (*k, v.to_vec())).collect(),
                asked: Mutex::default(),
            }
        }

        fn get(&self, url: String) -> impl Future<Output = Result<Vec<u8>, String>> + Send + use<> {
            let path = url.strip_prefix("https://lists.test").unwrap().to_owned();
            let known = sources("https://lists.test", "https://lists.test")
                .iter()
                .any(|s| s.url == url);
            let body = match self.files.get(path.as_str()) {
                Some(body) => Ok(body.clone()),
                None if known => Ok(RULE.into()),
                None => Err("HTTP 404".to_owned()),
            };
            self.asked.lock().unwrap().push(path);
            std::future::ready(body)
        }

        fn download(&self) -> Result<Vec<(String, String)>, String> {
            now(download(
                &sources("https://lists.test", "https://lists.test"),
                &|url| self.get(url),
            ))
        }
    }

    #[test]
    fn the_sources_are_those_of_the_fetch_script() {
        let script = include_str!("../../scripts/fetch_filters.py");
        let ours = sources(EASYLIST, UASSETS);
        assert!(script.contains(&format!("EASYLIST = \"{EASYLIST}\"")));
        assert!(script.contains(&format!("UASSETS = \"{UASSETS}\"")));
        for source in &ours {
            let url = source
                .url
                .replace(EASYLIST, "{EASYLIST}")
                .replace(UASSETS, "{UASSETS}");
            let line = format!("\"{}\": f\"{url}\",", source.name);
            assert!(script.contains(&line), "{line}");
            assert!(source.url.starts_with("https://"));
        }
        assert_eq!(script.matches(".txt\": f\"").count(), ours.len());
    }

    #[test]
    fn includes_are_inlined_from_the_same_directory() {
        let server = Server::new(&[
            (
                "/filters/filters.txt",
                b"! Title: main\n!#include more.txt\n||last.test^",
            ),
            ("/filters/more.txt", b"||more.test^\r\n!#include deep.txt\n"),
            ("/filters/deep.txt", b"||deep.test^\n"),
        ]);
        let lists = server.download().unwrap();
        let names: Vec<_> = lists.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "easylist.txt",
                "easyprivacy.txt",
                "ubo-filters.txt",
                "ubo-privacy.txt",
                "ubo-badware.txt"
            ]
        );
        assert_eq!(
            lists[2].1,
            "! Title: main\n\
             ! --- begin include more.txt ---\n||more.test^\n\
             ! --- begin include deep.txt ---\n||deep.test^\n! --- end include deep.txt ---\n\
             ! --- end include more.txt ---\n||last.test^\n"
        );
    }

    #[test]
    fn a_bad_download_fails_the_whole_update() {
        let many: String = (0..MAX_FILES)
            .map(|_| "!#include one.txt\n")
            .collect::<String>()
            + RULE;
        let cases: [(&str, Files); 8] = [
            (
                "HTTP 404",
                &[(
                    "/filters/privacy.txt",
                    b"! T\n!#include missing.txt\n||a.test^\n",
                )],
            ),
            (
                "not a filter list",
                &[("/easylist.txt", b"<!doctype html><title>Log in</title>")],
            ),
            ("not a filter list", &[("/easylist.txt", b"")]),
            (
                "not a filter list",
                &[("/easyprivacy.txt", b"! Title: comments only\n\n! end\n")],
            ),
            (
                "not a filter list",
                &[("/easylist.txt", b"[Adblock Plus 2.0]\n||x.test^\xff\n")],
            ),
            (
                "not a filter list",
                &[
                    (
                        "/filters/filters.txt",
                        b"! T\n!#include page.txt\n||a.test^\n",
                    ),
                    ("/filters/page.txt", b"\n<html>busy</html>"),
                ],
            ),
            (
                "too many",
                &[
                    ("/filters/filters.txt", many.as_bytes()),
                    ("/filters/one.txt", b"||a.test^\n"),
                ],
            ),
            // A list that includes itself.
            (
                "refused include",
                &[(
                    "/filters/badware.txt",
                    b"! T\n!#include badware.txt\n||a.test^\n",
                )],
            ),
        ];
        for (expected, files) in cases {
            let error = Server::new(files).download().unwrap_err();
            assert!(error.contains(expected), "{expected}: {error}");
        }
    }

    #[test]
    fn includes_cannot_leave_their_directory() {
        for name in [
            "../x.txt",
            "https://evil.test/x.txt",
            "/x.txt",
            "a/b.txt",
            "x.js",
            "x%2f.txt",
            "",
        ] {
            let list = format!("! T\n!#include {name}\n||a.test^\n");
            let server = Server::new(&[("/easylist.txt", list.as_bytes())]);
            let error = server.download().unwrap_err();
            assert!(error.contains("refused include"), "{name}: {error}");
            assert_eq!(*server.asked.lock().unwrap(), ["/easylist.txt"], "{name}");
        }
    }

    #[test]
    fn the_size_of_all_files_together_is_limited() {
        let mut big = RULE.as_bytes().to_vec();
        big.push(b'!');
        big.resize(MAX_TOTAL_BYTES / 2, b'x');
        let error = Server::new(&[("/easylist.txt", &big), ("/easyprivacy.txt", &big)])
            .download()
            .unwrap_err();
        assert!(error.contains("too large"), "{error}");
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("app-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn blocks(loaded: &crate::filters::Loaded, host: &str) -> bool {
        let url = format!("https://{host}/a.js");
        loaded
            .shield
            .check(&url, "https://news.example.org/", "script")
            == Decision::Block
    }

    #[test]
    fn an_update_takes_effect_and_a_failed_one_changes_nothing() {
        let dir = temp("all-or-nothing");
        let lists = FilterLists::new(None, None, dir.clone());
        let update = |server: &Server| {
            now(update_from(
                &lists,
                &sources("https://lists.test", "https://lists.test"),
                &|url| server.get(url),
            ))
        };
        let loaded = update(&Server::new(&[])).unwrap();
        assert!(blocks(&loaded, "ads.example-adnet.test"));
        assert!(loaded.date.is_some());

        // The last list fails after four good ones that would block something else.
        let other: &[u8] = b"! T\n||other.test^\n";
        update(&Server::new(&[
            ("/easylist.txt", other),
            ("/easyprivacy.txt", other),
            ("/filters/filters.txt", other),
            ("/filters/privacy.txt", other),
            ("/filters/badware.txt", b"<html>"),
        ]))
        .err()
        .unwrap();
        let after = lists.load();
        assert!(blocks(&after, "ads.example-adnet.test") && !blocks(&after, "other.test"));

        let loaded = update(&Server::new(&[("/easylist.txt", other)])).unwrap();
        assert!(blocks(&loaded, "other.test"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn updated_lists_keep_their_licence_and_credits() {
        let dir = temp("licence");
        let lists = FilterLists::new(None, None, dir.clone());
        let server = Server::new(&[]);
        let sources = sources("https://lists.test", "https://lists.test");
        now(update_from(&lists, &sources, &|url| server.get(url))).unwrap();
        let read = |name: &str| {
            std::fs::read_to_string(dir.join(crate::filters::UPDATED_DIR).join(name)).unwrap()
        };
        assert!(read("COPYING").contains("GNU GENERAL PUBLIC LICENSE"));
        let (credits, date) = (read("CREDITS"), read("DATE"));
        for source in &sources {
            let line = credits
                .lines()
                .find(|l| l.starts_with(&format!("- {} ", source.name)))
                .unwrap_or_else(|| panic!("{} has no credits", source.name));
            assert!(
                line.contains(date.trim()) && line.contains("GPLv3"),
                "{line}"
            );
            let modified = source.name.starts_with("ubo-");
            assert_eq!(line.contains("!#include lines inlined"), modified, "{line}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
