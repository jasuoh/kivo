//! Printing: Chromium writes what is to be printed as a PDF, which the app hands to the system's print
//! dialog. The same way for Ctrl+P and `window.print()`, so a page that prints a frame, or changes
//! itself for the print, gets what it asked for: its script waits until the PDF is written.

use std::fs::File;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cef::*;
use futures::channel::oneshot;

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

const DPI: i32 = 300;

fn fill(settings: &mut PrintSettings) {
    let (width, height) = paper(&paper_locale());
    let width = (width * f64::from(DPI)) as i32;
    let height = (height * f64::from(DPI)) as i32;
    settings.set_dpi(DPI);
    settings.set_printer_printable_area(
        Some(&Size { width, height }),
        Some(&Rect {
            x: 0,
            y: 0,
            width,
            height,
        }),
        1,
    );
    // Chromium waits forever for a printer without a name.
    settings.set_device_name(Some(&CefString::from("PDF")));
    settings.set_color_model(ColorModel::COLOR);
    settings.set_copies(1);
}

/// What was printed: the PDF, already deleted from the disk, and its title.
pub struct Printed {
    pub file: File,
    pub title: String,
}

/// Something to print, before Chromium writes it: [`PrintRequest::write`], or drop it to cancel. A
/// page that called `window.print()` waits for either.
pub struct PrintRequest(Mutex<Option<(PrintDialogCallback, oneshot::Receiver<Printed>)>>);

impl PrintRequest {
    /// Has Chromium write the PDF. `None` if it could not, or for a second call. The page may be
    /// closed meanwhile: a window opened only to print something closes itself.
    pub async fn write(&self) -> Option<Printed> {
        let (callback, printed) = lock(&self.0).take()?;
        match print_settings_create() {
            Some(mut settings) => {
                fill(&mut settings);
                callback.cont(Some(&mut settings));
            }
            None => callback.cancel(),
        }
        printed.await.ok()
    }
}

impl std::fmt::Debug for PrintRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PrintRequest")
    }
}

impl Drop for PrintRequest {
    fn drop(&mut self) {
        if let Some((callback, _)) = lock(&self.0).take() {
            callback.cancel();
        }
    }
}

impl Page {
    /// Prints the page: [`Event::PrintRequested`] follows once it is laid out.
    pub fn print(&self) {
        if let Some(host) = self.host() {
            self.0.print_asked.store(true, Ordering::SeqCst);
            host.print();
        }
    }
}

wrap_print_handler! {
    // Chromium asks for a new one for each print, so one print never ends another.
    pub(crate) struct PagePrintHandler {
        shared: Arc<Shared>,
        // Gets the PDF; dropped without one if there is none.
        result: Arc<Mutex<Option<oneshot::Sender<Printed>>>>,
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
            if let Some(settings) = settings.filter(|_| get_defaults == 1) {
                fill(settings);
            }
        }

        /// In place of Chromium's dialog. Unless the user asked the browser to print, it takes a
        /// gesture like a download, so a page cannot open the dialog in a loop.
        fn on_print_dialog(
            &self,
            _browser: Option<&mut Browser>,
            _has_selection: i32,
            callback: Option<&mut PrintDialogCallback>,
        ) -> i32 {
            let asked = self.shared.print_asked.swap(false, Ordering::SeqCst);
            let allowed = asked || lock(&self.shared.gesture).allow(Instant::now());
            let Some(callback) = callback.filter(|_| allowed) else {
                return 0;
            };
            let (done, printed) = oneshot::channel();
            *lock(&self.result) = Some(done);
            let request = PrintRequest(Mutex::new(Some((callback.clone(), printed))));
            self.shared.send(Event::PrintRequested(Arc::new(request)));
            1
        }

        /// The PDF is written, in a file only this user can read.
        fn on_print_job(
            &self,
            _browser: Option<&mut Browser>,
            document_name: Option<&CefString>,
            pdf_file_path: Option<&CefString>,
            _callback: Option<&mut PrintJobCallback>,
        ) -> i32 {
            let path = pdf_file_path.map(ToString::to_string).unwrap_or_default();
            let title = document_name.map(ToString::to_string).unwrap_or_default();
            let done = lock(&self.result).take();
            match (take_file(&path), done) {
                (Ok(file), Some(done)) => {
                    let _ = done.send(Printed { file, title });
                }
                (Ok(_), None) => {}
                (Err(error), _) => eprintln!("webview: cannot read the printed page: {error}"),
            }
            // Chromium has nothing more to do.
            0
        }

        /// The end of every print, also a cancelled or failed one.
        fn on_print_reset(&self, _browser: Option<&mut Browser>) {
            lock(&self.result).take();
        }
    }
}

/// Opens the file and deletes it: it stays readable, but nothing of the page stays on the disk.
fn take_file(path: &str) -> std::io::Result<File> {
    let file = File::open(path);
    std::fs::remove_file(path)?;
    file
}

#[cfg(test)]
mod tests {
    use std::io::Read;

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
    fn the_printed_file_is_gone_and_still_readable() {
        let path = std::env::temp_dir().join(format!("suvo-print-test-{}", std::process::id()));
        std::fs::write(&path, "page").unwrap();
        let mut text = String::new();
        let mut file = take_file(path.to_str().unwrap()).unwrap();
        assert!(!path.exists());
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "page");
        assert!(take_file(path.to_str().unwrap()).is_err());
    }
}
