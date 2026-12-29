//! What the browser asks a page: for Vim mode whether a text field has the focus and where its links
//! are, for reader mode whether it has an article, and for its text (`article.js`).
//!
//! A named exception to "no JavaScript-to-native bridge" (contract, Trust). The browser asks over
//! CEF's in-process DevTools protocol (no port is open) and `ask.js` answers from an isolated
//! world, which the page can neither see nor change. The answer is untrusted data all the same:
//! only yes or no, places inside the view and the text of an [`Article`] come out of [`parse`].

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use cef::*;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::page::{Msg, Page, Shared, lock};
use crate::reader::Article;

const SCRIPT: &str = include_str!("ask.js");
const ARTICLE_SCRIPT: &str = include_str!("article.js");
/// The world's name, as DevTools shows it.
const WORLD: &str = "suvo";
/// Larger answers are dropped unread; none needs nearly as much.
const MAX_ANSWER: usize = 256 * 1024;
/// The same for the text of an article, which `article.js` cuts at 250,000 characters.
const MAX_ARTICLE: usize = 4 * 1024 * 1024;
const MAX_TARGETS: usize = 1000;
/// Questions a page may leave open (it hangs, or waits in the debugger); older ones are forgotten.
const MAX_OPEN: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Question {
    /// Does a text field have the focus?
    Focus,
    /// Take the focus away from it.
    LeaveField,
    /// Where are the links, buttons and fields that a click reaches?
    Hints,
    /// Where is the target with this number of the last [`Question::Hints`] now?
    Where(u32),
    /// Does the page look like an article?
    Readable,
    /// Its text.
    Article,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Answer {
    Focus {
        editing: bool,
    },
    Left,
    Hints(Vec<Target>),
    /// `None`: it is gone, hidden, covered or something else by now.
    Where(Option<Target>),
    Readable(bool),
    /// `None`: there is none.
    Article(Option<Article>),
}

/// Something to click, in view pixels: where to click, and the corner for its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Target {
    pub x: i32,
    pub y: i32,
    pub left: i32,
    pub top: i32,
    pub link: bool,
}

impl Target {
    /// From the page's CSS pixels to view pixels; `zoom` is the factor of the page zoom.
    fn zoomed(self, zoom: f64) -> Self {
        let px = |css: i32| (f64::from(css) * zoom) as i32;
        Self {
            x: px(self.x),
            y: px(self.y),
            left: px(self.left),
            top: px(self.top),
            link: self.link,
        }
    }

    fn is_inside(&self, view: (i32, i32)) -> bool {
        let inside = |x, y| (0..view.0).contains(&x) && (0..view.1).contains(&y);
        inside(self.x, self.y) && inside(self.left, self.top)
    }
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
    fn result(
        &mut self,
        call: i32,
        result: Option<&[u8]>,
        view: (i32, i32),
        zoom: f64,
    ) -> Option<Result<Vec<u8>, Msg>> {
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
                let answer = parse(open.question, result, view, zoom)?;
                Some(Err(Msg::Answer {
                    id: open.id,
                    answer,
                }))
            }
        }
    }
}

fn expression(question: Question) -> String {
    let (what, number) = match question {
        Question::Focus => ("focus", 0),
        Question::LeaveField => ("leave", 0),
        Question::Hints => ("hints", 0),
        Question::Where(number) => ("where", number),
        Question::Readable => return format!("({ARTICLE_SCRIPT})(\"readable\")"),
        Question::Article => return format!("({ARTICLE_SCRIPT})(\"article\")"),
    };
    format!("({SCRIPT})(\"{what}\", {number})")
}

/// Reads the result of `Runtime.evaluate`; `None` for anything unexpected. Targets outside the `view`
/// are dropped.
fn parse(question: Question, json: &[u8], view: (i32, i32), zoom: f64) -> Option<Answer> {
    let most = match question {
        Question::Article => MAX_ARTICLE,
        _ => MAX_ANSWER,
    };
    if json.len() > most {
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
        Question::Hints => {
            // The numbers must stay those of the page, so one bad target drops the answer.
            let targets: Vec<Target> = value.get("targets")?.as_array().and_then(|targets| {
                let targets = targets.iter().take(MAX_TARGETS);
                targets
                    .map(|t| Some(Target::deserialize(t).ok()?.zoomed(zoom)))
                    .collect()
            })?;
            let inside = targets.iter().all(|t| t.is_inside(view));
            inside.then_some(Answer::Hints(targets))
        }
        Question::Where(_) => {
            let target = Option::<Target>::deserialize(value.get("target")?).ok()?;
            Some(Answer::Where(
                target.map(|t| t.zoomed(zoom)).filter(|t| t.is_inside(view)),
            ))
        }
        Question::Readable => Some(Answer::Readable(value.get("readable")?.as_bool()?)),
        Question::Article => Some(Answer::Article(match value.get("article")? {
            Value::Null => None,
            article => Some(Article::parse(article)?),
        })),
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
            let view = shared.view_size();
            let host = browser.and_then(|b| b.host());
            // Chromium's zoom levels are powers of 1.2. CEF knows the level on this thread only.
            let zoom = host.as_ref().map_or(1.0, |h| 1.2f64.powf(h.zoom_level()));
            // The lock is released before CEF is called again.
            let next = lock(&shared.asking).result(message_id, result, view, zoom);
            match next {
                Some(Ok(message)) => {
                    if let Some(host) = host {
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

    const VIEW: (i32, i32) = (800, 600);

    fn evaluated(value: Value) -> Vec<u8> {
        json!({ "result": { "type": "object", "value": value } })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn targets_on_a_zoomed_page_are_where_they_show() {
        let target = json!({ "x": 700, "y": 100, "left": 690, "top": 90, "link": true });
        let at = |zoom| {
            let json = evaluated(json!({ "target": target }));
            match parse(Question::Where(0), &json, VIEW, zoom) {
                Some(Answer::Where(target)) => target.map(|t| (t.x, t.y, t.left, t.top)),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(at(1.0), Some((700, 100, 690, 90)));
        assert_eq!(at(0.5), Some((350, 50, 345, 45)));
        assert_eq!(at(1.5), None, "outside the view");
    }

    #[test]
    fn broken_or_oversized_answers_are_dropped() {
        let focus = |json: &[u8]| parse(Question::Focus, json, VIEW, 1.0);
        assert_eq!(
            focus(&evaluated(json!({ "editing": true }))),
            Some(Answer::Focus { editing: true })
        );
        assert_eq!(focus(b"{\"result\":"), None);
        assert_eq!(focus(b"[]"), None);
        assert_eq!(focus(&evaluated(json!({ "editing": "yes" }))), None);
        assert_eq!(focus(&evaluated(json!({}))), None);
        assert_eq!(
            parse(Question::LeaveField, &evaluated(json!(null)), VIEW, 1.0),
            None
        );
        let long = "x".repeat(MAX_ANSWER);
        let big = json!({ "editing": true, "more": long });
        assert_eq!(focus(&evaluated(big)), None);
    }

    #[test]
    fn an_article_is_text_or_nothing() {
        let ask = |question, value: Value| parse(question, &evaluated(value), VIEW, 1.0);
        let readable = json!({ "readable": true });
        assert_eq!(
            ask(Question::Readable, readable),
            Some(Answer::Readable(true))
        );
        assert_eq!(ask(Question::Readable, json!({ "readable": 1 })), None);
        let none = json!({ "article": null });
        assert_eq!(ask(Question::Article, none), Some(Answer::Article(None)));
        let article = |text: &str| {
            json!({ "article": { "title": "t", "byline": "", "lang": "en", "rtl": false, "cut": false,
                "body": [["p", {}, text]] } })
        };
        let long = "x".repeat(MAX_ANSWER);
        let got = ask(Question::Article, article(&long));
        assert!(
            matches!(got, Some(Answer::Article(Some(_)))),
            "longer than other answers"
        );
        assert_eq!(
            ask(Question::Article, article(&"x".repeat(MAX_ARTICLE))),
            None
        );
        assert_eq!(
            ask(Question::Article, json!({ "article": { "title": "t" } })),
            None
        );
    }

    #[test]
    fn targets_are_limited_and_only_inside_the_view() {
        let target =
            |x: i32| json!({ "x": x, "y": 9, "left": 1, "top": 2, "link": true, "text": "Pay" });
        let hints = |targets: Value| {
            parse(
                Question::Hints,
                &evaluated(json!({ "targets": targets })),
                VIEW,
                1.0,
            )
        };
        let good = Target {
            x: 7,
            y: 9,
            left: 1,
            top: 2,
            link: true,
        };
        // Other fields, such as text of the page, are not read.
        assert_eq!(hints(json!([target(7)])), Some(Answer::Hints(vec![good])));
        assert_eq!(hints(json!([])), Some(Answer::Hints(vec![])));
        assert_eq!(hints(json!([target(7), target(800)])), None);
        assert_eq!(hints(json!([target(-1)])), None);
        assert_eq!(hints(json!([target(7), "x"])), None);
        assert_eq!(hints(json!("x")), None);
        let Some(Answer::Hints(many)) = hints(json!(vec![target(7); 1500])) else {
            panic!("no answer")
        };
        assert_eq!(many.len(), MAX_TARGETS);

        let place = |target: Value| {
            parse(
                Question::Where(3),
                &evaluated(json!({ "target": target })),
                VIEW,
                1.0,
            )
        };
        assert_eq!(place(target(7)), Some(Answer::Where(Some(good))));
        assert_eq!(place(target(800)), Some(Answer::Where(None)));
        assert_eq!(place(json!(null)), Some(Answer::Where(None)));
        assert_eq!(place(json!(5)), None);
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
        assert!(asking.result(99, Some(b"{}"), VIEW, 1.0).is_none());

        let tree = br#"{"frameTree":{"frame":{"id":"F\"1","url":"https://a.example"}}}"#;
        let Some(Ok(second)) = asking.result(1, Some(tree), VIEW, 1.0) else {
            panic!("no second call")
        };
        let second = sent(second);
        assert_eq!(second["method"], "Page.createIsolatedWorld");
        assert_eq!(second["params"]["frameId"], "F\"1");

        let Some(Ok(third)) = asking.result(2, Some(br#"{"executionContextId":5}"#), VIEW, 1.0)
        else {
            panic!("no third call")
        };
        let third = sent(third);
        assert_eq!(third["method"], "Runtime.evaluate");
        assert_eq!(third["params"]["contextId"], 5);

        let answer = evaluated(json!({ "editing": false }));
        let Some(Err(Msg::Answer { id, answer })) = asking.result(3, Some(&answer), VIEW, 1.0)
        else {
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
        assert!(asking.result(1, Some(b"{}"), VIEW, 1.0).is_none());
        assert!(asking.result(100, None, VIEW, 1.0).is_none());
        assert_eq!(asking.open.len(), MAX_OPEN - 1);
    }
}
