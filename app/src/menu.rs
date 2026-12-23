//! What a page's context menu offers.

use kivo_chrome::{PageMenuAction as Action, PageMenuItem};
use kivo_model::State;
use kivo_webview::MenuTarget;

/// Longest piece of the selection in "Search … for", in characters.
const SEARCH_LABEL_CHARS: usize = 30;

/// The entries that can work on `target`, in order.
pub fn menu_items(target: &MenuTarget, state: &State) -> Vec<PageMenuItem> {
    let (link, image) = (target.link.is_some(), target.image.is_some());
    let mut quoted: String = target.selection.chars().take(SEARCH_LABEL_CHARS).collect();
    if quoted.len() < target.selection.len() {
        quoted.push('\u{2026}');
    }
    let search = format!(
        "Search {} for \u{201c}{quoted}\u{201d}",
        state.search_engine.name()
    );
    [
        (link, Action::OpenLink, "Open link in new tab"),
        (link, Action::CopyLink, "Copy link address"),
        (image, Action::OpenImage, "Open image in new tab"),
        (image, Action::CopyImage, "Copy image address"),
        (target.cut, Action::Cut, "Cut"),
        (target.copy, Action::Copy, "Copy"),
        (target.paste, Action::Paste, "Paste"),
        (target.select_all, Action::SelectAll, "Select all"),
        (!target.selection.is_empty(), Action::Search, &search),
        (target.can_go_back, Action::Back, "Back"),
        (target.can_go_forward, Action::Forward, "Forward"),
        (true, Action::Reload, "Reload"),
        // Like "Open DevTools" in the command bar.
        (state.developer_mode, Action::Inspect, "Inspect element"),
    ]
    .into_iter()
    .filter(|(works, ..)| *works)
    .map(|(_, action, label)| PageMenuItem {
        action,
        label: label.to_owned(),
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actions(target: &MenuTarget, state: &State) -> Vec<Action> {
        menu_items(target, state).iter().map(|i| i.action).collect()
    }

    #[test]
    fn a_plain_page_offers_navigation_that_works() {
        let mut state = State::default();
        let mut target = MenuTarget::default();
        assert_eq!(actions(&target, &state), [Action::Reload]);
        target.can_go_back = true;
        target.can_go_forward = true;
        let all = [Action::Back, Action::Forward, Action::Reload];
        assert_eq!(actions(&target, &state), all);
        state.developer_mode = true;
        assert_eq!(actions(&target, &state).last(), Some(&Action::Inspect));
    }

    #[test]
    fn a_linked_image_offers_both_addresses() {
        let target = MenuTarget {
            link: Some("https://a.example/".into()),
            image: Some("https://a.example/i.png".into()),
            ..Default::default()
        };
        assert_eq!(
            actions(&target, &State::default()),
            [
                Action::OpenLink,
                Action::CopyLink,
                Action::OpenImage,
                Action::CopyImage,
                Action::Reload
            ]
        );
    }

    #[test]
    fn the_search_names_the_engine_and_a_short_piece_of_the_text() {
        let label = |selection: &str| {
            let target = MenuTarget {
                selection: selection.into(),
                copy: true,
                ..Default::default()
            };
            let items = menu_items(&target, &State::default());
            assert_eq!(items[0].action, Action::Copy);
            items[1].label.clone()
        };
        assert_eq!(label("two words"), "Search DuckDuckGo for “two words”");
        let long = format!("Search DuckDuckGo for “{}…”", "ä".repeat(30));
        assert_eq!(label(&"ä".repeat(31)), long);
    }
}
