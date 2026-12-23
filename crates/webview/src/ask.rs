//! What Vim mode asks a page: whether a text field has the focus.
//!
//! A named exception to "no JavaScript-to-native bridge" (contract, Trust). The browser asks over
//! CEF's in-process DevTools protocol (no port is open) and `ask.js` answers from an isolated
//! world, which the page can neither see nor change. The answer is untrusted data all the same:
//! only yes or no comes out of [`parse`].

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use cef::*;
use serde_json::{Value, json};

use crate::page::{Msg, Page, Shared, lock};

const SCRIPT: &str = include_str!("ask.js");
/// The world's name, as DevTools shows it.
const WORLD: &str = "kivo";
/// Larger answers are dropped unread; none needs nearly as much.
const MAX_ANSWER: usize = 256 * 1024;
/// Questions a page may leave open (it hangs, or waits in the debugger); older ones are forgotten.
const MAX_OPEN: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Question {
    /// Does a text field have the focus?
    Focus,
    /// Take the focus away from it.
    LeaveField,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Focus { editing: bool },
    Left,
}

/// How far a question got: finding the main frame, its isolated world, the answer.
#[derive(Clone, Copy)]
enum Stage {
    Frame,
    World,
    Script,
}

struct Open {
    id: u64,
    question: Question,
    stage: Stage,
}

/// The questions of one page.
#[derive(Default)]
pub(crate) struct Asking {
    /// By the id of the DevTools call that is under way.
    open: BTreeMap<i32, Open>,
    /// Never starts again: a late result must not fit a newer call.
    last_call: i32,
    /// Keeps the observer registered while a question is open.
    observer: Option<Registration>,
}

impl Page {
    /// Asks the page's main frame; [`Msg::Answer`] with this `id` follows, unless the page does
    /// not answer.
    pub(crate) fn ask(&self, id: u64, question: Question) {
        let Some(host) = self.host() else { return };
        let mut asking = lock(&self.0.asking);
        if asking.observer.is_none() {
            let mut observer = PageAnswers::new(Arc::downgrade(&self.0));
            asking.observer = host.add_dev_tools_message_observer(Some(&mut observer));
        }
        let open = Open {
            id,
            question,
            stage: Stage::Frame,
        };
        let message = asking.call(open, "Page.getFrameTree", json!({}));
        drop(asking);
        host.send_dev_tools_message(Some(&message));
    }

    /// A question ended: removes the observer if it was the last one. Not done in the observer's
    /// own callback.
    pub(crate) fn answered(&self) {
        let mut asking = lock(&self.0.asking);
        let old = if asking.open.is_empty() {
            asking.observer.take()
        } else {
            None
        };
        // The lock goes first.
        drop(asking);
        drop(old);
    }

    /// Vim mode is off, or the browser is gone: forgets the questions and removes the observer.
    pub(crate) fn stop_asking(&self) {
        lock(&self.0.asking).open.clear();
        self.answered();
    }
}

impl Asking {
    /// Remembers `open` under a new call id and returns the message to send.
    fn call(&mut self, open: Open, method: &str, params: Value) -> Vec<u8> {
        self.last_call = self.last_call.wrapping_add(1).max(1);
        self.open.insert(self.last_call, open);
        while self.open.len() > MAX_OPEN {
            self.open.pop_first();
        }
        json!({ "id": self.last_call, "method": method, "params": params })
            .to_string()
            .into_bytes()
    }

    /// The result of DevTools call `call`: the next message to send, or the answer.
    fn result(&mut self, call: i32, result: Option<&[u8]>) -> Option<Result<Vec<u8>, Msg>> {
        // Every way out forgets the question; the asker has its own time limit.
        let mut open = self.open.remove(&call)?;
        let result = result?;
        match open.stage {
            Stage::Frame => {
                let tree: Value = serde_json::from_slice(result).ok()?;
                let frame = tree.pointer("/frameTree/frame/id")?.as_str()?;
                let params = json!({ "frameId": frame, "worldName": WORLD });
                open.stage = Stage::World;
                Some(Ok(self.call(open, "Page.createIsolatedWorld", params)))
            }
            Stage::World => {
                let world: Value = serde_json::from_slice(result).ok()?;
                let context = world.get("executionContextId")?.as_i64()?;
                let params = json!({
                    "expression": expression(open.question),
                    "contextId": context,
                    "returnByValue": true,
                });
                open.stage = Stage::Script;
                Some(Ok(self.call(open, "Runtime.evaluate", params)))
            }
            Stage::Script => {
                let answer = parse(open.question, result)?;
                Some(Err(Msg::Answer {
                    id: open.id,
                    answer,
                }))
            }
        }
    }
}

fn expression(question: Question) -> String {
    let what = match question {
        Question::Focus => "focus",
        Question::LeaveField => "leave",
    };
    format!("({SCRIPT})(\"{what}\")")
}

/// Reads the result of `Runtime.evaluate`; `None` for anything unexpected.
fn parse(question: Question, json: &[u8]) -> Option<Answer> {
    if json.len() > MAX_ANSWER {
        return None;
    }
    let result: Value = serde_json::from_slice(json).ok()?;
    let value = result.pointer("/result/value")?;
    match question {
        Question::Focus => {
            let editing = value.get("editing")?.as_bool()?;
            Some(Answer::Focus { editing })
        }
        Question::LeaveField => value.is_object().then_some(Answer::Left),
    }
}

wrap_dev_tools_message_observer! {
    struct PageAnswers {
        // Weak: the page's `Shared` holds the registration of this observer.
        shared: Weak<Shared>,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(
            &self,
            browser: Option<&mut Browser>,
            message_id: i32,
            success: i32,
            result: Option<&[u8]>,
        ) {
            let Some(shared) = self.shared.upgrade() else {
                return;
            };
            let result = result.filter(|_| success == 1);
            // The lock is released before CEF is called again.
            let next = lock(&shared.asking).result(message_id, result);
            match next {
                Some(Ok(message)) => {
                    if let Some(host) = browser.and_then(|b| b.host()) {
                        host.send_dev_tools_message(Some(&message));
                    }
                }
                Some(Err(answer)) => shared.send_msg(answer),
                None => shared.send_msg(Msg::NoAnswer),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evaluated(value: Value) -> Vec<u8> {
        json!({ "result": { "type": "object", "value": value } })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn broken_or_oversized_answers_are_dropped() {
        let focus = |json: &[u8]| parse(Question::Focus, json);
        assert_eq!(
            focus(&evaluated(json!({ "editing": true }))),
            Some(Answer::Focus { editing: true })
        );
        assert_eq!(focus(b"{\"result\":"), None);
        assert_eq!(focus(b"[]"), None);
        assert_eq!(focus(&evaluated(json!({ "editing": "yes" }))), None);
        assert_eq!(focus(&evaluated(json!({}))), None);
        assert_eq!(parse(Question::LeaveField, &evaluated(json!(null))), None);
        let long = "x".repeat(MAX_ANSWER);
        let big = json!({ "editing": true, "more": long });
        assert_eq!(focus(&evaluated(big)), None);
    }

    #[test]
    fn a_question_takes_three_calls_and_unknown_results_are_ignored() {
        let mut asking = Asking::default();
        let open = Open {
            id: 7,
            question: Question::Focus,
            stage: Stage::Frame,
        };
        let sent = |bytes: Vec<u8>| -> Value { serde_json::from_slice(&bytes).unwrap() };
        let first = sent(asking.call(open, "Page.getFrameTree", json!({})));
        assert_eq!(first["id"], 1);
        assert!(asking.result(99, Some(b"{}")).is_none());

        let tree = br#"{"frameTree":{"frame":{"id":"F\"1","url":"https://a.example"}}}"#;
        let Some(Ok(second)) = asking.result(1, Some(tree)) else {
            panic!("no second call")
        };
        let second = sent(second);
        assert_eq!(second["method"], "Page.createIsolatedWorld");
        assert_eq!(second["params"]["frameId"], "F\"1");

        let Some(Ok(third)) = asking.result(2, Some(br#"{"executionContextId":5}"#)) else {
            panic!("no third call")
        };
        let third = sent(third);
        assert_eq!(third["method"], "Runtime.evaluate");
        assert_eq!(third["params"]["contextId"], 5);

        let answer = evaluated(json!({ "editing": false }));
        let Some(Err(Msg::Answer { id, answer })) = asking.result(3, Some(&answer)) else {
            panic!("no answer")
        };
        assert_eq!((id, answer), (7, Answer::Focus { editing: false }));
        assert!(asking.open.is_empty());
    }

    #[test]
    fn a_failed_call_ends_the_question_and_old_ones_are_forgotten() {
        let mut asking = Asking::default();
        for id in 0..100 {
            let open = Open {
                id,
                question: Question::Focus,
                stage: Stage::Frame,
            };
            asking.call(open, "Page.getFrameTree", json!({}));
        }
        assert_eq!(asking.open.len(), MAX_OPEN);
        assert!(asking.result(1, Some(b"{}")).is_none());
        assert!(asking.result(100, None).is_none());
        assert_eq!(asking.open.len(), MAX_OPEN - 1);
    }
}
