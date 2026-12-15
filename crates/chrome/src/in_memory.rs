//! Runs the chrome against an in-memory `State` (demo and tests): every command is applied
//! with `State::apply` and the new state goes straight back to the chrome. The real app does
//! the same and additionally executes each `Effect` on the webviews.

use std::cell::RefCell;
use std::rc::Rc;

use browser_model::{Command, State};
use gpui::{App, Entity, Subscription};

use crate::Chrome;

/// Applies the chrome's commands to `state`; errors become toasts.
pub fn connect(chrome: &Entity<Chrome>, state: Rc<RefCell<State>>, cx: &mut App) -> Subscription {
    cx.subscribe(chrome, move |chrome, command: &Command, cx| {
        let result = state.borrow_mut().apply(command.clone());
        match result {
            Ok(_) => {
                let new = state.borrow().clone();
                chrome.update(cx, |chrome, cx| {
                    if chrome.state() != &new {
                        chrome.set_state(new, cx)
                    }
                });
            }
            Err(error) => chrome.update(cx, |chrome, cx| chrome.show_error(error.to_string(), cx)),
        }
    })
}
