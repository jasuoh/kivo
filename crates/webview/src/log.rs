//! Addresses in warnings. A desktop may keep stderr in its own log (the systemd journal), where
//! neither "Clear history" nor "Clear data" reaches it, so warnings leave them out.

use std::ffi::OsString;

/// `url` as a warning may print it: hidden, unless `KIVO_LOG_ADDRESSES=1` asks for the
/// addresses (for a bug report). Every warning that names an address goes through this.
pub(crate) fn address(url: impl Into<String>) -> String {
    shown(url.into(), std::env::var_os("KIVO_LOG_ADDRESSES"))
}

fn shown(url: String, setting: Option<OsString>) -> String {
    if setting.is_some_and(|s| s == "1") {
        url
    } else {
        "(address hidden)".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://user:pw@example.org/private?q=secret#part";

    #[test]
    fn an_address_is_hidden_unless_the_setting_is_exactly_1() {
        for setting in [None, Some(""), Some("0"), Some("true")] {
            let shown = shown(URL.into(), setting.map(Into::into));
            assert_eq!(shown, "(address hidden)", "{setting:?}");
        }
    }

    #[test]
    fn the_setting_shows_the_address_for_a_bug_report() {
        assert_eq!(shown(URL.into(), Some("1".into())), URL);
    }
}
