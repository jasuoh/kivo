//! Profile location: a dedicated directory, never the user's real Chrome profile, readable only
//! by its owner.

use std::{ffi::OsString, io, path::Path, path::PathBuf};

/// Directory name of the profile under the XDG data home.
const PROFILE_DIR: &str = "suvo";

/// Its earlier names with the program that used each, newest first (decisions 0010 and 0014).
const OLD_PROFILES: [(&str, &str); 2] = [("kivo", "kivo"), ("browser-dev", "browser-app")];

/// `$XDG_DATA_HOME/suvo`, falling back to `$HOME/.local/share/suvo`
/// (XDG Base Directory spec: relative values are ignored).
pub fn root_cache_path(xdg_data_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |p: Option<OsString>| p.map(PathBuf::from).filter(|p| p.is_absolute());
    absolute(xdg_data_home)
        .or_else(|| absolute(home).map(|h| h.join(".local/share")))
        .map(|base| base.join(PROFILE_DIR))
}

/// Moves the newest profile with an old name to `root`, once: nothing happens when `root` holds a
/// profile or there is no old one. An error leaves the old profile as it is; the caller must not start
/// on a new, empty one then.
pub fn migrate(root: &Path) -> io::Result<()> {
    let old = OLD_PROFILES.map(|(dir, binary)| (root.with_file_name(dir), binary));
    // A folder without a profile, say with filter lists only, must not hide an older profile.
    let found = old
        .iter()
        .find(|(dir, _)| has_profile(dir))
        .or_else(|| old.iter().find(|(dir, _)| dir.symlink_metadata().is_ok()));
    let Some((old, binary)) = found else {
        return Ok(());
    };
    if has_profile(root) {
        return Ok(());
    }
    if in_use(old, binary) {
        return Err(io::Error::other(format!(
            "an older version is still running on {}: close it first",
            old.display()
        )));
    }
    match std::fs::rename(old, root) {
        // Another launch moved it in the meantime.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        // Nothing to lose in the old folder.
        Err(_) if !has_profile(old) => return Ok(()),
        // An empty folder at `root` is replaced; one with files in it is not.
        Err(e) => {
            return Err(io::Error::other(format!(
                "cannot move the old profile {} to {} ({e}): move what is there away first",
                old.display(),
                root.display()
            )));
        }
        Ok(()) => {}
    }
    eprintln!(
        "suvo: moved the profile from {} to {}",
        old.display(),
        root.display()
    );
    // Chromium finds a downloaded Widevine CDM by the absolute path in this file. Best effort:
    // without it the component updater writes a new one.
    let hint = root.join("WidevineCdm/latest-component-updated-widevine-cdm");
    if let Ok(text) = std::fs::read_to_string(&hint) {
        let (from, to) = (old.to_string_lossy(), root.to_string_lossy());
        let _ = std::fs::write(&hint, text.replace(&*from, &to));
    }
    Ok(())
}

/// Whether `dir` holds what every start creates (`initialize_with_profile`) or the app saves.
fn has_profile(dir: &Path) -> bool {
    ["profile", "session.json"]
        .iter()
        .any(|name| dir.join(name).exists())
}

/// Whether a running program named `binary` holds Chromium's lock on `profile`: a link to
/// `<host>-<process id>`, which a crash leaves behind.
pub fn in_use(profile: &Path, binary: &str) -> bool {
    std::fs::read_link(profile.join("SingletonLock"))
        .ok()
        .and_then(|lock| Some(lock.to_str()?.rsplit_once('-')?.1.to_owned()))
        .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok())
        // Starts with: a replaced binary reads "browser-app (deleted)".
        .and_then(|exe| Some(exe.file_name()?.to_str()?.starts_with(binary)))
        .unwrap_or(false)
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

/// Copies a program for a test that runs the copy. Another process writes it: if this one did, a
/// program that another test starts at that moment would inherit the open file, and Linux refuses to
/// run a file that is open for writing.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn copy_program(from: &str, to: &Path) {
    let copied = std::process::Command::new("cp").arg(from).arg(to).status();
    assert!(copied.unwrap().success());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_xdg_data_home() {
        assert_eq!(
            root_cache_path(Some("/data".into()), Some("/home/u".into())),
            Some(PathBuf::from("/data/suvo"))
        );
    }

    #[test]
    fn falls_back_to_home_for_unset_empty_or_relative_xdg() {
        let expected = Some(PathBuf::from("/home/u/.local/share/suvo"));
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

    /// An empty folder for one test, and the old and new profile paths in it.
    fn migration(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("suvo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let (old, new) = (base.join("kivo"), base.join("suvo"));
        (base, old, new)
    }

    #[test]
    fn an_old_profile_moves_to_the_new_name_once() {
        let (base, old, new) = migration("move");
        // No profile yet: nothing is created.
        migrate(&new).unwrap();
        assert!(!new.exists());

        let cdm = old.join("WidevineCdm");
        std::fs::create_dir_all(&cdm).unwrap();
        std::fs::create_dir_all(old.join("Default")).unwrap();
        std::fs::write(old.join("session.json"), "mine").unwrap();
        std::fs::write(old.join("Default/Cookies"), "login").unwrap();
        // Chromium's hint names the CDM by its absolute path.
        let hint = |root: &Path| format!(r#"{{"Path":"{}/WidevineCdm/4.10"}}"#, root.display());
        let hint_file = "latest-component-updated-widevine-cdm";
        std::fs::write(cdm.join(hint_file), hint(&old)).unwrap();
        migrate(&new).unwrap();
        let read = |path: &str| std::fs::read_to_string(new.join(path)).unwrap();
        assert!(!old.exists());
        assert_eq!(read("session.json"), "mine");
        assert_eq!(read("Default/Cookies"), "login");
        assert_eq!(read(&format!("WidevineCdm/{hint_file}")), hint(&new));

        // An old version started again later: both stay, the new profile is never replaced.
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("session.json"), "later").unwrap();
        migrate(&new).unwrap();
        assert_eq!(read("session.json"), "mine");
        assert!(old.join("session.json").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_profile_from_before_kivo_moves_too_but_the_newer_one_wins() {
        let (base, kivo, new) = migration("older");
        let older = base.join("browser-dev");
        std::fs::create_dir_all(&older).unwrap();
        std::fs::write(older.join("session.json"), "older").unwrap();
        // A Kivo folder without a profile must not hide the older profile.
        std::fs::create_dir_all(kivo.join("filters")).unwrap();
        migrate(&new).unwrap();
        let read = |root: &Path| std::fs::read_to_string(root.join("session.json")).unwrap();
        assert_eq!(read(&new), "older");
        assert!(!older.exists() && kivo.join("filters").exists());

        std::fs::rename(&new, &older).unwrap();
        std::fs::write(kivo.join("session.json"), "newer").unwrap();
        migrate(&new).unwrap();
        assert_eq!(read(&new), "newer");
        assert!(!kivo.exists() && older.exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_old_folder_without_a_profile_does_not_stop_the_start() {
        let (base, old, new) = migration("nothing-old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(new.join("filters")).unwrap();
        migrate(&new).unwrap();
        assert!(old.exists() && new.join("filters").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_new_folder_without_a_profile_does_not_hide_the_old_one() {
        let (base, old, new) = migration("no-profile");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("session.json"), "mine").unwrap();
        // Only filter lists the user put there: neither folder is touched, and no start on an
        // empty profile.
        std::fs::create_dir_all(new.join("filters")).unwrap();
        let refused = migrate(&new).unwrap_err().to_string();
        assert!(refused.contains("kivo"), "{refused}");
        assert!(old.join("session.json").exists() && new.join("filters").exists());

        // An empty folder is replaced.
        std::fs::remove_dir(new.join("filters")).unwrap();
        migrate(&new).unwrap();
        assert!(!old.exists() && new.join("session.json").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_profile_in_use_by_the_old_version_is_not_moved() {
        use std::os::unix::fs::symlink;
        let (base, old, new) = migration("in-use");
        std::fs::create_dir_all(&old).unwrap();
        // A running program with the old binary's name holds Chromium's lock.
        let exe = base.join("kivo-bin/kivo");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        copy_program("/bin/sleep", &exe);
        let mut running = std::process::Command::new(&exe).arg("60").spawn().unwrap();
        let lock = old.join("SingletonLock");
        symlink(format!("my-host-{}", running.id()), &lock).unwrap();
        let refused = migrate(&new);
        running.kill().unwrap();
        running.wait().unwrap();
        assert!(refused.unwrap_err().to_string().contains("still running"));
        assert!(old.exists() && !new.exists());

        // A lock left by a crash, or whose process id now belongs to another program, is stale.
        migrate(&new).unwrap();
        assert!(new.exists());
        std::fs::rename(&new, &old).unwrap();
        std::fs::remove_file(&lock).unwrap();
        symlink(format!("my-host-{}", std::process::id()), &lock).unwrap();
        migrate(&new).unwrap();
        assert!(!old.exists() && new.exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn profile_dir_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("webview-profile-{}", std::process::id()));
        let dir = base.join("suvo/profile");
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
