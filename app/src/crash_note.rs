//! The note about a crash of the browser: a text file in the profile that the user can read and add to
//! a bug report. Nothing sends it.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::UNIX_EPOCH;

use suvo_webview::Crash;

const FILE: &str = "crash-note.txt";

/// What the user reads at the next start. Short: it goes away after a few seconds.
pub const NOTICE: &str = "Suvo crashed the last time. Nothing was sent. The command bar has \u{201c}Open crash note\u{201d}.";

/// Writes the note about `crash`, in place of an older one.
pub fn write(root: &Path, crash: &Crash) -> std::io::Result<()> {
    let path = root.join(FILE);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true).mode(0o600);
    options.open(&path)?.write_all(text(crash).as_bytes())
}

/// Opens the note in the desktop's text editor. Returns whether there is one.
pub fn open() -> bool {
    let note = suvo_webview::profile_root().map(|root| root.join(FILE));
    match note {
        Ok(note) if note.is_file() => {
            crate::downloads::launch(&note);
            true
        }
        _ => false,
    }
}

fn text(crash: &Crash) -> String {
    let secs = crash.time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = secs.as_secs();
    let (hour, minute) = (secs / 3600 % 24, secs / 60 % 60);
    let mut frames = crash.frames.join("\n  ");
    if frames.is_empty() {
        frames = "unknown".into();
    }
    format!(
        "Suvo crashed. This note is only on your computer, Suvo sends it to nobody.\n\
         It holds no page addresses and nothing you typed. It helps in a bug report:\n\
         https://github.com/jasuoh/suvo/issues\n\n\
         Version: {} (CEF {})\n\
         When: {} {hour:02}:{minute:02} UTC\n\
         How: {}\n\
         Where:\n  {frames}\n",
        crate::new_version::VERSION,
        suvo_webview::cef_version(),
        crate::filters::calendar_date(secs / 86_400),
        crash.how.join(", "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_note_says_when_how_and_where() {
        let crash = Crash {
            time: UNIX_EPOCH + Duration::from_secs(1_798_556_580),
            how: vec!["signal 11 (SIGSEGV)".into()],
            frames: vec!["libcef.so+0x10".into(), "suvo+0x20".into()],
        };
        let text = text(&crash);
        assert!(text.contains("When: 2026-12-29 15:03 UTC\nHow: signal 11 (SIGSEGV)\n"));
        assert!(
            text.ends_with("Where:\n  libcef.so+0x10\n  suvo+0x20\n"),
            "{text}"
        );
    }
}
