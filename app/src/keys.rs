//! Keyboard shortcuts handled by the app before web content sees them.

/// `EVENTFLAG_SHIFT_DOWN` in CEF.
pub const SHIFT: u32 = 1 << 1;
/// `EVENTFLAG_CONTROL_DOWN` in CEF.
pub const CONTROL: u32 = 1 << 2;
const VK_F12: i32 = 0x7B;
const VK_I: i32 = 0x49;

/// F12 or Ctrl+Shift+I (Windows virtual key codes, as CEF reports them on Linux).
pub fn is_devtools_shortcut(windows_key_code: i32, modifiers: u32) -> bool {
    windows_key_code == VK_F12
        || (windows_key_code == VK_I && modifiers & (CONTROL | SHIFT) == CONTROL | SHIFT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f12_and_ctrl_shift_i_open_devtools() {
        assert!(is_devtools_shortcut(0x7B, 0));
        assert!(is_devtools_shortcut(0x49, CONTROL | SHIFT));
    }

    #[test]
    fn other_keys_do_not() {
        assert!(!is_devtools_shortcut(0x49, CONTROL));
        assert!(!is_devtools_shortcut(0x49, SHIFT));
        assert!(!is_devtools_shortcut(0x49, 0));
        assert!(!is_devtools_shortcut(0x7A, 0));
    }
}
