//! The context menu: CEF says what is under the pointer, the chrome draws the menu
//! ([`Event::ContextMenu`]). CEF's own menu never shows. A page that handles `contextmenu` itself
//! keeps its menu: then CEF does not ask.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use cef::*;

use crate::page::{Event, Page, Shared, text};
use crate::policy::{self, TEXT_MAX_CHARS};

/// What the user clicked on. Page data: addresses passed the page-URL rule, text is plain and
/// capped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuTarget {
    pub link: Option<String>,
    pub image: Option<String>,
    /// The selected text, empty without one that may be copied (a password).
    pub selection: String,
    /// What works in the text field there; all `false` outside one, but for `copy`.
    pub cut: bool,
    pub copy: bool,
    pub paste: bool,
    pub select_all: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

/// An editing command for the frame of a [`ContextMenu`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// The user asked for the context menu.
#[derive(Clone)]
pub struct ContextMenu {
    /// In logical pixels of the view.
    pub x: i32,
    pub y: i32,
    pub target: MenuTarget,
    shared: Arc<Shared>,
    /// The page load, frame and address it was opened on: a later document gets nothing.
    load: u64,
    frame: Frame,
    frame_url: String,
}

impl std::fmt::Debug for ContextMenu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextMenu").finish_non_exhaustive()
    }
}

fn frame_url(frame: &Frame) -> String {
    CefString::from(&frame.url()).to_string()
}

impl ContextMenu {
    /// Carries out an editing command where the menu was opened, unless that document is gone: a
    /// page the user did not choose must not get the clipboard.
    pub fn edit(&self, edit: Edit) {
        let same = self.shared.load.load(Ordering::SeqCst) == self.load
            && self.frame.is_valid() == 1
            && frame_url(&self.frame) == self.frame_url;
        if !same {
            return;
        }
        if matches!(edit, Edit::Cut | Edit::Paste) {
            self.shared.typed.store(true, Ordering::SeqCst);
        }
        match edit {
            Edit::Cut => self.frame.cut(),
            Edit::Copy => self.frame.copy(),
            Edit::Paste => self.frame.paste(),
            Edit::SelectAll => self.frame.select_all(),
        }
    }

    /// Opens DevTools with the element the menu was opened on.
    pub fn inspect(&self) {
        Page(self.shared.clone()).show_dev_tools(Some(&Point {
            x: self.x,
            y: self.y,
        }));
    }
}

/// `target` with what CEF's edit flags allow. Outside a text field only copying makes sense, and
/// only with a selection.
fn with_edit_flags(target: MenuTarget, editable: bool, flags: u32) -> MenuTarget {
    use sys::cef_context_menu_edit_state_flags_t as Flag;
    let can = |flag: Flag| flags & flag.0 != 0;
    let copy = can(Flag::CM_EDITFLAG_CAN_COPY) && !target.selection.is_empty();
    MenuTarget {
        cut: editable && copy && can(Flag::CM_EDITFLAG_CAN_CUT),
        copy,
        paste: editable && can(Flag::CM_EDITFLAG_CAN_PASTE),
        select_all: editable && can(Flag::CM_EDITFLAG_CAN_SELECT_ALL),
        selection: if copy {
            target.selection
        } else {
            String::new()
        },
        ..target
    }
}

wrap_context_menu_handler! {
    pub(crate) struct PageContextMenu {
        shared: Arc<Shared>,
    }

    impl ContextMenuHandler {
        fn on_before_context_menu(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
        ) {
            // Empty: CEF shows none.
            if let Some(model) = model {
                model.clear();
            }
            let shared = &self.shared;
            // An answer the page held back until the user did something else counts for nothing: the
            // menu would appear under a click meant for the page.
            if !shared.menu_wanted.swap(false, Ordering::SeqCst) {
                return;
            }
            let (Some(browser), Some(frame), Some(params)) = (browser, frame, params) else {
                return;
            };
            let url = |url: &CefStringUserfree| policy::page_url(&CefString::from(url).to_string());
            let image = params.media_type() == sys::cef_context_menu_media_type_t::CM_MEDIATYPE_IMAGE.into();
            let selection = CefString::from(&params.selection_text());
            let target = MenuTarget {
                link: url(&params.link_url()),
                image: image.then(|| url(&params.source_url())).flatten(),
                selection: policy::plain_text(&text(Some(&selection)), TEXT_MAX_CHARS),
                can_go_back: browser.can_go_back() == 1,
                can_go_forward: browser.can_go_forward() == 1,
                ..Default::default()
            };
            let flags = params.edit_state_flags().as_ref().0;
            shared.send(Event::ContextMenu(ContextMenu {
                x: params.xcoord(),
                y: params.ycoord(),
                target: with_edit_flags(target, params.is_editable() == 1, flags),
                shared: shared.clone(),
                load: shared.load.load(Ordering::SeqCst),
                frame_url: frame_url(frame),
                frame: frame.clone(),
            }));
        }

        fn run_context_menu(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _params: Option<&mut ContextMenuParams>,
            _model: Option<&mut MenuModel>,
            callback: Option<&mut RunContextMenuCallback>,
        ) -> i32 {
            if let Some(callback) = callback {
                callback.cancel();
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // CUT | COPY | PASTE | SELECT_ALL as CEF defines them.
    const ALL: u32 = 4 | 8 | 16 | 64;

    fn selected(text: &str) -> MenuTarget {
        MenuTarget {
            selection: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_text_field_offers_what_works_there() {
        let target = with_edit_flags(selected("word"), true, ALL);
        assert!(target.cut && target.copy && target.paste && target.select_all);
        let target = with_edit_flags(selected(""), true, ALL);
        assert!(!target.cut && !target.copy, "nothing is selected");
        assert!(target.paste && target.select_all);
    }

    #[test]
    fn a_page_offers_copying_a_selection_only() {
        let target = with_edit_flags(selected("word"), false, ALL);
        assert!(target.copy && target.selection == "word");
        assert!(!target.cut && !target.paste && !target.select_all);
        assert!(!with_edit_flags(selected(""), false, ALL).copy);
    }

    #[test]
    fn a_selection_that_may_not_be_copied_is_not_passed_on() {
        // A password field.
        let target = with_edit_flags(selected("secret"), true, ALL & !(4 | 8));
        assert_eq!(target.selection, "");
        assert!(!target.cut && !target.copy && target.paste);
    }

    #[test]
    fn only_the_last_input_can_open_a_menu() {
        let page = Page(Page::new_shared(100, 100, 1.0));
        let wanted = || page.0.menu_wanted.load(Ordering::SeqCst);
        let press = |button| page.mouse_click(1, 1, button, false, 1, 0);
        press(MouseButtonType::LEFT);
        assert!(!wanted());
        press(MouseButtonType::RIGHT);
        page.mouse_click(1, 1, MouseButtonType::RIGHT, true, 1, 0);
        assert!(wanted(), "the release belongs to the click");
        press(MouseButtonType::LEFT);
        assert!(!wanted(), "the user went on");
        for (key, modifiers, menu) in [(0x5D, 0, true), (0x79, 0, false), (0x79, 1 << 1, true)] {
            page.key(key, true, modifiers);
            page.key(key, false, modifiers);
            assert_eq!(wanted(), menu, "{key:#x}");
        }
        page.key(0x41, true, 0);
        assert!(!wanted());
    }
}
