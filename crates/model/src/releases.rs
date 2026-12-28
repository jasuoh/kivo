//! Which published version is newer than this one (#191), from GitHub's list of releases.

use semver::Version;
use serde::Deserialize;

/// Where a user reads about a version and downloads it.
const RELEASES: &str = "https://github.com/jasuoh/suvo/releases";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

/// The newest version in `releases` (GitHub's JSON, untrusted) that is newer than `ours`. Only
/// someone who runs a pre-release is told about pre-releases. The error is for the log.
pub fn newer_version(ours: &str, releases: &[u8]) -> Result<Option<Version>, String> {
    let ours = version(ours.strip_prefix('v').unwrap_or(ours))
        .ok_or_else(|| format!("{ours:?} is not a version"))?;
    let releases: Vec<Release> = serde_json::from_slice(releases)
        .map_err(|error| format!("not a list of releases: {error}"))?;
    Ok(releases
        .iter()
        .filter_map(|release| version(release.tag_name.strip_prefix('v')?))
        .filter(|v| v.pre.is_empty() || !ours.pre.is_empty())
        .filter(|v| v.cmp_precedence(&ours).is_gt())
        .max())
}

/// The page of a version. Built from the parsed version: no address from the answer is opened.
pub fn release_page(version: &Version) -> String {
    format!("{RELEASES}/tag/v{version}")
}

/// `0.1.0-beta.1`. A longer one than anybody would publish is refused: it is shown in the sidebar.
fn version(version: &str) -> Option<Version> {
    (version.len() <= 32)
        .then(|| Version::parse(version).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn newer(ours: &str, tags: &[&str]) -> Option<String> {
        let releases: Vec<_> = tags
            .iter()
            .map(|tag| serde_json::json!({ "tag_name": tag, "html_url": "https://evil.test/" }))
            .collect();
        newer_version(ours, &serde_json::to_vec(&releases).unwrap())
            .unwrap()
            .map(|v| v.to_string())
    }

    #[test]
    fn the_newest_release_after_ours_counts() {
        let newest = Some("0.10.0".to_owned());
        assert_eq!(newer("v0.2.0", &["v0.9.0", "v0.10.0", "v0.1.0"]), newest);
        assert_eq!(newer("v0.10.0", &["v0.9.0", "v0.10.0"]), None);
        assert_eq!(newer("v0.10.0", &["v0.10.0+rebuild"]), None);
        assert_eq!(newer("0.1.0", &[]), None);
    }

    #[test]
    fn only_a_pre_release_hears_of_pre_releases() {
        let tags = ["v0.2.0-beta.10", "v0.2.0-beta.9"];
        assert_eq!(newer("v0.1.0", &tags), None);
        assert_eq!(
            newer("v0.2.0-beta.9", &tags),
            Some("0.2.0-beta.10".to_owned())
        );
        assert_eq!(
            newer("v0.2.0-beta.10", &["v0.2.0", tags[0]]),
            Some("0.2.0".to_owned())
        );
    }

    #[test]
    fn tags_that_are_no_version_are_skipped() {
        let long = format!("v9.0.0+{}", "a".repeat(40));
        assert_eq!(
            newer(
                "v0.1.0",
                &["nightly", "9.0.0", "v9", "v9.0.0/../x", "", &long]
            ),
            None
        );
    }

    #[test]
    fn an_answer_that_is_no_list_is_an_error() {
        for answer in ["", "<html>", "{\"message\":\"rate limit\"}", "[{}]"] {
            assert!(newer_version("v0.1.0", answer.as_bytes()).is_err());
        }
        assert!(newer_version("dev", b"[]").is_err());
    }

    #[test]
    fn the_page_is_on_our_own_releases() {
        let version = Version::parse("0.2.0-beta.1").unwrap();
        assert_eq!(
            release_page(&version),
            "https://github.com/jasuoh/suvo/releases/tag/v0.2.0-beta.1"
        );
    }
}
