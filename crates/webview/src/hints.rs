//! Link hints of Vim mode, without window or CEF: the labels, and what the typed letters mean.

use gpui::Keystroke;

use crate::ask::Target;
use crate::vim::types_text;

/// The letters of the labels, easiest to reach first.
const LETTERS: &[u8] = b"sadfjklewcmpgh";

/// One label on screen, in view pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub label: String,
    /// How many of its letters are typed.
    pub typed: usize,
    pub x: i32,
    pub y: i32,
}

/// `count` different labels, all of the same length: no label is the start of another one.
fn labels(count: usize) -> Vec<String> {
    let base = LETTERS.len();
    let mut length = 1;
    while base.pow(length) < count {
        length += 1;
    }
    (0..count)
        .map(|n| {
            // The last letter changes slowest: neighbours differ in the first one.
            (0..length)
                .map(|place| char::from(LETTERS[n / base.pow(place) % base]))
                .collect()
        })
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
        for (count, length) in [(1, 1), (14, 1), (15, 2), (196, 2), (197, 3), (1000, 3)] {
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
        assert_eq!(labels, ["ss", "sa"]);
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
        assert_eq!(hints.key(&typed('a')), Typed::Click(14));
        assert_eq!(hints.shown()[0].x, 14);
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
