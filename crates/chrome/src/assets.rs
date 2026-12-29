//! The chrome's icons, compiled into the binary (nothing is ever loaded from the network).

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[
            $((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../icons/", $name, ".svg")))),*
        ];
    };
}

icons!(
    "back",
    "book",
    "clock",
    "close",
    "code",
    "command",
    "download",
    "folder",
    "forward",
    "globe",
    "heart",
    "home",
    "music",
    "open",
    "plus",
    "reload",
    "search",
    "settings",
    "shield",
    "shield-off",
    "spinner",
    "split",
    "star",
    "star-filled",
    "work",
);

/// Serves the chrome's icons; pass it to `Application::with_assets`.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_file_is_served() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/icons");
        let files = std::fs::read_dir(dir).unwrap().count();
        assert_eq!(files, ICONS.len());
        assert!(Assets.load("icons/shield.svg").unwrap().is_some());
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
    }
}
