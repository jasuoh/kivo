//! Notes down how the browser's own process ended, when it did not quit: a Rust panic on the main
//! thread or a fatal signal, Chromium's own checks included (they end in one). Only on this machine:
//! Chromium's crash reporter stays off (`--disable-breakpad`).
//!
//! While the browser runs, [`RECORD`] lies in the profile. A panic hook and a signal handler write
//! into it, a normal quit deletes it, and the next start reads it. A browser that was killed (log out,
//! no memory left) writes nothing, so that is no crash here. Page processes are not covered: their
//! end shows as a notice (`Event::Crashed`).

use std::collections::HashMap;
use std::ffi::{c_int, c_void};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

const RECORD: &str = "crash-record";
const FRAMES: usize = 48;
const SIGNALS: [(c_int, &str); 6] = [
    (libc::SIGSEGV, "SIGSEGV"),
    (libc::SIGABRT, "SIGABRT"),
    (libc::SIGILL, "SIGILL"),
    (libc::SIGTRAP, "SIGTRAP"),
    (libc::SIGBUS, "SIGBUS"),
    (libc::SIGFPE, "SIGFPE"),
];

/// The record of this run and the process it belongs to: a child that has not started its own
/// program yet has the handler too.
static OPEN: OnceLock<(File, u32)> = OnceLock::new();

/// How the last run ended. Holds no page address, no typed text and no name of the user: places in
/// our source code and in program files only.
#[derive(Debug, PartialEq)]
pub struct Crash {
    pub time: SystemTime,
    /// Such as `panic at app/src/main.rs:12:3` and `signal 11 (SIGSEGV)`.
    pub how: Vec<String>,
    /// `<program file>+0x<offset>`, the innermost first.
    pub frames: Vec<String>,
}

/// This run's record; [`CrashWatch::quit`] says that nothing happened.
pub struct CrashWatch(PathBuf);

impl CrashWatch {
    pub fn quit(self) {
        let _ = fs::remove_file(self.0);
    }
}

/// Reads how the last run ended and watches this one. Call after CEF started: it resets the signal
/// handlers, and only then no other instance has the profile.
pub fn watch_crashes(root: &Path) -> (Option<Crash>, io::Result<CrashWatch>) {
    let path = root.join(RECORD);
    let last = read(&path);
    (last, watch(path))
}

fn watch(path: PathBuf) -> io::Result<CrashWatch> {
    match fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = OpenOptions::new();
    let file = options
        .append(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    if OPEN.set((file, std::process::id())).is_ok() {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let (Some((file, _)), Some(place)) = (OPEN.get(), info.location()) {
                // Without the message: it can hold an address or a file name.
                let main = std::thread::current().name() == Some("main");
                let thread = if main { "main" } else { "other" };
                let _ = writeln!(&*file, "panic {thread} {place}");
            }
            before(info);
        }));
        handle_signals();
    }
    Ok(CrashWatch(path))
}

#[allow(unsafe_code)]
fn handle_signals() {
    // The first call loads a library, which a signal handler must not do.
    let mut frame = std::ptr::null_mut();
    // SAFETY: room for the one frame asked for.
    unsafe { libc::backtrace(&mut frame, 1) };
    for (signal, _) in SIGNALS {
        // SAFETY: `on_signal` has the signature of a plain handler and does only what a handler
        // may do; all zero is a valid `sigaction`, an empty mask included.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as extern "C" fn(c_int) as usize;
            // Once, and then the default: the process ends as it would have without us.
            action.sa_flags = libc::SA_RESETHAND | libc::SA_ONSTACK;
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// Runs in the broken process: no allocation, no lock, only calls that a signal handler may make.
/// `backtrace` is not on that list, so what matters more is written before it.
#[allow(unsafe_code)]
extern "C" fn on_signal(signal: c_int) {
    static WRITTEN: AtomicBool = AtomicBool::new(false);
    // SAFETY: plain system calls on our own buffers and descriptors; `backtrace` gets the size of
    // the array.
    unsafe {
        if let Some((file, process)) = OPEN.get()
            && libc::getpid() as u32 == *process
            && !WRITTEN.swap(true, Ordering::SeqCst)
        {
            let record = file.as_raw_fd();
            write_line(record, b"signal ", signal as usize);
            // Should `backtrace` wait for a lock that the crash left held: end anyway, soon.
            libc::signal(libc::SIGALRM, libc::SIG_DFL);
            libc::alarm(5);
            let mut frames = [std::ptr::null_mut::<c_void>(); FRAMES];
            let count = libc::backtrace(frames.as_mut_ptr(), FRAMES as c_int);
            for frame in frames.iter().take(count.max(0) as usize) {
                write_line(record, b"frame ", *frame as usize);
            }
            // Which program file is where, for the frames. The next start keeps only what they need.
            let maps = libc::open(
                c"/proc/self/maps".as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC,
            );
            let mut part = [0u8; 1024];
            loop {
                let read = libc::read(maps, part.as_mut_ptr().cast(), part.len());
                if read <= 0 {
                    break;
                }
                libc::write(record, part.as_ptr().cast(), read as usize);
            }
        }
        // Delivered when this returns.
        libc::raise(signal);
    }
}

/// `<name><number in hex>\n`, for a signal handler.
#[allow(unsafe_code)]
fn write_line(file: RawFd, name: &[u8], number: usize) {
    let mut line = [0u8; 32];
    let digits = usize::BITS as usize / 4;
    line[..name.len()].copy_from_slice(name);
    for i in 0..digits {
        let digit = (number >> (4 * (digits - 1 - i))) & 0xf;
        line[name.len() + i] = b"0123456789abcdef"[digit];
    }
    let end = name.len() + digits;
    line[end] = b'\n';
    // SAFETY: `end + 1` bytes of `line`: the longest name has 7, a number 16.
    unsafe { libc::write(file, line.as_ptr().cast(), end + 1) };
}

fn read(path: &Path) -> Option<Crash> {
    let time = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    let text = fs::read(path).ok()?;
    let (how, frames) = parse(&String::from_utf8_lossy(&text))?;
    Some(Crash { time, how, frames })
}

/// What a record says, or `None` if the browser did not crash: it was killed, or a thread other than
/// the main one panicked and the browser went on.
fn parse(record: &str) -> Option<(Vec<String>, Vec<String>)> {
    let (mut how, mut frames, mut maps) = (Vec::new(), Vec::new(), Vec::new());
    let mut crashed = false;
    // A line without its end was cut off, by a full disk for example.
    let (record, _) = record.rsplit_once('\n').unwrap_or_default();
    for line in record.lines() {
        let number = |text| usize::from_str_radix(text, 16).ok();
        if let Some((thread, place)) = line
            .strip_prefix("panic ")
            .and_then(|rest| rest.split_once(' '))
        {
            crashed |= thread == "main";
            how.push(format!("panic at {}", without_folder(place)));
        } else if let Some(signal) = line.strip_prefix("signal ").and_then(number) {
            crashed = true;
            let name = SIGNALS.iter().find(|(s, _)| *s as usize == signal);
            how.push(format!("signal {signal} ({})", name.map_or("?", |s| s.1)));
        } else if let Some(frame) = line.strip_prefix("frame ").and_then(number) {
            frames.push(frame);
        } else if let Some(map) = mapping(line) {
            maps.push(map);
        }
    }
    // Where each file starts: its first part.
    let mut starts = HashMap::new();
    for (start, _, file) in &maps {
        let first = starts.entry(*file).or_insert(*start);
        *first = (*first).min(*start);
    }
    let place = |address: usize| {
        let map = maps.iter().find(|m| (m.0..m.1).contains(&address));
        map.map_or("?".into(), |(_, _, file)| {
            // Without its folder, which can hold the user's name.
            let name = file.rsplit('/').next().unwrap_or_default();
            format!("{name}+{:#x}", address - starts[file])
        })
    };
    crashed.then(|| (how, frames.into_iter().map(place).collect()))
}

/// The place of a panic. Those in our own code are relative; those in a dependency start with a folder
/// of the computer that built the browser, which can hold the user's name.
fn without_folder(place: &str) -> &str {
    if !place.starts_with('/') {
        return place;
    }
    let package = place
        .split_once("/registry/src/")
        .and_then(|(_, rest)| rest.split_once('/'));
    let (_, short) = package
        .or_else(|| place.rsplit_once('/'))
        .unwrap_or_default();
    short
}

/// A line of `/proc/self/maps` about a file: from, to, path.
fn mapping(line: &str) -> Option<(usize, usize, &str)> {
    let (range, rest) = line.split_once(' ')?;
    let (start, end) = range.split_once('-')?;
    let hex = |text| usize::from_str_radix(text, 16).ok();
    Some((hex(start)?, hex(end)?, &rest[rest.find('/')?..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_name_their_program_file_without_its_folder() {
        let record = "signal 000000000000000b\n\
                      frame 0000000000005010\n\
                      frame 0000000000009000\n\
                      frame 0000000000000001\n\
                      4000-5000 r--p 00000000 00:00 1    /home/ada/My apps/suvo/libcef.so\n\
                      5000-6000 r-xp 00001000 00:00 1    /home/ada/My apps/suvo/libcef.so\n\
                      9000-a000 rw-p 00000000 00:00 0    [heap]\n";
        let (how, frames) = parse(record).unwrap();
        assert_eq!(how, ["signal 11 (SIGSEGV)"]);
        assert_eq!(frames, ["libcef.so+0x1010", "?", "?"]);
    }

    #[test]
    fn the_place_of_a_panic_has_no_folder_of_this_computer() {
        for (place, shown) in [
            (
                "/home/ada/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-0.3.0/src/app.rs:1:2",
                "gpui-0.3.0/src/app.rs:1:2",
            ),
            ("/home/ada/My code/zed/src/app.rs:1:2", "app.rs:1:2"),
            ("app/src/main.rs:1:2", "app/src/main.rs:1:2"),
        ] {
            let (how, _) = parse(&format!("panic main {place}\n")).unwrap();
            assert_eq!(how, [format!("panic at {shown}")]);
        }
    }

    #[test]
    fn a_line_that_was_cut_off_does_not_count() {
        let record = "signal 000000000000000b\nframe 0000000000004010\n\
                      4000-5000 r--p 00000000 00:00 1    /home/ada";
        assert_eq!(parse(record).unwrap().1, ["?"]);
        assert_eq!(parse("panic main /home/ada"), None);
    }

    #[test]
    fn a_panic_is_a_crash_only_on_the_main_thread() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("panic other app/src/import.rs:3:4\n"), None);
        let (how, _) = parse("panic main app/src/main.rs:1:2\nsignal 6\n").unwrap();
        assert_eq!(how, ["panic at app/src/main.rs:1:2", "signal 6 (SIGABRT)"]);
    }

    /// In a process of its own, which this test starts and which dies.
    #[test]
    fn a_dying_process_leaves_its_signal_and_where_it_was() {
        const DIR: &str = "SUVO_TEST_CRASH_DIR";
        if let Some(dir) = std::env::var_os(DIR) {
            let (_, watch) = watch_crashes(Path::new(&dir));
            let _watch = watch.unwrap();
            std::process::abort();
        }
        let dir = std::env::temp_dir().join(format!("suvo-crash-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let name = "crash::tests::a_dying_process_leaves_its_signal_and_where_it_was";
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads=1"])
            .env(DIR, &dir)
            .output()
            .unwrap()
            .status;
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            status.signal(),
            Some(libc::SIGABRT),
            "it ends as without us"
        );
        let crash = read(&dir.join(RECORD)).unwrap();
        assert_eq!(crash.how, ["signal 6 (SIGABRT)"]);
        let own = std::env::current_exe().unwrap();
        let own = format!("{}+0x", own.file_name().unwrap().to_string_lossy());
        assert!(
            crash.frames.iter().any(|f| f.starts_with(&own)),
            "{crash:?}"
        );
        // The next run reads it, and a run that quits leaves nothing.
        fs::write(dir.join(RECORD), "signal 6\n").unwrap();
        let (last, watch) = watch_crashes(&dir);
        assert!(last.is_some());
        watch.unwrap().quit();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
