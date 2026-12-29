//! GPUI keystrokes → CEF key events, and the shortcuts a page never receives.

use gpui::{Keystroke, Modifiers};

/// CEF `EVENTFLAG_*` bits.
pub const SHIFT: u32 = 1 << 1;
pub const CONTROL: u32 = 1 << 2;
pub const ALT: u32 = 1 << 3;
pub const LEFT_MOUSE: u32 = 1 << 4;
pub const MIDDLE_MOUSE: u32 = 1 << 5;
pub const RIGHT_MOUSE: u32 = 1 << 6;
pub const COMMAND: u32 = 1 << 7;
/// A wheel event that scrolls at once by exactly its pixels, like a touchpad.
pub const PRECISE_SCROLL: u32 = 1 << 14;

/// Shortcuts the chrome owns (Trust: "the chrome sees input first"): command bar, new / close /
/// reopen / switch tab, bookmark, compact mode, settings, DevTools. `ctrl` means Control, or
/// Command on macOS. The chrome's keystroke interceptor catches them first; the webview refuses
/// them again as a second line.
pub const RESERVED: &[&str] = &[
    "ctrl-l",
    "ctrl-t",
    "ctrl-w",
    "ctrl-s",
    "ctrl-d",
    "ctrl-,",
    "ctrl-1",
    "ctrl-2",
    "ctrl-3",
    "ctrl-4",
    "ctrl-5",
    "ctrl-6",
    "ctrl-7",
    "ctrl-8",
    "ctrl-9",
    "ctrl-shift-i",
    "ctrl-shift-t",
    "f12",
];

/// Whether `keystroke` is one of [`RESERVED`] (Control and Command count the same; F12 with any
/// modifiers).
pub fn is_reserved(keystroke: &Keystroke) -> bool {
    let m = &keystroke.modifiers;
    if keystroke.key == "f12" {
        return true;
    }
    if !(m.control || m.platform) || m.alt {
        return false;
    }
    let mut name = String::from("ctrl-");
    if m.shift {
        name.push_str("shift-");
    }
    name.push_str(&keystroke.key);
    RESERVED.contains(&name.as_str())
}

/// What a shortcut does that the page gets first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageShortcut {
    Find,
    Back,
    Forward,
    Reload,
    /// Reload without the cache.
    ReloadUncached,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Print,
    /// Reader mode on or off.
    Reader,
}

/// The shortcut of a CEF key event, unless the page uses it. These are not reserved, so web
/// editors keep their own search, reload and zoom.
pub fn page_shortcut(windows_key_code: i32, modifiers: u32) -> Option<PageShortcut> {
    use PageShortcut::*;
    const LEFT: i32 = 0x25;
    const RIGHT: i32 = 0x27;
    const ZERO: i32 = 0x30;
    const F: i32 = 0x46;
    const P: i32 = 0x50;
    const R: i32 = 0x52;
    const F5: i32 = 0x74;
    const PAD_PLUS: i32 = 0x6B;
    const PAD_MINUS: i32 = 0x6D;
    const PLUS: i32 = 0xBB;
    const MINUS: i32 = 0xBD;
    let ctrl = modifiers & (CONTROL | COMMAND) != 0;
    let shift = modifiers & SHIFT != 0;
    let alt = modifiers & ALT != 0;
    match (windows_key_code, ctrl, shift, alt) {
        (F, true, false, false) => Some(Find),
        (LEFT, false, false, true) => Some(Back),
        (RIGHT, false, false, true) => Some(Forward),
        (R, true, false, false) | (F5, false, false, false) => Some(Reload),
        (R, true, true, false) | (F5, true, false, false) | (F5, false, true, false) => {
            Some(ReloadUncached)
        }
        // On many layouts plus needs Shift.
        (PLUS | PAD_PLUS, true, _, false) => Some(ZoomIn),
        (MINUS | PAD_MINUS, true, _, false) => Some(ZoomOut),
        (ZERO, true, false, false) => Some(ZoomReset),
        (P, true, false, false) => Some(Print),
        (R, true, false, true) => Some(Reader),
        _ => None,
    }
}

/// The menu key, `VK_APPS`.
const MENU: i32 = 0x5D;

/// Whether a key press asks for the context menu: the menu key or Shift+F10.
pub fn is_context_menu(windows_key_code: i32, modifiers: u32) -> bool {
    const F10: i32 = 0x79;
    match modifiers & (SHIFT | CONTROL | ALT | COMMAND) {
        0 => windows_key_code == MENU,
        SHIFT => windows_key_code == F10,
        _ => false,
    }
}

/// CEF modifier flags for `modifiers`.
pub fn cef_modifiers(modifiers: &Modifiers) -> u32 {
    let mut flags = 0;
    for (on, flag) in [
        (modifiers.shift, SHIFT),
        (modifiers.control, CONTROL),
        (modifiers.alt, ALT),
        (modifiers.platform, COMMAND),
    ] {
        if on {
            flags |= flag;
        }
    }
    flags
}

/// Windows virtual-key code (what CEF expects in `windows_key_code`) for a GPUI key name.
/// Symbols map to their US-layout key, shifted or not.
pub fn windows_key_code(key: &str) -> Option<i32> {
    let code = match key {
        "backspace" => 0x08,
        "tab" => 0x09,
        "enter" => 0x0D,
        "escape" => 0x1B,
        "space" => 0x20,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "end" => 0x23,
        "home" => 0x24,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "menu" => MENU,
        "insert" => 0x2D,
        "delete" => 0x2E,
        // On the number pad.
        "add" => 0x6B,
        "subtract" => 0x6D,
        ";" | ":" => 0xBA,
        "=" | "+" => 0xBB,
        "," | "<" => 0xBC,
        "-" | "_" => 0xBD,
        "." | ">" => 0xBE,
        "/" | "?" => 0xBF,
        "`" | "~" => 0xC0,
        "[" | "{" => 0xDB,
        "\\" | "|" => 0xDC,
        "]" | "}" => 0xDD,
        "'" | "\"" => 0xDE,
        "!" => 0x31,
        "@" => 0x32,
        "#" => 0x33,
        "$" => 0x34,
        "%" => 0x35,
        "^" => 0x36,
        "&" => 0x37,
        "*" => 0x38,
        "(" => 0x39,
        ")" => 0x30,
        f if f.len() > 1 && f.starts_with('f') => {
            let n: i32 = f[1..].parse().ok()?;
            if !(1..=24).contains(&n) {
                return None;
            }
            0x70 + n - 1
        }
        k if k.len() == 1 => {
            let c = k.chars().next()?;
            if !c.is_ascii_alphanumeric() {
                return None;
            }
            c.to_ascii_uppercase() as i32
        }
        _ => return None,
    };
    Some(code)
}

/// The character a key sends as a CEF `CHAR` event although GPUI reports no text for it:
/// Enter inserts a line break or submits a form on `keypress`.
pub fn control_char(key: &str) -> Option<u16> {
    (key == "enter").then_some(u16::from(b'\r'))
}

/// Whether a typed character (a CEF `CHAR` event) edits text: printable characters do;
/// Space, Enter, Tab, Escape and other control characters do not (they also scroll, submit,
/// move focus or close). Used to keep a page that may hold unsubmitted input loaded.
pub fn char_edits_text(unit: u16) -> bool {
    !(unit <= 0x20 || unit == 0x7f || (0x80..0xa0).contains(&unit))
}

/// Whether a key press edits text: Backspace, Delete, and cut or paste (Ctrl or Command with X
/// or V). Arrows, Page Up/Down, Home/End and other keys only move or scroll.
pub fn key_edits_text(windows_key_code: i32, modifiers: u32) -> bool {
    const BACKSPACE: i32 = 0x08;
    const DELETE: i32 = 0x2e;
    const X: i32 = 0x58;
    const V: i32 = 0x56;
    match windows_key_code {
        BACKSPACE | DELETE => true,
        X | V => modifiers & (CONTROL | COMMAND) != 0,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    #[test]
    fn every_listed_shortcut_is_reserved() {
        for name in RESERVED {
            assert!(is_reserved(&ks(name)), "{name}");
        }
        // Command on macOS counts as Control.
        assert!(is_reserved(&ks("cmd-l")));
        assert!(is_reserved(&ks("cmd-w")));
        assert!(is_reserved(&ks("shift-f12")));
    }

    #[test]
    fn the_reserved_list_is_exactly_this() {
        // Changing the list is a Trust change (docs/contracts/bridge.md): update both.
        assert_eq!(
            RESERVED,
            [
                "ctrl-l",
                "ctrl-t",
                "ctrl-w",
                "ctrl-s",
                "ctrl-d",
                "ctrl-,",
                "ctrl-1",
                "ctrl-2",
                "ctrl-3",
                "ctrl-4",
                "ctrl-5",
                "ctrl-6",
                "ctrl-7",
                "ctrl-8",
                "ctrl-9",
                "ctrl-shift-i",
                "ctrl-shift-t",
                "f12",
            ]
        );
    }

    #[test]
    fn page_shortcuts_are_not_reserved() {
        for name in [
            "l",
            "shift-l",
            "ctrl-a",
            "ctrl-f",
            "ctrl-c",
            "ctrl-v",
            "ctrl-z",
            "ctrl-0",
            "ctrl-i",
            "alt-l",
            "ctrl-alt-l",
            "escape",
            "enter",
            "tab",
            "f5",
            "f11",
        ] {
            assert!(!is_reserved(&ks(name)), "{name}");
        }
    }

    #[test]
    fn key_codes() {
        assert_eq!(windows_key_code("a"), Some(0x41));
        assert_eq!(windows_key_code("z"), Some(0x5A));
        assert_eq!(windows_key_code("0"), Some(0x30));
        assert_eq!(windows_key_code("enter"), Some(0x0D));
        assert_eq!(windows_key_code("f1"), Some(0x70));
        assert_eq!(windows_key_code("f12"), Some(0x7B));
        assert_eq!(windows_key_code("?"), windows_key_code("/"));
        assert_eq!(windows_key_code("!"), windows_key_code("1"));
        assert_eq!(windows_key_code("f99"), None);
        assert_eq!(windows_key_code("fn"), None);
        assert_eq!(windows_key_code("ä"), None);
        assert_eq!(windows_key_code("unknown"), None);
    }

    #[test]
    fn only_text_edits_count_as_typing() {
        for c in ['a', 'Z', '1', '.', 'ü', '€'] {
            assert!(char_edits_text(c as u16), "{c:?}");
        }
        for c in [' ', '\r', '\t', '\u{1b}', '\u{7f}'] {
            assert!(!char_edits_text(c as u16), "{c:?}");
        }
        let code = |k: &str| windows_key_code(k).unwrap();
        assert!(key_edits_text(code("backspace"), 0));
        assert!(key_edits_text(code("delete"), 0));
        assert!(key_edits_text(code("v"), CONTROL));
        assert!(key_edits_text(code("x"), COMMAND));
        assert!(
            !key_edits_text(code("v"), 0),
            "the CHAR event counts for a plain v"
        );
        for key in [
            "up", "down", "left", "right", "pagedown", "pageup", "home", "end", "space",
        ] {
            assert!(!key_edits_text(code(key), 0), "{key}");
        }
    }

    #[test]
    fn shortcuts_the_page_gets_first() {
        let shortcut = |name| {
            let k = ks(name);
            assert!(!is_reserved(&k), "{name}");
            page_shortcut(
                windows_key_code(&k.key).unwrap(),
                cef_modifiers(&k.modifiers),
            )
        };
        for (name, expected) in [
            ("ctrl-f", PageShortcut::Find),
            ("cmd-f", PageShortcut::Find),
            ("alt-left", PageShortcut::Back),
            ("alt-right", PageShortcut::Forward),
            ("ctrl-r", PageShortcut::Reload),
            ("f5", PageShortcut::Reload),
            ("ctrl-shift-r", PageShortcut::ReloadUncached),
            ("ctrl-f5", PageShortcut::ReloadUncached),
            ("shift-f5", PageShortcut::ReloadUncached),
            ("ctrl-=", PageShortcut::ZoomIn),
            ("ctrl-+", PageShortcut::ZoomIn),
            ("ctrl-shift-=", PageShortcut::ZoomIn),
            ("ctrl-add", PageShortcut::ZoomIn),
            ("ctrl--", PageShortcut::ZoomOut),
            ("ctrl-subtract", PageShortcut::ZoomOut),
            ("ctrl-0", PageShortcut::ZoomReset),
            ("ctrl-p", PageShortcut::Print),
            ("ctrl-alt-r", PageShortcut::Reader),
        ] {
            assert_eq!(shortcut(name), Some(expected), "{name}");
        }
        for name in [
            "f",
            "r",
            "0",
            "-",
            "left",
            "shift-f",
            "alt-f",
            "ctrl-shift-f",
            "ctrl-alt-f",
            "ctrl-g",
            "ctrl-shift-alt-r",
            "p",
            "ctrl-shift-p",
            "ctrl-left",
            "shift-alt-left",
            "alt-f5",
            "ctrl-alt-0",
        ] {
            assert_eq!(shortcut(name), None, "{name}");
        }
    }

    #[test]
    fn modifier_flags() {
        let m = Modifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(cef_modifiers(&m), CONTROL | SHIFT);
        assert_eq!(cef_modifiers(&Modifiers::default()), 0);
    }
}
