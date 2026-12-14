//! Benchmark-style check against the full downloaded lists. Ignored by default because the
//! lists are not committed; run `python3 scripts/fetch_filters.py` first, then
//! `cargo test -p browser-shield -- --ignored --nocapture` (add `--release` for real numbers).

use std::path::PathBuf;
use std::time::Instant;

use browser_shield::{Decision, Shield};

const CHECKS: usize = 10_000;

fn filters_dir() -> PathBuf {
    match std::env::var_os("DATA_DIR") {
        Some(dir) => PathBuf::from(dir).join("filters"),
        None => PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../data/raw/filters"
        )),
    }
}

fn load_lists() -> Vec<String> {
    let dir = filters_dir();
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}; run scripts/fetch_filters.py", dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "txt"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no lists in {}", dir.display());
    paths
        .iter()
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect()
}

/// Half the URLs hit hosts named in `||host^` rules (likely blocked), half are first-party
/// requests of an ordinary site (likely allowed). Deterministic, no network.
fn sample_requests(lists: &[String]) -> Vec<(String, &'static str)> {
    let hosts: Vec<&str> = lists
        .iter()
        .flat_map(|list| list.lines())
        .filter_map(|line| line.strip_prefix("||")?.strip_suffix('^'))
        .filter(|host| {
            host.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        })
        .collect();
    assert!(!hosts.is_empty());
    let types = [
        "script",
        "image",
        "xmlhttprequest",
        "stylesheet",
        "subdocument",
    ];
    (0..CHECKS)
        .map(|i| {
            let kind = types[i % types.len()];
            let url = if i % 2 == 0 {
                let host = hosts[(i * 7919) % hosts.len()];
                format!("https://{host}/path/{i}.js?id={i}")
            } else {
                format!("https://www.example.org/assets/{i}/bundle-{}.js", i % 97)
            };
            (url, kind)
        })
        .collect()
}

#[test]
#[ignore = "needs the full lists from scripts/fetch_filters.py"]
fn check_10k_urls_against_full_lists() {
    let lists = load_lists();
    let total_bytes: usize = lists.iter().map(String::len).sum();

    let started = Instant::now();
    let shield = Shield::from_lists(&lists);
    let build = started.elapsed();

    let started = Instant::now();
    let bytes = shield.serialize();
    let restored = Shield::deserialize_trusted_cache(&bytes).expect("round trip");
    let reload = started.elapsed();

    let requests = sample_requests(&lists);
    let page = "https://www.example.org/";
    let started = Instant::now();
    let blocked = requests
        .iter()
        .filter(|(url, kind)| restored.check(url, page, kind) == Decision::Block)
        .count();
    let checking = started.elapsed();

    let per_check_us = checking.as_secs_f64() * 1e6 / requests.len() as f64;
    println!(
        "lists: {} ({} KiB); build: {:?}; serialized: {} KiB; serialize+deserialize: {:?}",
        lists.len(),
        total_bytes / 1024,
        build,
        bytes.len() / 1024,
        reload
    );
    println!(
        "checks: {}; blocked: {blocked}; total: {checking:?}; {per_check_us:.2} µs per check",
        requests.len()
    );
    let css = restored.cosmetic_css("https://www.youtube.com/");
    let rules = css.lines().count();
    let generic = restored
        .cosmetic_css("https://www.example.org/")
        .lines()
        .count();
    println!("cosmetic rules: youtube.com {rules}, example.org {generic}");
    assert!(
        !css.contains(":has-text("),
        "procedural filters must not reach the CSS"
    );
    assert_eq!(css.matches('{').count(), rules);
    assert!(blocked > 0, "full lists should block some listed hosts");
    assert!(blocked < requests.len(), "first-party requests should pass");
}
