//! The context menu: CEF says what is under the pointer, the chrome draws the menu
//! ([`Event::ContextMenu`]). CEF's own menu never shows. A page that handles `contextmenu` itself
//! keeps its menu: then CEF does not ask.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use cef::*;

use crate::page::{Event, Page, Shared, lock};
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

/// Which menu a page may still get, and which document the last one belongs to.
#[derive(Default)]
pub(crate) struct MenuGate {
    /// Counts what the user did.
    inputs: u64,
    /// The last input asks for a menu, and none came yet.
    wanted: bool,
    /// The input that opened the last menu and the frame it is for, while that has the same document.
    document: Option<(u64, String)>,
}

impl MenuGate {
    /// The user did something; `asks`: it asks for a context menu.
    pub(crate) fn input(&mut self, asks: bool) {
        self.inputs += 1;
        self.wanted = asks;
    }

    /// The page answers with a menu for `frame`: the input it answers, unless the user went on.
    fn open(&mut self, frame: String) -> Option<u64> {
        if !std::mem::take(&mut self.wanted) {
            return None;
        }
        self.document = Some((self.inputs, frame));
        Some(self.inputs)
    }

    /// `frame` has a new document. Returns whether that ends the menu.
    pub(crate) fn new_document(&mut self, main: bool, frame: &str) -> bool {
        self.document
            .take_if(|(_, menu)| main || menu == frame)
            .is_some()
    }

    fn has_document(&self, input: u64) -> bool {
        self.document.as_ref().is_some_and(|(i, _)| *i == input)
    }
}

/// The user asked for the context menu.
#[derive(Clone)]
pub struct ContextMenu {
    /// In logical pixels of the view.
    pub x: i32,
    pub y: i32,
    pub target: MenuTarget,
    shared: Arc<Shared>,
    /// The input that asked for it ([`MenuGate`]).
    input: u64,
    frame: Frame,
}

impl std::fmt::Debug for ContextMenu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextMenu").finish_non_exhaustive()
    }
}

impl ContextMenu {
    /// Whether the user did nothing since asking for it: a page can hold the menu back.
    pub fn is_wanted(&self) -> bool {
        lock(&self.shared.menu).inputs == self.input
    }

    /// Carries out an editing command where the menu was opened, unless that document is gone: a
    /// page the user did not choose must not get the clipboard.
    pub fn edit(&self, edit: Edit) {
        if !lock(&self.shared.menu).has_document(self.input) || self.frame.is_valid() != 1 {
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

/// `target` with what CEF's edit flags allow; `selected`: there is a selection, if only of spaces. Outside a text field only copying makes sense, and
/// only with a selection.
fn with_edit_flags(target: MenuTarget, selected: bool, editable: bool, flags: u32) -> MenuTarget {
    use sys::cef_context_menu_edit_state_flags_t as Flag;
    let can = |flag: Flag| flags & flag.0 != 0;
    let copy = can(Flag::CM_EDITFLAG_CAN_COPY) && selected;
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
            let (Some(browser), Some(frame), Some(params)) = (browser, frame, params) else {
                return;
            };
            // An answer the page held back until the user did something else counts for nothing: the
            // menu would appear under a click meant for the page.
            let id = CefString::from(&frame.identifier()).to_string();
            let Some(input) = lock(&shared.menu).open(id) else {
                return;
            };
            let url = |url: &CefStringUserfree| policy::page_url(&CefString::from(url).to_string());
            let image = params.media_type() == sys::cef_context_menu_media_type_t::CM_MEDIATYPE_IMAGE.into();
            let selection = CefString::from(&params.selection_text()).to_string();
            let target = MenuTarget {
                link: url(&params.link_url()),
                image: image.then(|| url(&params.source_url())).flatten(),
                selection: policy::plain_text(&selection, TEXT_MAX_CHARS),
                can_go_back: browser.can_go_back() == 1,
                can_go_forward: browser.can_go_forward() == 1,
                ..Default::default()
            };
            let flags = params.edit_state_flags().as_ref().0;
            shared.send(Event::ContextMenu(ContextMenu {
                x: params.xcoord(),
                y: params.ycoord(),
                target: with_edit_flags(target, !selection.is_empty(), params.is_editable() == 1, flags),
                shared: shared.clone(),
                input,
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
        let target = with_edit_flags(selected("word"), true, true, ALL);
        assert!(target.cut && target.copy && target.paste && target.select_all);
        let target = with_edit_flags(selected(""), false, true, ALL);
        assert!(!target.cut && !target.copy, "nothing is selected");
        assert!(target.paste && target.select_all);
        let target = with_edit_flags(selected(""), true, true, ALL);
        assert!(target.cut && target.copy, "spaces are selected");
    }

    #[test]
    fn a_page_offers_copying_a_selection_only() {
        let target = with_edit_flags(selected("word"), true, false, ALL);
        assert!(target.copy && target.selection == "word");
        assert!(!target.cut && !target.paste && !target.select_all);
        assert!(!with_edit_flags(selected(""), false, false, ALL).copy);
    }

    #[test]
    fn a_selection_that_may_not_be_copied_is_not_passed_on() {
        // A password field.
        let target = with_edit_flags(selected("secret"), true, true, ALL & !(4 | 8));
        assert_eq!(target.selection, "");
        assert!(!target.cut && !target.copy && target.paste);
    }

    #[test]
    fn only_the_last_input_can_open_a_menu() {
        let page = Page(Page::new_shared(100, 100, 1.0));
        let wanted = || lock(&page.0.menu).wanted;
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

    #[test]
    fn anything_the_user_does_calls_a_menu_off() {
        let page = Page(Page::new_shared(100, 100, 1.0));
        let after = |then: &dyn Fn()| {
            page.mouse_click(1, 1, MouseButtonType::RIGHT, false, 1, 0);
            then();
            lock(&page.0.menu).open("frame".into())
        };
        assert!(after(&|| page.mouse_move(5, 5, 0, false)).is_some());
        assert!(after(&|| page.wheel(1, 1, 0, 40, 0)).is_none());
        assert!(after(&|| page.set_focus(false)).is_none());
        let input = after(&|| ()).unwrap();
        assert_eq!(lock(&page.0.menu).inputs, input);
        page.key(0x41, true, 0);
        assert_ne!(
            lock(&page.0.menu).inputs,
            input,
            "went on before it was drawn"
        );
    }

    #[test]
    fn a_menu_ends_with_its_document() {
        let mut gate = MenuGate::default();
        let open = |gate: &mut MenuGate| {
            gate.input(true);
            gate.open("frame".into()).unwrap()
        };
        let menu = open(&mut gate);
        assert!(!gate.new_document(false, "other"));
        assert!(gate.has_document(menu));
        assert!(gate.new_document(false, "frame"));
        assert!(!gate.has_document(menu));
        let old = open(&mut gate);
        assert!(
            gate.new_document(true, "main"),
            "its frame went with the page"
        );
        // The same frame can have another menu later: the old one stays dead.
        let new = open(&mut gate);
        assert!(gate.has_document(new) && !gate.has_document(old));
    }
}
