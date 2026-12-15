//! Profile location: a dedicated directory, never the user's real Chrome profile.

use std::{ffi::OsString, path::PathBuf};

/// Directory name of the development profile under the XDG data home.
pub const PROFILE_DIR: &str = "browser-dev";

/// `$XDG_DATA_HOME/browser-dev`, falling back to `$HOME/.local/share/browser-dev`
/// (XDG Base Directory spec: relative values are ignored).
pub fn root_cache_path(xdg_data_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |p: Option<OsString>| p.map(PathBuf::from).filter(|p| p.is_absolute());
    absolute(xdg_data_home)
        .or_else(|| absolute(home).map(|h| h.join(".local/share")))
        .map(|base| base.join(PROFILE_DIR))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_xdg_data_home() {
        assert_eq!(
            root_cache_path(Some("/data".into()), Some("/home/u".into())),
            Some(PathBuf::from("/data/browser-dev"))
        );
    }

    #[test]
    fn falls_back_to_home_for_unset_empty_or_relative_xdg() {
        let expected = Some(PathBuf::from("/home/u/.local/share/browser-dev"));
        assert_eq!(root_cache_path(None, Some("/home/u".into())), expected);
        assert_eq!(
            root_cache_path(Some("".into()), Some("/home/u".into())),
            expected
        );
        assert_eq!(
            root_cache_path(Some("rel".into()), Some("/home/u".into())),
            expected
        );
    }

    #[test]
    fn none_without_any_absolute_base() {
        assert_eq!(root_cache_path(None, None), None);
        assert_eq!(root_cache_path(None, Some("rel".into())), None);
    }
}
