//! Vim mode without window or CEF: which keys run a command, which go to the page, and when to ask
//! the page whether a text field has the focus.
//!
//! The rule behind all of it: when in doubt, the key goes to the page. Text typed into a form never
//! runs a command, and nothing a page does ends Insert while the user types.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui::{Keystroke, Modifiers};

/// How long no key must have come before a new document ends Insert.
const QUIET: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VimMode {
    /// Keys run commands.
    Normal,
    /// Every key goes to the page.
    Insert,
}

/// What a key of normal mode does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VimAction {
    /// One step: `x` right, `y` down.
    Scroll {
        x: i8,
        y: i8,
    },
    /// Half a page, down if positive.
    HalfPage(i8),
    Top,
    Bottom,
    /// Labels on everything clickable; `new_tab` opens a link in a new tab.
    Hints {
        new_tab: bool,
    },
    Find,
    FindNext {
        forward: bool,
    },
    /// The tab this many places further.
    Tab(i8),
    Back,
    Forward,
    Reload,
    CloseTab,
    ReopenTab,
    CopyUrl,
    NewTab,
    CommandBar,
    Help,
}

impl VimAction {
    /// Whether the keys typed after it still mean the same page and focus.
    fn stays(self) -> bool {
        matches!(
            self,
            Self::Scroll { .. }
                | Self::HalfPage(_)
                | Self::Top
                | Self::Bottom
                | Self::FindNext { .. }
        )
    }
}

/// What the webview has to do, in this order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    /// Ask the page whether a text field has the focus; answer with [`Vim::answer`], or with
    /// [`Vim::timeout`] if the page does not.
    Ask(u64),
    /// Send the key to the page.
    ToPage(Keystroke),
    /// Take the focus out of the page's text field.
    LeaveField,
    Do(VimAction),
    /// Typed after `f`: for the link hints.
    ToHints(Keystroke),
    /// The mode changed.
    Mode(VimMode),
}

/// Whether the key press types its character, instead of being a shortcut.
pub(crate) fn types_text(key: &Keystroke) -> bool {
    key.key_char.is_some() && key.modifiers.is_subset_of(&Modifiers::shift())
}

/// What one key means in normal mode; `None` from [`meaning`] sends it to the page.
enum Meaning {
    Action(VimAction),
    /// Counts only when the same key comes twice.
    Twice(VimAction),
    Insert,
    Escape,
}

fn meaning(key: &Keystroke) -> Option<Meaning> {
    use VimAction::*;
    let m = &key.modifiers;
    if m.control || m.alt || m.platform {
        return None;
    }
    if key.key == "escape" {
        return Some(Meaning::Escape);
    }
    let typed = match &key.key_char {
        Some(char) => char.clone(),
        None if m.shift && key.key.chars().count() == 1 => key.key.to_uppercase(),
        None => key.key.clone(),
    };
    let action = match typed.as_str() {
        "j" => Scroll { x: 0, y: 1 },
        "k" => Scroll { x: 0, y: -1 },
        "h" => Scroll { x: -1, y: 0 },
        "l" => Scroll { x: 1, y: 0 },
        "d" => HalfPage(1),
        "u" => HalfPage(-1),
        "g" => return Some(Meaning::Twice(Top)),
        "G" => Bottom,
        "f" => Hints { new_tab: false },
        "F" => Hints { new_tab: true },
        "/" => Find,
        "n" => FindNext { forward: true },
        "N" => FindNext { forward: false },
        "J" => Tab(-1),
        "K" => Tab(1),
        "H" => Back,
        "L" => Forward,
        "r" => Reload,
        "x" => CloseTab,
        "t" => NewTab,
        "X" => ReopenTab,
        "y" => return Some(Meaning::Twice(CopyUrl)),
        "o" | ":" => CommandBar,
        "i" => return Some(Meaning::Insert),
        "?" => Help,
        _ => return None,
    };
    Some(Meaning::Action(action))
}

/// `steps` for a page that lost the focus after `f` (a dialog or the command bar opened): labels
/// would appear under what has it now. The keys typed for them are dropped too.
pub(crate) fn without_hints(mut steps: Vec<Step>) -> Vec<Step> {
    steps.retain(|step| !matches!(step, Step::Do(VimAction::Hints { .. }) | Step::ToHints(_)));
    steps
}

/// The state of one tab's Vim mode.
#[derive(Default)]
pub(crate) struct Vim {
    insert: bool,
    /// Insert was started with `i`: only Esc or a new document ends it.
    by_key: bool,
    /// Keys not decided yet, oldest first. Without a question pending, only a first key such as
    /// the `g` of `gg`.
    queue: VecDeque<Keystroke>,
    /// The question whose answer decides about the queue.
    asked: Option<u64>,
    last_id: u64,
    /// The last keys went to the page without an answer: they may be text for a field.
    guessed: bool,
    last_key: Option<Instant>,
    /// A new document came while the user typed: Insert ends after [`QUIET`].
    ends_when_quiet: bool,
}

impl Vim {
    #[cfg(test)]
    fn mode(&self) -> VimMode {
        if self.insert {
            VimMode::Insert
        } else {
            VimMode::Normal
        }
    }

    /// The user pressed a key that is neither reserved nor the Escape that leaves fullscreen.
    pub(crate) fn key(&mut self, key: Keystroke, now: Instant) -> Vec<Step> {
        let mut steps = Vec::new();
        // The timer may come late.
        if self.is_over(now) {
            steps.push(self.end_insert());
        }
        self.last_key = Some(now);
        self.take(key, &mut steps);
        steps
    }

    /// The page's answer to question `id`.
    pub(crate) fn answer(&mut self, id: u64, editing: bool) -> Vec<Step> {
        if self.asked != Some(id) {
            return Vec::new();
        }
        self.asked = None;
        self.guessed = false;
        let mut steps = Vec::new();
        if editing {
            steps.push(self.start_insert(false));
        } else {
            self.run(&mut steps);
        }
        // What is left was typed in Insert, or after the Escape that ended it.
        if self.insert {
            for key in std::mem::take(&mut self.queue) {
                self.take(key, &mut steps);
            }
        }
        steps
    }

    /// The page did not answer question `id` in time (a long script, the debugger).
    pub(crate) fn timeout(&mut self, id: u64) -> Vec<Step> {
        if self.asked != Some(id) {
            return Vec::new();
        }
        self.asked = None;
        self.guessed |= !self.queue.is_empty();
        self.flush()
    }

    /// The user clicked in the page.
    pub(crate) fn clicked(&mut self) -> Vec<Step> {
        if self.insert && self.by_key {
            return Vec::new();
        }
        let mut steps = Vec::new();
        if self.insert {
            steps.push(self.end_insert());
        }
        if self.asked.is_none() {
            // The first `g` of a `gg` that did not come.
            self.queue.clear();
        }
        // An answer from before the click no longer counts.
        steps.push(self.ask());
        steps
    }

    /// Loading ended: the page may have focused a field.
    pub(crate) fn loaded(&mut self) -> Vec<Step> {
        if self.insert || self.asked.is_some() {
            return Vec::new();
        }
        vec![self.ask()]
    }

    /// The main frame has a new document.
    pub(crate) fn new_document(&mut self, now: Instant) -> Vec<Step> {
        if self.insert {
            self.ends_when_quiet = true;
            return if self.is_over(now) {
                vec![self.end_insert()]
            } else {
                Vec::new()
            };
        }
        if self.asked.take().is_none() {
            // The first `g` of a `gg` that did not come.
            self.queue.clear();
        }
        let recent = self
            .last_key
            .is_some_and(|last| now.duration_since(last) < QUIET);
        if self.queue.is_empty() && !(self.guessed && recent) {
            return Vec::new();
        }
        // The user is typing, perhaps into a field of the old one: the rest follows it to the page.
        let mut steps = self.flush();
        steps.push(self.start_insert(false));
        self.ends_when_quiet = true;
        steps
    }

    /// Text of an input method reached the page, which reports no keys for it.
    pub(crate) fn text(&mut self, now: Instant) -> Vec<Step> {
        self.last_key = Some(now);
        self.guessed |= !self.insert;
        if self.queue.is_empty() {
            return Vec::new();
        }
        self.asked = None;
        self.flush()
    }

    /// Text for a field was typed, but the click into the field did not come: the rest of the text is
    /// no command either. Insert ends as in [`Vim::new_document`].
    pub(crate) fn lost_click(&mut self, now: Instant) -> Vec<Step> {
        self.last_key = Some(now);
        if self.insert {
            return Vec::new();
        }
        self.asked = None;
        let mut steps = self.flush();
        steps.push(self.start_insert(false));
        self.ends_when_quiet = true;
        steps
    }

    /// The waiting keys go to the page.
    fn flush(&mut self) -> Vec<Step> {
        self.queue.drain(..).map(Step::ToPage).collect()
    }

    /// Time passed since [`Vim::new_document`] (the webview calls this after [`QUIET`]).
    pub(crate) fn quiet(&mut self, now: Instant) -> Vec<Step> {
        if !self.is_over(now) {
            return Vec::new();
        }
        vec![self.end_insert(), self.ask()]
    }

    /// How long until [`Vim::quiet`] has to be called, if Insert outlived its document.
    pub(crate) fn ends_after(&self) -> Option<Duration> {
        (self.insert && self.ends_when_quiet).then_some(QUIET)
    }

    /// Whether Insert outlived its document and the user stopped typing.
    fn is_over(&self, now: Instant) -> bool {
        self.insert
            && self.ends_when_quiet
            && self
                .last_key
                .is_none_or(|last| now.duration_since(last) >= QUIET)
    }

    fn start_insert(&mut self, by_key: bool) -> Step {
        self.insert = true;
        self.by_key = by_key;
        self.ends_when_quiet = false;
        Step::Mode(VimMode::Insert)
    }

    fn end_insert(&mut self) -> Step {
        self.insert = false;
        self.guessed = false;
        Step::Mode(VimMode::Normal)
    }

    fn ask(&mut self) -> Step {
        self.last_id += 1;
        self.asked = Some(self.last_id);
        Step::Ask(self.last_id)
    }

    fn take(&mut self, key: Keystroke, steps: &mut Vec<Step>) {
        let meaning = meaning(&key);
        // A letter without a command may be the first one of a text: a script can focus a field.
        let ask = meaning.is_some() || types_text(&key);
        if self.insert {
            if matches!(meaning, Some(Meaning::Escape)) {
                steps.extend([Step::LeaveField, self.end_insert()]);
            } else {
                steps.push(Step::ToPage(key));
            }
            return;
        }
        self.queue.push_back(key);
        if self.asked.is_some() {
            return;
        }
        if ask {
            steps.push(self.ask());
        } else {
            steps.extend(self.flush());
        }
    }

    /// No field has the focus: runs the queue until a key ends it or starts Insert.
    fn run(&mut self, steps: &mut Vec<Step>) {
        while let Some(key) = self.queue.pop_front() {
            let mut to_page = vec![key.clone()];
            let action = match meaning(&key) {
                Some(Meaning::Insert) => {
                    steps.push(self.start_insert(true));
                    return;
                }
                Some(Meaning::Action(action)) => Some(action),
                Some(Meaning::Twice(action)) => match self.queue.pop_front() {
                    None => {
                        self.queue.push_front(key);
                        return;
                    }
                    Some(second) if second.key == key.key && second.modifiers == key.modifiers => {
                        Some(action)
                    }
                    Some(second) => {
                        to_page.push(second);
                        None
                    }
                },
                Some(Meaning::Escape) | None => None,
            };
            let Some(action) = action else {
                steps.extend(to_page.into_iter().map(Step::ToPage));
                // The page may have moved the focus on this key: the answer is used up.
                if !self.queue.is_empty() {
                    steps.push(self.ask());
                    return;
                }
                continue;
            };
            steps.push(Step::Do(action));
            if let VimAction::Hints { .. } = action {
                steps.extend(self.queue.drain(..).map(Step::ToHints));
            }
            if !action.stays() {
                self.queue.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Step::*;
    use super::VimAction as A;
    use super::*;

    /// A key press that types `c`, as GPUI reports it.
    fn typed(c: char) -> Keystroke {
        let mut key = Keystroke {
            key: c.to_lowercase().to_string(),
            ..Default::default()
        };
        key.modifiers.shift = c.is_uppercase();
        key.key_char = Some(c.to_string());
        key
    }

    fn esc() -> Keystroke {
        Keystroke::parse("escape").unwrap()
    }

    fn named(name: &str) -> Keystroke {
        Keystroke {
            key: name.into(),
            ..Default::default()
        }
    }

    fn to_page(text: &str) -> Vec<Step> {
        text.chars().map(|c| ToPage(typed(c))).collect()
    }

    struct Driver {
        vim: Vim,
        now: Instant,
    }

    impl Driver {
        fn new() -> Self {
            let (vim, now) = (Vim::default(), Instant::now());
            Self { vim, now }
        }

        /// In Insert because a field has the focus.
        fn in_field() -> Self {
            let mut d = Self::new();
            let id = asked(&d.vim.clicked());
            assert_eq!(d.vim.answer(id, true), [Mode(VimMode::Insert)]);
            d
        }

        fn wait(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
        }

        fn press(&mut self, key: Keystroke) -> Vec<Step> {
            self.vim.key(key, self.now)
        }

        fn type_text(&mut self, text: &str) -> Vec<Step> {
            text.chars().flat_map(|c| self.press(typed(c))).collect()
        }

        /// Types `text` in a page without a focused field that answers at once.
        fn command(&mut self, text: &str) -> Vec<Step> {
            let mut done = Vec::new();
            for c in text.chars() {
                for step in self.press(typed(c)) {
                    match step {
                        Ask(id) => done.extend(self.vim.answer(id, false)),
                        step => done.push(step),
                    }
                }
            }
            done
        }
    }

    /// The id of the only question in `steps`.
    fn asked(steps: &[Step]) -> u64 {
        let ids: Vec<u64> = steps
            .iter()
            .filter_map(|s| match s {
                Ask(id) => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(ids.len(), 1, "{steps:?}");
        ids[0]
    }

    #[test]
    fn every_key_of_the_table_maps_to_its_action() {
        for (keys, action) in [
            ("j", A::Scroll { x: 0, y: 1 }),
            ("k", A::Scroll { x: 0, y: -1 }),
            ("h", A::Scroll { x: -1, y: 0 }),
            ("l", A::Scroll { x: 1, y: 0 }),
            ("d", A::HalfPage(1)),
            ("u", A::HalfPage(-1)),
            ("gg", A::Top),
            ("G", A::Bottom),
            ("f", A::Hints { new_tab: false }),
            ("F", A::Hints { new_tab: true }),
            ("/", A::Find),
            ("n", A::FindNext { forward: true }),
            ("N", A::FindNext { forward: false }),
            ("J", A::Tab(-1)),
            ("K", A::Tab(1)),
            ("H", A::Back),
            ("L", A::Forward),
            ("r", A::Reload),
            ("x", A::CloseTab),
            ("t", A::NewTab),
            ("X", A::ReopenTab),
            ("yy", A::CopyUrl),
            ("o", A::CommandBar),
            (":", A::CommandBar),
            ("?", A::Help),
        ] {
            assert_eq!(Driver::new().command(keys), [Do(action)], "{keys}");
        }
        let mut d = Driver::new();
        assert_eq!(d.command("i"), [Mode(VimMode::Insert)]);
        assert_eq!(d.vim.mode(), VimMode::Insert);
    }

    #[test]
    fn keys_match_the_typed_character_not_the_key_position() {
        // "?" on a German keyboard is Shift+ß, "/" is Shift+7.
        for (key, char, action) in [("ß", "?", A::Help), ("7", "/", A::Find)] {
            let mut d = Driver::new();
            let mut press = typed('a');
            press.key = key.into();
            press.modifiers.shift = true;
            press.key_char = Some(char.into());
            let id = asked(&d.press(press));
            assert_eq!(d.vim.answer(id, false), [Do(action)], "{char}");
        }
        // Without a reported character the key counts, with Shift as the capital letter.
        let mut d = Driver::new();
        let id = asked(&d.press(Keystroke::parse("shift-g").unwrap()));
        assert_eq!(d.vim.answer(id, false), [Do(A::Bottom)]);
    }

    #[test]
    fn gg_and_yy_need_both_keys() {
        let mut d = Driver::new();
        assert_eq!(d.command("g"), []);
        assert_eq!(d.command("x"), to_page("gx"), "neither closes the tab");
        assert_eq!(d.command("yg"), to_page("yg"));
        assert_eq!(d.command("gg"), [Do(A::Top)], "nothing is left over");
        // A key outside the table ends it too, without a question.
        assert_eq!(d.command("g"), []);
        assert_eq!(
            d.press(named("down")),
            [ToPage(typed('g')), ToPage(named("down"))]
        );
        // The field got the focus between the two keys.
        assert_eq!(d.command("y"), []);
        let id = asked(&d.type_text("y"));
        let mut typed_there = vec![Mode(VimMode::Insert)];
        typed_there.extend(to_page("yy"));
        assert_eq!(d.vim.answer(id, true), typed_there);
    }

    #[test]
    fn other_keys_go_to_the_page_at_once() {
        let mut d = Driver::new();
        for name in ["ctrl-j", "alt-x", "cmd-r", "tab", "enter", "down", "f5"] {
            let key = Keystroke::parse(name).unwrap();
            assert_eq!(d.press(key.clone()), [ToPage(key)], "{name}");
        }
        // Behind the queue while keys wait.
        let id = asked(&d.type_text("j"));
        assert_eq!(d.press(named("tab")), []);
        let done = [Do(A::Scroll { x: 0, y: 1 }), ToPage(named("tab"))];
        assert_eq!(d.vim.answer(id, false), done);
    }

    #[test]
    fn a_letter_without_a_command_starts_insert_in_a_field() {
        // A script focused the field; nothing told us so far.
        let mut d = Driver::new();
        assert_eq!(d.command("e5"), to_page("e5"), "no field: no change");
        let id = asked(&d.type_text("b"));
        let steps = [Mode(VimMode::Insert), ToPage(typed('b'))];
        assert_eq!(d.vim.answer(id, true), steps);
        assert_eq!(d.type_text("ox"), to_page("ox"));
    }

    #[test]
    fn after_a_key_for_the_page_the_focus_is_asked_again() {
        // The page may focus its search field on `s`, and Tab may reach one.
        for key in [typed('s'), named("tab")] {
            let mut d = Driver::new();
            let id = asked(&d.type_text("j"));
            assert_eq!(d.press(key.clone()), []);
            assert_eq!(d.type_text("xj"), []);
            let steps = d.vim.answer(id, false);
            let again = asked(&steps);
            let scroll = Do(A::Scroll { x: 0, y: 1 });
            assert_eq!(steps, [scroll, ToPage(key), Ask(again)]);
            let mut typed_there = vec![Mode(VimMode::Insert)];
            typed_there.extend(to_page("xj"));
            assert_eq!(d.vim.answer(again, true), typed_there);
        }
    }

    #[test]
    fn text_of_an_input_method_keeps_its_place_and_counts_as_typing() {
        let mut d = Driver::new();
        let id = asked(&d.type_text("x"));
        assert_eq!(d.vim.text(d.now), to_page("x"));
        assert_eq!(d.vim.answer(id, false), []);
        let mut d = Driver::in_field();
        d.wait(5000);
        assert_eq!(d.vim.text(d.now), []);
        assert_eq!(d.vim.new_document(d.now), [], "still typing");
        // Nobody knows whether the first letter of a word, "ê" perhaps, went into a field.
        let mut d = Driver::new();
        assert_eq!(d.vim.text(d.now), []);
        assert_eq!(d.vim.new_document(d.now), [Mode(VimMode::Insert)]);
    }

    #[test]
    fn insert_that_the_user_left_does_not_come_back_with_the_next_document() {
        let mut d = Driver::new();
        let id = asked(&d.type_text("a"));
        d.vim.timeout(id);
        assert_eq!(d.vim.new_document(d.now), [Mode(VimMode::Insert)]);
        d.press(named("escape"));
        assert_eq!(d.vim.mode(), VimMode::Normal);
        assert_eq!(d.vim.new_document(d.now), []);
    }

    #[test]
    fn escape_goes_to_the_page_in_normal_mode() {
        let mut d = Driver::new();
        let id = asked(&d.press(esc()));
        assert_eq!(d.vim.answer(id, false), [ToPage(esc())]);
        assert_eq!(d.vim.mode(), VimMode::Normal);
    }

    #[test]
    fn a_queued_escape_leaves_the_field() {
        let mut d = Driver::new();
        let id = asked(&d.type_text("x"));
        assert_eq!(d.press(esc()), []);
        assert_eq!(d.type_text("x"), []);
        let steps = d.vim.answer(id, true);
        let again = asked(&steps);
        assert_eq!(
            steps,
            [
                Mode(VimMode::Insert),
                ToPage(typed('x')),
                LeaveField,
                Mode(VimMode::Normal),
                Ask(again),
            ]
        );
        // The key after it is a command again, once the page confirms.
        assert_eq!(d.vim.answer(again, false), [Do(A::CloseTab)]);
    }

    #[test]
    fn insert_sends_every_key_to_the_page_until_escape() {
        let mut d = Driver::in_field();
        assert_eq!(d.type_text("xjr"), to_page("xjr"));
        assert_eq!(d.press(esc()), [LeaveField, Mode(VimMode::Normal)]);
        assert_eq!(d.command("x"), [Do(A::CloseTab)]);
    }

    #[test]
    fn keys_after_i_are_typed() {
        let mut d = Driver::new();
        let id = asked(&d.type_text("ixj"));
        let mut steps = vec![Mode(VimMode::Insert)];
        steps.extend(to_page("xj"));
        assert_eq!(d.vim.answer(id, false), steps);
    }

    #[test]
    fn a_click_ends_insert_only_if_i_did_not_start_it() {
        let mut d = Driver::in_field();
        let steps = d.vim.clicked();
        let id = asked(&steps);
        assert_eq!(steps, [Mode(VimMode::Normal), Ask(id)]);
        assert_eq!(d.vim.answer(id, false), []);
        assert_eq!(d.vim.mode(), VimMode::Normal);

        d.command("i");
        assert_eq!(d.vim.clicked(), []);
        assert_eq!(d.vim.mode(), VimMode::Insert);
    }

    #[test]
    fn a_word_typed_right_after_a_click_reaches_the_page_whole() {
        let mut d = Driver::new();
        let id = asked(&d.vim.clicked());
        assert_eq!(d.type_text("xjr"), []);
        let mut steps = vec![Mode(VimMode::Insert)];
        steps.extend(to_page("xjr"));
        assert_eq!(d.vim.answer(id, true), steps);
    }

    #[test]
    fn loading_that_ended_asks_only_in_normal_mode() {
        let mut d = Driver::new();
        let id = asked(&d.vim.loaded());
        assert_eq!(d.vim.answer(id, true), [Mode(VimMode::Insert)]);
        assert_eq!(d.vim.loaded(), []);
        // Not while a question is pending: a page that loads for ever must not put it off.
        let mut d = Driver::new();
        let id = asked(&d.type_text("j"));
        assert_eq!(d.vim.loaded(), []);
        assert_eq!(d.vim.answer(id, false).len(), 1);
    }

    #[test]
    fn a_page_that_moves_focus_while_typing_runs_nothing() {
        let mut d = Driver::in_field();
        assert_eq!(d.type_text("xoabc"), to_page("xoabc"));
    }

    #[test]
    fn a_page_that_navigates_while_typing_runs_nothing() {
        let mut d = Driver::in_field();
        assert_eq!(d.type_text("x"), to_page("x"));
        d.wait(50);
        assert_eq!(d.vim.ends_after(), None);
        assert_eq!(d.vim.new_document(d.now), []);
        assert_eq!(d.vim.ends_after(), Some(QUIET));
        assert_eq!(d.vim.loaded(), []);
        // Every key starts the second again.
        for c in ["o", "x", "r"] {
            d.wait(900);
            assert_eq!(d.vim.quiet(d.now), [], "{c}");
            assert_eq!(d.type_text(c), to_page(c));
        }
        // Then Normal; a field with autofocus is found by asking.
        d.wait(1000);
        let steps = d.vim.quiet(d.now);
        let id = asked(&steps);
        assert_eq!(steps, [Mode(VimMode::Normal), Ask(id)]);
    }

    #[test]
    fn the_first_key_after_the_quiet_second_is_a_command_without_the_timer() {
        let mut d = Driver::in_field();
        d.type_text("x");
        d.vim.new_document(d.now);
        d.wait(1000);
        let steps = d.type_text("j");
        let id = asked(&steps);
        assert_eq!(steps, [Mode(VimMode::Normal), Ask(id)]);
        assert_eq!(d.vim.answer(id, false), [Do(A::Scroll { x: 0, y: 1 })]);
    }

    #[test]
    fn a_new_document_after_a_quiet_second_ends_insert() {
        for by_key in [false, true] {
            let mut d = if by_key {
                let mut d = Driver::new();
                d.command("i");
                d
            } else {
                Driver::in_field()
            };
            d.type_text("a");
            d.wait(1000);
            assert_eq!(d.vim.new_document(d.now), [Mode(VimMode::Normal)]);
        }
    }

    #[test]
    fn keys_after_a_tab_or_focus_change_are_dropped() {
        let mut d = Driver::new();
        let id = asked(&d.type_text("tx"));
        assert_eq!(d.vim.answer(id, false), [Do(A::NewTab)]);
        assert_eq!(d.command("j"), [Do(A::Scroll { x: 0, y: 1 })]);
        // Scrolling and stepping through matches go on.
        let id = asked(&d.type_text("jnGrx"));
        assert_eq!(
            d.vim.answer(id, false),
            [
                Do(A::Scroll { x: 0, y: 1 }),
                Do(A::FindNext { forward: true }),
                Do(A::Bottom),
                Do(A::Reload)
            ]
        );
    }

    #[test]
    fn keys_after_f_are_for_the_hints() {
        let mut d = Driver::new();
        let id = asked(&d.type_text("jfsa"));
        assert_eq!(
            d.vim.answer(id, false),
            [
                Do(A::Scroll { x: 0, y: 1 }),
                Do(A::Hints { new_tab: false }),
                ToHints(typed('s')),
                ToHints(typed('a'))
            ]
        );
    }

    #[test]
    fn a_page_that_lost_the_focus_gets_no_hints() {
        let mut d = Driver::new();
        let id = asked(&d.type_text("jfsa"));
        assert_eq!(
            without_hints(d.vim.answer(id, false)),
            [Do(A::Scroll { x: 0, y: 1 })]
        );
    }

    #[test]
    fn text_after_a_click_that_did_not_come_runs_nothing() {
        let mut d = Driver::new();
        assert_eq!(d.vim.lost_click(d.now), [Mode(VimMode::Insert)]);
        assert_eq!(d.vim.ends_after(), Some(QUIET));
        assert_eq!(d.vim.new_document(d.now), []);
        assert_eq!(d.type_text("onx"), to_page("onx"));
        d.wait(1000);
        assert_eq!(d.vim.quiet(d.now)[0], Mode(VimMode::Normal));
        // Escape ends it at once.
        d.vim.lost_click(d.now);
        d.press(named("escape"));
        assert_eq!(d.vim.mode(), VimMode::Normal);
    }

    #[test]
    fn after_a_timeout_later_keys_keep_their_order() {
        let mut d = Driver::new();
        let first = asked(&d.type_text("jx"));
        assert_eq!(d.vim.timeout(first), to_page("jx"));
        assert_eq!(d.vim.mode(), VimMode::Normal);
        assert_eq!(d.vim.answer(first, false), [], "too late");
        let second = asked(&d.type_text("k"));
        assert_ne!(first, second);
        assert_eq!(d.vim.timeout(first), [], "the timer of an old question");
        assert_eq!(d.vim.timeout(second), to_page("k"));
    }

    #[test]
    fn a_word_typed_into_a_page_that_hangs_and_then_navigates_runs_nothing() {
        let mut d = Driver::new();
        let id = asked(&d.type_text("a"));
        assert_eq!(d.vim.timeout(id), to_page("a"));
        d.wait(200);
        assert_eq!(d.vim.new_document(d.now), [Mode(VimMode::Insert)]);
        assert_eq!(d.type_text("xo"), to_page("xo"));
        d.wait(1000);
        let id = asked(&d.vim.quiet(d.now));
        d.vim.answer(id, false);
        // Not when that is long ago, or the page has answered since.
        let id = asked(&d.type_text("a"));
        d.vim.timeout(id);
        d.wait(1000);
        assert_eq!(d.vim.new_document(d.now), []);
        let id = asked(&d.type_text("a"));
        d.vim.timeout(id);
        assert_eq!(d.command("j"), [Do(A::Scroll { x: 0, y: 1 })]);
        assert_eq!(d.vim.new_document(d.now), []);
        // Enter on a link: the next page starts in normal mode.
        d.press(named("enter"));
        assert_eq!(d.vim.new_document(d.now), []);
    }

    #[test]
    fn an_answer_for_the_previous_page_is_ignored() {
        let mut d = Driver::new();
        let old = asked(&d.type_text("x"));
        // Typed for the old page, perhaps into a field: never a command in the new one.
        let mut steps = to_page("x");
        steps.push(Mode(VimMode::Insert));
        assert_eq!(d.vim.new_document(d.now), steps);
        assert_eq!(d.vim.answer(old, false), []);
        // Nor is the rest of the word, until a second without a key.
        assert_eq!(d.type_text("xo"), to_page("xo"));
        assert_eq!(d.vim.ends_after(), Some(QUIET));
        d.wait(1000);
        assert_eq!(d.vim.quiet(d.now)[0], Mode(VimMode::Normal));
        // Without a waiting key nothing is asked until loading ended.
        let mut d = Driver::new();
        let old = asked(&d.vim.loaded());
        assert_eq!(d.vim.new_document(d.now), []);
        assert_eq!(d.vim.answer(old, true), []);
        assert_eq!(d.vim.mode(), VimMode::Normal);
    }
}
