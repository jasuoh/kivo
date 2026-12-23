//! Link hints of Vim mode, without window or CEF: the labels, and what the typed letters mean.

use gpui::Keystroke;

use crate::ask::Target;
use crate::vim::types_text;

/// The letters of the labels, easiest to reach first. Not `f`: a held `f` repeats, and must not
/// choose a label by itself (GPUI does not mark repeated keys on X11).
const LETTERS: &[u8] = b"sadjklewcmpgh";

/// One label on screen, in view pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub label: String,
    /// How many of its letters are typed.
    pub typed: usize,
    pub x: i32,
    pub y: i32,
}

/// `count` different labels, all of the same length: no label is the start of another one. None
/// repeats a single letter: holding a key down would complete it.
fn labels(count: usize) -> Vec<String> {
    let base = LETTERS.len();
    let mut length = 1;
    while length == 1 && base < count || length > 1 && base.pow(length) - base < count {
        length += 1;
    }
    (0..base.pow(length))
        .map(|n| {
            // The last letter changes slowest: neighbours differ in the first one.
            (0..length)
                .map(|place| LETTERS[n / base.pow(place) % base])
                .collect::<Vec<u8>>()
        })
        .filter(|label| length == 1 || label.iter().any(|letter| *letter != label[0]))
        .take(count)
        .map(|label| label.into_iter().map(char::from).collect())
        .collect()
}

/// What the webview has to do after a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Typed {
    /// Show [`Hints::shown`] again.
    Changed,
    Nothing,
    /// Remove the hints.
    Close,
    /// Remove them, and the key means what it always does.
    CloseAndGoOn,
    /// Remove them and click the target with this number.
    Click(u32),
}

/// The hints on screen.
pub(crate) struct Hints {
    hints: Vec<(String, Target)>,
    typed: String,
}

impl Hints {
    pub(crate) fn new(targets: Vec<Target>) -> Self {
        let labels = labels(targets.len());
        Self {
            hints: labels.into_iter().zip(targets).collect(),
            typed: String::new(),
        }
    }

    /// The hints that still fit what was typed.
    pub(crate) fn shown(&self) -> Vec<Hint> {
        self.hints
            .iter()
            .filter(|(label, _)| label.starts_with(&self.typed))
            .map(|(label, target)| Hint {
                label: label.clone(),
                typed: self.typed.len(),
                x: target.left,
                y: target.top,
            })
            .collect()
    }

    pub(crate) fn key(&mut self, key: &Keystroke) -> Typed {
        match key.key.as_str() {
            "escape" => return Typed::Close,
            "backspace" => {
                return match self.typed.pop() {
                    Some(_) => Typed::Changed,
                    None => Typed::Nothing,
                };
            }
            _ => {}
        }
        // Shift alone does not come as a key; a shortcut or an arrow key ends the hints.
        let Some(text) = key.key_char.as_deref().filter(|_| types_text(key)) else {
            return Typed::CloseAndGoOn;
        };
        let typed = format!("{}{}", self.typed, text.to_lowercase());
        if !self
            .hints
            .iter()
            .any(|(label, _)| label.starts_with(&typed))
        {
            return Typed::Nothing;
        }
        self.typed = typed;
        match self
            .hints
            .iter()
            .position(|(label, _)| *label == self.typed)
        {
            Some(number) => Typed::Click(number as u32),
            None => Typed::Changed,
        }
    }
}

/// Link hints between `f` and the click.
pub(crate) struct Hinting {
    pub new_tab: bool,
    /// `None` while the page is asked what can be clicked, or where the target is now.
    shown: Option<Hints>,
    /// Whether a label is complete.
    chosen: bool,
    /// Keys typed while the page is asked. After the label they are for the field it opens.
    waiting: Vec<Keystroke>,
}

impl Hinting {
    pub(crate) fn new(new_tab: bool) -> Self {
        Self {
            new_tab,
            shown: None,
            chosen: false,
            waiting: Vec::new(),
        }
    }

    /// The page's answer. Returns the keys typed since `f`; they belong to the hints.
    pub(crate) fn show(&mut self, hints: Hints) -> Vec<Keystroke> {
        self.shown = Some(hints);
        std::mem::take(&mut self.waiting)
    }

    pub(crate) fn shown(&self) -> Vec<Hint> {
        self.shown.as_ref().map(Hints::shown).unwrap_or_default()
    }

    /// Whether the page is asked something.
    pub(crate) fn is_asking(&self) -> bool {
        self.shown.is_none()
    }

    /// Whether the user may be typing text for the field behind a label. If the click does not come,
    /// the rest of the text must not run commands.
    pub(crate) fn is_typed_into(&self) -> bool {
        self.chosen || !self.waiting.is_empty()
    }

    /// The keys typed after the label.
    pub(crate) fn into_waiting(self) -> Vec<Keystroke> {
        self.waiting
    }

    pub(crate) fn key(&mut self, key: &Keystroke) -> Typed {
        if let Some(hints) = &mut self.shown {
            let typed = hints.key(key);
            if let Typed::Click(_) = typed {
                self.shown = None;
                self.chosen = true;
            }
            return typed;
        }
        if key.key == "escape" && (!self.chosen || self.waiting.is_empty()) {
            return Typed::Close;
        }
        if !self.chosen && !types_text(key) && key.key != "backspace" {
            return Typed::CloseAndGoOn;
        }
        self.waiting.push(key.clone());
        Typed::Nothing
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn targets(count: i32) -> Vec<Target> {
        let target = |n| Target {
            x: n + 5,
            y: 10,
            left: n,
            top: 5,
            link: true,
        };
        (0..count).map(target).collect()
    }

    fn typed(c: char) -> Keystroke {
        Keystroke {
            key: c.to_lowercase().to_string(),
            key_char: Some(c.to_string()),
            ..Default::default()
        }
    }

    fn named(name: &str) -> Keystroke {
        Keystroke {
            key: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn labels_are_unique_equally_long_and_use_the_home_row() {
        for (count, length) in [(1, 1), (13, 1), (14, 2), (156, 2), (157, 3), (1000, 3)] {
            let labels = labels(count);
            assert_eq!(labels.len(), count);
            assert!(labels.iter().all(|l| l.len() == length), "{count}");
            assert!(
                labels
                    .iter()
                    .all(|l| l.bytes().all(|b| LETTERS.contains(&b)))
            );
            assert_eq!(labels.iter().collect::<HashSet<_>>().len(), count);
        }
    }

    #[test]
    fn typing_filters_and_a_wrong_letter_is_ignored() {
        let mut hints = Hints::new(targets(20));
        assert_eq!(hints.shown().len(), 20);
        assert_eq!(hints.key(&typed('x')), Typed::Nothing, "no label has an x");
        assert_eq!(hints.key(&typed('s')), Typed::Changed);
        let shown = hints.shown();
        let labels: Vec<&str> = shown.iter().map(|h| h.label.as_str()).collect();
        assert_eq!(labels, ["sa"]);
        assert!(shown.iter().all(|h| h.typed == 1));
        assert_eq!(hints.key(&typed('d')), Typed::Nothing);
        assert_eq!(hints.key(&named("backspace")), Typed::Changed);
        assert_eq!(hints.shown().len(), 20);
        assert_eq!(hints.key(&named("backspace")), Typed::Nothing);
    }

    #[test]
    fn a_complete_label_clicks_its_target() {
        let mut hints = Hints::new(targets(20));
        assert_eq!(
            hints.key(&typed('S')),
            Typed::Changed,
            "capital letters too"
        );
        assert_eq!(hints.key(&typed('a')), Typed::Click(12));
        assert_eq!(hints.shown()[0].x, 12);
    }

    #[test]
    fn holding_a_letter_completes_no_label() {
        for count in [14, 156, 1000] {
            for letter in LETTERS {
                let mut hints = Hints::new(targets(count));
                for _ in 0..10 {
                    let typed = hints.key(&typed(char::from(*letter)));
                    assert!(!matches!(typed, Typed::Click(_)), "{count} {letter}");
                }
            }
        }
    }

    #[test]
    fn text_typed_after_a_label_or_before_the_labels_is_known() {
        let mut hinting = Hinting::new(false);
        assert!(!hinting.is_typed_into(), "only `f`");
        hinting.key(&typed('s'));
        assert!(hinting.is_typed_into(), "perhaps a label and a word");
        for key in hinting.show(Hints::new(targets(20))) {
            hinting.key(&key);
        }
        assert!(!hinting.is_typed_into(), "a part of a label");
        hinting.key(&typed('a'));
        assert!(hinting.is_typed_into(), "a word may follow the label");
    }

    #[test]
    fn a_held_f_chooses_nothing() {
        for count in [4, 60, 1000] {
            let mut hints = Hints::new(targets(count));
            for c in ['f', 'F', 'f'] {
                assert_eq!(hints.key(&typed(c)), Typed::Nothing);
            }
            assert_eq!(hints.shown().len(), count as usize);
        }
    }

    #[test]
    fn letters_typed_before_the_labels_appear_count() {
        let mut hinting = Hinting::new(false);
        assert_eq!(hinting.key(&typed('s')), Typed::Nothing);
        assert_eq!(hinting.key(&named("backspace")), Typed::Nothing);
        let keys = hinting.show(Hints::new(targets(3)));
        assert_eq!(keys, [typed('s'), named("backspace")]);
        assert_eq!(hinting.key(&typed('a')), Typed::Click(1));
        assert!(hinting.is_asking());
    }

    #[test]
    fn while_the_page_is_asked_for_labels_other_keys_go_on() {
        let mut hinting = Hinting::new(false);
        hinting.key(&typed('s'));
        assert_eq!(hinting.key(&named("down")), Typed::CloseAndGoOn);
        assert_eq!(hinting.key(&named("escape")), Typed::Close);
    }

    #[test]
    fn after_a_label_escape_stops_the_click_unless_text_came_first() {
        let chosen = || {
            let mut hinting = Hinting::new(false);
            hinting.show(Hints::new(targets(3)));
            hinting.key(&typed('s'));
            hinting
        };
        assert_eq!(chosen().key(&named("escape")), Typed::Close);
        // For a field: its text, then Enter or Escape.
        let mut hinting = chosen();
        let keys = [typed('x'), named("enter"), named("escape")];
        for key in &keys {
            assert_eq!(hinting.key(key), Typed::Nothing);
        }
        assert_eq!(hinting.into_waiting(), keys);
    }

    #[test]
    fn escape_closes_and_other_keys_go_on() {
        let mut hints = Hints::new(targets(3));
        assert_eq!(hints.key(&named("escape")), Typed::Close);
        assert_eq!(hints.key(&named("down")), Typed::CloseAndGoOn);
        let mut ctrl = typed('s');
        ctrl.modifiers.control = true;
        assert_eq!(hints.key(&ctrl), Typed::CloseAndGoOn);
    }
}
