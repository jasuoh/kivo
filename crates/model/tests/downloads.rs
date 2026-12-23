use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kivo_model::downloads::{
    Download, DownloadState, Downloads, GESTURE_WINDOW, GestureGate, can_open, download_dir,
    is_dangerous, safe_file_name, unique_file_name,
};

#[test]
fn file_names_cannot_leave_the_folder_or_hide() {
    assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
    assert_eq!(safe_file_name("..\\..\\boot.ini"), "boot.ini");
    assert_eq!(safe_file_name("/abs/path/report.pdf"), "report.pdf");
    assert_eq!(safe_file_name(".bashrc"), "bashrc");
    assert_eq!(safe_file_name("...hidden.txt"), "hidden.txt");
    assert_eq!(safe_file_name(".."), "download");
    assert_eq!(safe_file_name(""), "download");
    assert_eq!(safe_file_name("   "), "download");
    assert_eq!(safe_file_name("a/"), "download");
}

#[test]
fn file_names_lose_controls_bidi_and_reserved_characters() {
    assert_eq!(safe_file_name("in\u{202e}fdp.exe"), "infdp.exe");
    assert_eq!(safe_file_name("a\nb\u{0}c.txt"), "abc.txt");
    assert_eq!(
        safe_file_name("a:b*c?d\"e<f>g|h.txt"),
        "a_b_c_d_e_f_g_h.txt"
    );
    assert_eq!(safe_file_name("name. . "), "name");
    assert_eq!(safe_file_name("Grüße 2026.pdf"), "Grüße 2026.pdf");
}

#[test]
fn long_file_names_are_capped_and_keep_their_extension() {
    let name = safe_file_name(&format!("{}.pdf", "ä".repeat(300)));
    assert!(name.len() <= 200, "{} bytes", name.len());
    assert!(name.ends_with(".pdf"));
}

#[test]
fn unique_names_never_overwrite() {
    let taken = ["a.pdf", "a (1).pdf", "noext"];
    let exists = |n: &str| taken.contains(&n);
    assert_eq!(unique_file_name("b.pdf", exists).as_deref(), Some("b.pdf"));
    assert_eq!(
        unique_file_name("a.pdf", exists).as_deref(),
        Some("a (2).pdf")
    );
    assert_eq!(
        unique_file_name("noext", exists).as_deref(),
        Some("noext (1)")
    );
    assert_eq!(unique_file_name("x.pdf", |_| true), None);
}

#[test]
fn dangerous_types_are_recognised() {
    for name in [
        "run.sh",
        "app.desktop",
        "x.AppImage",
        "setup.EXE",
        "a.py",
        "b.jar",
    ] {
        assert!(is_dangerous(name), "{name}");
    }
    for name in ["report.pdf", "photo.jpg", "archive.zip", "noext", "sh"] {
        assert!(!is_dangerous(name), "{name}");
    }
}

#[test]
fn only_finished_harmless_files_may_be_opened() {
    let mut d = Download::new(
        1,
        "report.pdf",
        "http://127.0.0.1:8000",
        PathBuf::from("/d/r.pdf"),
    );
    assert!(!can_open(&d), "still downloading");
    d.state = DownloadState::Complete;
    assert!(can_open(&d));
    d.file_name = "run.sh".into();
    assert!(!can_open(&d), "dangerous type");
}

#[test]
fn one_gesture_allows_one_download() {
    let t0 = Instant::now();
    let mut gate = GestureGate::default();
    assert!(!gate.allow_download(t0), "no gesture yet");
    gate.note_gesture(t0);
    assert!(gate.allow_download(t0 + Duration::from_millis(10)));
    assert!(
        !gate.allow_download(t0 + Duration::from_millis(20)),
        "a second download needs a new gesture"
    );
    gate.note_gesture(t0 + Duration::from_secs(1));
    assert!(
        !gate.allow_download(
            t0 + Duration::from_secs(1) + GESTURE_WINDOW + Duration::from_millis(1)
        ),
        "gesture expired"
    );
}

#[test]
fn a_popup_shares_the_gesture_that_opened_it() {
    let t0 = Instant::now();
    let mut opener = GestureGate::default();
    opener.note_gesture(t0);
    let mut popup = opener.clone();
    assert!(popup.allow_download(t0));
    assert!(!opener.allow_download(t0), "one download for both");
    popup.note_gesture(t0);
    assert!(
        !opener.allow_download(t0),
        "a click in the popup is its own"
    );
    assert!(popup.allow_download(t0));
}

#[test]
fn download_state_machine_ignores_updates_after_the_end() {
    let mut list = Downloads::default();
    list.start(Download::new(
        7,
        "a.zip",
        "https://example.org",
        PathBuf::from("/d/a.zip"),
    ));
    list.update(
        7,
        DownloadState::InProgress {
            received: 5,
            total: Some(10),
        },
    );
    assert_eq!(
        list.get(7).unwrap().state,
        DownloadState::InProgress {
            received: 5,
            total: Some(10)
        }
    );
    list.update(7, DownloadState::Cancelled);
    list.update(7, DownloadState::Complete);
    list.update(
        7,
        DownloadState::InProgress {
            received: 9,
            total: Some(10),
        },
    );
    assert_eq!(list.get(7).unwrap().state, DownloadState::Cancelled);
    list.update(99, DownloadState::Complete); // unknown id: ignored
    assert_eq!(list.items().len(), 1);
}

#[test]
fn download_list_is_newest_first_and_bounded() {
    let mut list = Downloads::default();
    for id in 0..(Downloads::MAX as u32 + 5) {
        list.start(Download::new(id, "f", "o", PathBuf::from("/d/f")));
        list.update(id, DownloadState::Complete);
    }
    assert_eq!(list.items().len(), Downloads::MAX);
    assert_eq!(list.items()[0].id, Downloads::MAX as u32 + 4);
}

#[test]
fn download_dir_follows_xdg_user_dirs() {
    let home = Path::new("/home/u");
    let conf =
        "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/Fichiers\"\n";
    assert_eq!(
        download_dir(home, Some(conf)),
        PathBuf::from("/home/u/Fichiers")
    );
    assert_eq!(
        download_dir(home, Some("XDG_DOWNLOAD_DIR=\"/data/dl\"")),
        PathBuf::from("/data/dl")
    );
    // Relative or home itself: the default.
    assert_eq!(
        download_dir(home, Some("XDG_DOWNLOAD_DIR=\"dl\"")),
        PathBuf::from("/home/u/Downloads")
    );
    assert_eq!(
        download_dir(home, Some("XDG_DOWNLOAD_DIR=\"$HOME/\"")),
        PathBuf::from("/home/u/Downloads")
    );
    assert_eq!(
        download_dir(home, Some("XDG_DOWNLOAD_DIR=\"$HOME/../x\"")),
        PathBuf::from("/home/u/Downloads")
    );
    assert_eq!(download_dir(home, None), PathBuf::from("/home/u/Downloads"));
}

#[test]
fn status_text_shows_progress_and_end_state() {
    use kivo_model::downloads::status_text;
    let s = |state| status_text(&state);
    assert_eq!(
        s(DownloadState::InProgress {
            received: 1_200_000,
            total: Some(2_600_000)
        }),
        "46 % \u{b7} 1.2 MB of 2.6 MB"
    );
    assert_eq!(
        s(DownloadState::InProgress {
            received: 512,
            total: None
        }),
        "512 B"
    );
    assert_eq!(
        s(DownloadState::InProgress {
            received: 0,
            total: Some(0)
        }),
        "0 B"
    );
    assert_eq!(s(DownloadState::Complete), "Done");
    assert_eq!(s(DownloadState::Failed), "Failed");
    assert_eq!(s(DownloadState::Cancelled), "Cancelled");
}

#[test]
fn running_downloads_write_to_a_part_file_next_to_the_final_name() {
    use kivo_model::downloads::part_path;
    assert_eq!(
        part_path(Path::new("/d/report (1).pdf")),
        PathBuf::from("/d/report (1).pdf.part")
    );
}

#[test]
fn a_name_is_taken_when_its_part_file_exists() {
    use kivo_model::downloads::unique_download_name;
    let taken = ["a.pdf.part", "b.pdf", "b (1).pdf.part"];
    let exists = |n: &str| taken.contains(&n);
    assert_eq!(
        unique_download_name("a.pdf", exists).as_deref(),
        Some("a (1).pdf")
    );
    assert_eq!(
        unique_download_name("b.pdf", exists).as_deref(),
        Some("b (2).pdf")
    );
    assert_eq!(
        unique_download_name("c.pdf", exists).as_deref(),
        Some("c.pdf")
    );
}

#[test]
fn a_moved_download_keeps_its_new_path_and_name() {
    let mut list = Downloads::default();
    list.start(Download::new(1, "a.pdf", "o", PathBuf::from("/d/a.pdf")));
    list.moved(1, PathBuf::from("/d/a (1).pdf"));
    let d = list.get(1).unwrap();
    assert_eq!(
        (d.file_name.as_str(), d.path.as_path()),
        ("a (1).pdf", Path::new("/d/a (1).pdf"))
    );
}

#[test]
fn review_minors_more_dangerous_types_invisible_characters_and_capped_ends() {
    for ext in [
        "jnlp", "hta", "reg", "wsf", "vbe", "jse", "pif", "msc", "dll", "apk", "html", "htm", "svg",
    ] {
        assert!(is_dangerous(&format!("x.{ext}")), "{ext}");
    }
    assert_eq!(
        safe_file_name("a\u{61c}b\u{2028}c\u{2029}d\u{200b}e\u{200c}f\u{200d}g\u{feff}h.txt"),
        "abcdefgh.txt"
    );
    // Capping must not leave a trailing dot or space (no extension to keep here).
    let name = safe_file_name(&format!("{}. {}", "a".repeat(198), "b".repeat(30)));
    assert!(!name.ends_with('.') && !name.ends_with(' '), "{name:?}");
}
