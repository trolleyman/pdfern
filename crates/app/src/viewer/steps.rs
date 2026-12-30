//! Undoing while somebody types. All of it becomes a single step of the document once they are done, so until then it has steps of its own.
use super::Instant;
use std::time::Duration;

/// Typing after a longer pause is a new step.
const PAUSE: Duration = Duration::from_secs(2);

/// What a change did to a text.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Did {
    /// Typed a letter, which may begin a word.
    Type { begins: bool },
    Delete,
    /// Pasted, cut or replaced something.
    Replace,
    /// Changed the looks or the place, which can go on for as long as the mouse is held.
    Look { held: bool },
}

impl Did {
    pub(super) fn between(old: &str, new: &str, held: bool) -> Did {
        let same = |a: &mut dyn Iterator<Item = (char, char)>| a.take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum::<usize>();
        let start = same(&mut old.chars().zip(new.chars()));
        let end = same(&mut old[start..].chars().rev().zip(new[start..].chars().rev()));
        let (gone, came) = (&old[start..old.len() - end], &new[start..new.len() - end]);
        match (gone.chars().count(), came.chars().count()) {
            (0, 0) => Did::Look { held },
            (0, 1) => {
                let after_space = old[..start].chars().next_back().is_none_or(char::is_whitespace);
                Did::Type { begins: after_space && !came.chars().all(char::is_whitespace) }
            }
            (1, 0) => Did::Delete,
            _ => Did::Replace,
        }
    }

    /// Whether it goes on from the one before, so that both are undone together.
    fn joins(self, last: Did) -> bool {
        match (last, self) {
            (Did::Type { .. }, Did::Type { begins }) => !begins,
            (Did::Delete, Did::Delete) => true,
            (Did::Look { held: true }, Did::Look { held: true }) => true,
            _ => false,
        }
    }
}

/// How a text was before each step, and after those that were undone.
#[derive(Clone)]
pub(super) struct Steps<T> {
    undo: Vec<T>,
    redo: Vec<T>,
    last: Option<(Did, Instant)>,
}

impl<T> Default for Steps<T> {
    fn default() -> Self {
        Steps { undo: vec![], redo: vec![], last: None }
    }
}

impl<T> Steps<T> {
    /// Notes a change, and how it was before that.
    pub(super) fn note(&mut self, before: T, did: Did, now: Instant) {
        if !self.last.is_some_and(|(last, at)| did.joins(last) && now - at < PAUSE) {
            self.undo.push(before);
        }
        self.redo.clear();
        self.last = Some((did, now));
    }

    pub(super) fn has(&self, redo: bool) -> bool {
        !if redo { &self.redo } else { &self.undo }.is_empty()
    }

    /// Goes back, or forward again, from how it is now.
    pub(super) fn go(&mut self, redo: bool, now: T) -> Option<T> {
        self.last = None;
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let there = from.pop()?;
        to.push(now);
        Some(there)
    }
}

#[cfg(test)]
mod tests {
    use super::{Did, Instant, Steps};
    use std::time::Duration;

    /// Goes through these texts, with seconds between them, and then back through what is remembered.
    fn undone(texts: &[&'static str], pause: u64) -> Vec<&'static str> {
        let (mut steps, mut now) = (Steps::default(), Instant::now());
        for pair in texts.windows(2) {
            now += Duration::from_secs(pause);
            steps.note(pair[0], Did::between(pair[0], pair[1], false), now);
        }
        let mut at = texts[texts.len() - 1];
        std::iter::from_fn(|| {
            at = steps.go(false, at)?;
            Some(at)
        })
        .collect()
    }

    #[test]
    fn words_are_steps() {
        assert_eq!(undone(&["", "a", "ab", "ab ", "ab c", "ab cd"], 0), ["ab ", ""]);
        assert_eq!(undone(&["", "a", "ab"], 5), ["a", ""], "after a pause");
        assert_eq!(undone(&["abc", "ab", "a", "ax"], 0), ["a", "abc"]);
        assert_eq!(undone(&["a", "a pasted", "a pasted!"], 0), ["a pasted", "a"]);
        assert_eq!(undone(&["\u{e9}\u{e8}", "\u{e9}\u{e9}\u{e8}"], 0), ["\u{e9}\u{e8}"]);
    }

    #[test]
    fn goes_forward_until_something_changes() {
        let (mut steps, now) = (Steps::default(), Instant::now());
        steps.note("", Did::Replace, now);
        assert_eq!(steps.go(false, "one"), Some(""));
        assert!(steps.has(true) && !steps.has(false));
        assert_eq!(steps.go(true, ""), Some("one"));
        assert_eq!(steps.go(false, "one"), Some(""));
        steps.note("", Did::Replace, now);
        assert!(!steps.has(true));
    }

    #[test]
    fn a_drag_is_one_step() {
        let (mut steps, now) = (Steps::default(), Instant::now());
        (0..5).for_each(|i| steps.note(i, Did::between("a", "a", true), now));
        steps.note(5, Did::between("a", "a", false), now);
        assert_eq!((steps.go(false, 6), steps.go(false, 5), steps.has(false)), (Some(5), Some(0), false));
    }
}
