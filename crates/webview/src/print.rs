//! Printing: Chromium writes the page as a PDF, which the app hands to the system's print dialog.

use std::fs::{DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use cef::*;

use crate::page::{Event, Page, Shared, lock};

/// Inches: A4, and the paper of North America.
const A4: (f64, f64) = (8.27, 11.69);
const LETTER: (f64, f64) = (8.5, 11.0);

/// The paper for a locale such as `en_US.UTF-8`.
fn paper(locale: &str) -> (f64, f64) {
    let country = locale.split(['.', '@']).next().unwrap_or_default();
    let country = country.split('_').nth(1).unwrap_or_default();
    match country {
        "US" | "CA" | "MX" => LETTER,
        _ => A4,
    }
}

/// The locale for paper, as the C library picks it.
fn paper_locale() -> String {
    ["LC_ALL", "LC_PAPER", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}

/// A new folder only this user can read.
fn private_dir() -> std::io::Result<PathBuf> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.subsec_nanos());
    let name = format!("suvo-print-{}-{number}-{nanos}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    // Fails if anything has this name already, a link too.
    DirBuilder::new().mode(0o700).create(&dir)?;
    Ok(dir)
}

impl Page {
    /// Writes the page as a PDF; [`Event::PrintReady`] follows.
    pub fn print(&self) {
        let dir = match private_dir() {
            Ok(dir) => dir,
            Err(error) => {
                eprintln!("webview: no folder to print to: {error}");
                self.0.send(Event::PrintReady(None));
                return;
            }
        };
        let Some(host) = self.host() else {
            let _ = std::fs::remove_dir(&dir);
            self.0.send(Event::PrintReady(None));
            return;
        };
        let path = CefString::from(dir.join("page.pdf").to_string_lossy().as_ref());
        let (paper_width, paper_height) = paper(&paper_locale());
        let settings = PdfPrintSettings {
            paper_width,
            paper_height,
            prefer_css_page_size: 1,
            ..Default::default()
        };
        let mut done = PdfDone::new(self.0.clone(), dir);
        host.print_to_pdf(Some(&path), Some(&settings), Some(&mut done));
    }
}

wrap_pdf_print_callback! {
    struct PdfDone {
        shared: Arc<Shared>,
        dir: PathBuf,
    }

    impl PdfPrintCallback {
        fn on_pdf_print_finished(&self, _path: Option<&CefString>, ok: i32) {
            let file = (ok == 1).then(|| File::open(self.dir.join("page.pdf")).ok()).flatten();
            // The open file stays readable; nothing of the page stays on the disk.
            if let Err(error) = std::fs::remove_dir_all(&self.dir) {
                eprintln!("webview: cannot delete the printed page: {error}");
            }
            self.shared.send(Event::PrintReady(file.map(Arc::new)));
        }
    }
}

wrap_print_handler! {
    pub(crate) struct PagePrintHandler {
        shared: Arc<Shared>,
    }

    impl PrintHandler {
        /// Without a paper Chromium shows an error in a window of its own and never gets to
        /// `on_print_dialog`.
        fn on_print_settings(
            &self,
            _browser: Option<&mut Browser>,
            settings: Option<&mut PrintSettings>,
            get_defaults: i32,
        ) {
            const DPI: i32 = 300;
            let Some(settings) = settings.filter(|_| get_defaults == 1) else {
                return;
            };
            let (width, height) = paper(&paper_locale());
            let width = (width * f64::from(DPI)) as i32;
            let height = (height * f64::from(DPI)) as i32;
            settings.set_dpi(DPI);
            settings.set_printer_printable_area(
                Some(&Size { width, height }),
                Some(&Rect { x: 0, y: 0, width, height }),
                1,
            );
        }

        /// `window.print()`: always cancelled here; the app prints the page as for Ctrl+P. Like a
        /// download it takes a click or key press, so a page cannot open the dialog in a loop.
        fn on_print_dialog(
            &self,
            _browser: Option<&mut Browser>,
            _has_selection: i32,
            _callback: Option<&mut PrintDialogCallback>,
        ) -> i32 {
            if lock(&self.shared.gesture).allow(std::time::Instant::now()) {
                self.shared.send(Event::PrintRequested);
            }
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn north_america_gets_letter_paper() {
        for locale in ["en_US.UTF-8", "fr_CA", "es_MX.UTF-8@x"] {
            assert_eq!(paper(locale), LETTER, "{locale}");
        }
        for locale in ["de_DE.UTF-8", "en_GB", "C.UTF-8", "C", "", "en"] {
            assert_eq!(paper(locale), A4, "{locale}");
        }
    }

    #[test]
    fn the_folder_is_new_and_private() {
        let (a, b) = (private_dir().unwrap(), private_dir().unwrap());
        assert_ne!(a, b);
        assert_eq!(a.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        std::fs::remove_dir(a).unwrap();
        std::fs::remove_dir(b).unwrap();
    }
}
