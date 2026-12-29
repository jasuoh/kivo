//! Downloads on the app side (#100): where files go, and opening them only when it is safe.
//! The rules live in `suvo_model::downloads`; this module touches the file system.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use suvo_model::downloads::{Download, can_open, download_dir};

/// The download folder from `HOME` and `XDG_CONFIG_HOME` (`user-dirs.dirs`); `None` without
/// an absolute `HOME`.
pub fn dir(home: Option<OsString>, config_home: Option<OsString>) -> Option<PathBuf> {
    let home = PathBuf::from(home?);
    if !home.is_absolute() {
        return None;
    }
    let config = config_home
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let user_dirs = std::fs::read_to_string(config.join("user-dirs.dirs")).ok();
    Some(download_dir(&home, user_dirs.as_deref()))
}

/// Whether "Open" may hand `download` to the desktop: [`can_open`] and the file on disk is a
/// regular file with no execute bit (it never runs a program directly).
pub fn may_open(download: &Download) -> bool {
    can_open(download)
        && std::fs::symlink_metadata(&download.path)
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 == 0)
}

/// Opens a finished, harmless download with the desktop's default application.
pub fn open(download: &Download) {
    if may_open(download) {
        launch(&download.path);
    } else {
        eprintln!("suvo: not opening {}", download.path.display());
    }
}

/// Opens the folder that holds the download in the file manager.
pub fn show_in_folder(download: &Download) {
    if let Some(parent) = download.path.parent() {
        launch(parent);
    }
}

/// Opens `path` with the desktop's default application.
pub fn launch(path: &Path) {
    let spawned = Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn();
    match spawned {
        // Reap it in the background so it leaves no zombie.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("suvo: xdg-open failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use suvo_model::downloads::DownloadState;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("browser-dl-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn dir_needs_an_absolute_home_and_reads_user_dirs() {
        assert_eq!(dir(None, None), None);
        assert_eq!(dir(Some("rel".into()), None), None);
        let conf = temp("conf");
        std::fs::create_dir_all(&conf).unwrap();
        std::fs::write(
            conf.join("user-dirs.dirs"),
            "XDG_DOWNLOAD_DIR=\"$HOME/DL\"\n",
        )
        .unwrap();
        assert_eq!(
            dir(Some("/h".into()), Some(conf.into_os_string())),
            Some(PathBuf::from("/h/DL"))
        );
        assert_eq!(
            dir(Some("/nohome-x".into()), None),
            Some(PathBuf::from("/nohome-x/Downloads"))
        );
    }

    #[test]
    fn executable_or_unfinished_files_are_never_opened() {
        let path = temp("report.pdf");
        std::fs::write(&path, b"%PDF").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let mut d = Download::new(1, "report.pdf", "http://127.0.0.1", path.clone());
        assert!(!may_open(&d), "running");
        d.state = DownloadState::Complete;
        assert!(may_open(&d));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!may_open(&d), "execute bit set");
        d.path = temp("missing.pdf");
        assert!(!may_open(&d), "missing file");
    }
}
