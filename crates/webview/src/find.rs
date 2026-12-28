//! Find in page with CEF's own search, and Ctrl+F for pages that do not use it themselves.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use cef::*;

use crate::keys;
use crate::page::{Event, Page, Shared, lock};

impl Page {
    /// Searches the page for `text`, ignoring case, and goes to a match; [`Event::FindResult`]
    /// answers. The same text again goes on to the next match, or the previous one: say so with
    /// `step`, or an ended search goes back to the match it ended on. An empty text ends the search.
    pub fn find(&self, text: &str, forward: bool, step: bool) {
        if text.is_empty() {
            self.stop_finding();
            return;
        }
        let Some(host) = self.host() else { return };
        let ended = !self.0.finding.swap(true, Ordering::SeqCst);
        self.0.scroll_to_match.store(true, Ordering::SeqCst);
        // Chromium starts at the selection, so the first search finds the old match again.
        if !step {
            lock(&self.0.step_after).take();
        } else if ended && self.0.on_match.load(Ordering::SeqCst) {
            *lock(&self.0.step_after) = Some((text.to_owned(), forward));
        }
        // `find_next` is always 1. CEF 158 hands it to Chromium as "go to a match" (0 would only
        // highlight them); whether the search is new Chromium sees from the text.
        host.find(Some(&CefString::from(text)), forward.into(), 0, 1);
    }

    /// Ends the search and removes its highlights. The current match stays selected, as in
    /// Chrome, and the next search starts there.
    pub fn stop_finding(&self) {
        if self.0.finding.swap(false, Ordering::SeqCst)
            && let Some(host) = self.host()
        {
            lock(&self.0.step_after).take();
            host.stop_finding(0);
        }
    }
}

/// CEF's counts as they leave the webview: page data, never negative, the current match within
/// the total.
fn result(count: i32, active: i32) -> Event {
    let count = count.max(0) as u32;
    let active = (active.max(0) as u32).min(count);
    Event::FindResult { count, active }
}

/// How far to turn the wheel so that a match outside the view comes to its middle; `None` if it is
/// in view. `rect` is the match and `view` the view's size, in view pixels.
fn wheel_to(rect: &Rect, view: (i32, i32)) -> Option<(i32, i32)> {
    let along = |start: i32, length: i32, view: i32| {
        let inside = start >= 0 && start.saturating_add(length) <= view;
        if inside {
            0
        } else {
            (view / 2).saturating_sub(start.saturating_add(length / 2))
        }
    };
    if rect.width <= 0 || rect.height <= 0 {
        return None;
    }
    let (dx, dy) = (
        along(rect.x, rect.width, view.0),
        along(rect.y, rect.height, view.1),
    );
    (dx != 0 || dy != 0).then_some((dx, dy))
}

wrap_find_handler! {
    pub(crate) struct PageFindHandler {
        shared: Arc<Shared>,
    }

    impl FindHandler {
        fn on_find_result(
            &self,
            browser: Option<&mut Browser>,
            _identifier: i32,
            count: i32,
            selection_rect: Option<&Rect>,
            active_match_ordinal: i32,
            final_update: i32,
        ) {
            if final_update != 1 || !self.shared.finding.load(Ordering::SeqCst) {
                return;
            }
            let found = active_match_ordinal > 0;
            self.shared.on_match.store(found, Ordering::SeqCst);
            let step = lock(&self.shared.step_after).take();
            if found && let Some((text, forward)) = step {
                if let Some(host) = browser.and_then(|b| b.host()) {
                    host.find(Some(&CefString::from(text.as_str())), forward.into(), 0, 1);
                }
                return;
            }
            self.shared.send(result(count, active_match_ordinal));
            // CEF 158 finds without scrolling: it passes "run synchronously: no" where Chromium
            // now expects "scroll to the match". Fixed in CEF 160; drop this with that update.
            // The wheel goes to the middle of the view, so the match is found in a page that
            // scrolls inside a frame or a box of its own too, as long as that is what is there.
            let view = self.shared.view_size();
            // Only once per search: Chromium reports again, with the old rectangle, whenever a
            // frame comes or goes.
            if found
                && self.shared.scroll_to_match.swap(false, Ordering::SeqCst)
                && let Some((dx, dy)) = selection_rect.and_then(|r| wheel_to(r, view))
                && let Some(host) = browser.and_then(|b| b.host())
            {
                let at = MouseEvent {
                    x: view.0 / 2,
                    y: view.1 / 2,
                    modifiers: keys::PRECISE_SCROLL,
                };
                host.send_mouse_wheel_event(Some(&at), dx, dy);
            }
        }
    }
}

wrap_keyboard_handler! {
    pub(crate) struct PageKeyboardHandler {
        shared: Arc<Shared>,
    }

    impl KeyboardHandler {
        /// CEF calls this only for keys the page did not use (`preventDefault`), and only for
        /// keys the user pressed, never for events a script made.
        fn on_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: Option<&mut sys::XEvent>,
        ) -> i32 {
            let shortcut = event
                .filter(|e| e.type_ == KeyEventType::RAWKEYDOWN)
                .and_then(|e| keys::page_shortcut(e.windows_key_code, e.modifiers));
            if let Some(shortcut) = shortcut {
                self.shared.send(Event::Shortcut(shortcut));
            }
            shortcut.is_some().into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_scrolls_only_to_a_match_out_of_view() {
        let rect = |x, y| Rect {
            x,
            y,
            width: 40,
            height: 20,
        };
        let view = (1000, 600);
        assert_eq!(wheel_to(&rect(8, 8), view), None);
        assert_eq!(wheel_to(&rect(960, 580), view), None);
        // Below the view: turn down until it is in the middle; above: up.
        assert_eq!(wheel_to(&rect(8, 2090), view), Some((0, -1800)));
        assert_eq!(wheel_to(&rect(8, -110), view), Some((0, 400)));
        assert_eq!(wheel_to(&rect(980, 8), view), Some((-500, 0)));
        // No rectangle (nothing found, or Chromium does not know it).
        assert_eq!(wheel_to(&Rect::default(), view), None);
        // Nonsense from the renderer does not overflow.
        assert!(wheel_to(&rect(i32::MAX, i32::MIN), view).is_some());
    }

    #[test]
    fn counts_are_never_negative_and_the_match_is_within_the_total() {
        let of = |count, active| match result(count, active) {
            Event::FindResult { count, active } => (count, active),
            other => panic!("{other:?}"),
        };
        assert_eq!(of(12, 3), (12, 3));
        assert_eq!(of(0, 0), (0, 0));
        assert_eq!(of(-1, -1), (0, 0));
        assert_eq!(of(2, 9), (2, 2));
    }
}
