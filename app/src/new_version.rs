//! Asks GitHub whether a newer Suvo was published (#191): only while the user's "New versions"
//! switch is on, at the start and once a day. Nothing is downloaded or installed.

use std::time::Duration;

const RELEASES: &str = "https://api.github.com/repos/jasuoh/suvo/releases?per_page=30";
/// 30 releases with their notes are far smaller.
const MAX_BYTES: usize = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

/// The tag a release was built from (`scripts/release.sh`), else the version of the crate.
pub const VERSION: &str = match option_env!("SUVO_VERSION") {
    Some(tag) if !tag.is_empty() => tag,
    _ => env!("CARGO_PKG_VERSION"),
};

/// The version and the page to get it from, if there is a newer one. The error is for the log.
pub async fn check() -> Result<Option<(String, String)>, String> {
    // Debug builds only: a local server instead (scripts/check_browser.py).
    #[cfg(debug_assertions)]
    let local = std::env::var("SUVO_RELEASES_URL").ok();
    #[cfg(not(debug_assertions))]
    let local: Option<String> = None;
    let url = local.as_deref().unwrap_or(RELEASES);
    let releases = suvo_webview::fetch(url, MAX_BYTES, TIMEOUT).await?;
    let newer = suvo_model::newer_version(VERSION, &releases)?;
    Ok(newer.map(|version| (version.to_string(), suvo_model::release_page(&version))))
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_build_has_a_version_to_compare() {
        assert_eq!(suvo_model::newer_version(super::VERSION, b"[]"), Ok(None));
    }
}
