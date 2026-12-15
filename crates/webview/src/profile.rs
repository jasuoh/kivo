//! Profile location: a dedicated directory, never the user's real Chrome profile, readable only
//! by its owner.

use std::{ffi::OsString, io, path::Path, path::PathBuf};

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

/// Creates `dir` (and missing parents) and makes it mode 0700, also if it already existed with
/// wider permissions: cookies, history and cache of the user live there.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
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

    #[cfg(unix)]
    #[test]
    fn profile_dir_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("webview-profile-{}", std::process::id()));
        let dir = base.join("browser-dev/profile");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

        create_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);

        // An existing directory with wider permissions is tightened.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        create_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);

        std::fs::remove_dir_all(&base).unwrap();
    }
}
