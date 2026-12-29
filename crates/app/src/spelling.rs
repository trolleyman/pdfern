//! Which words may be wrong, and what they could be instead. Only macOS has a checker that is used so far.
//!
//! For the others, `check` and `suggest` in the `system` module at the end are to be filled in, and `AVAILABLE` set.
pub use system::{AVAILABLE, LEARNS, check, learn, suggest};

/// Moves ranges that count in UTF-16, as systems do, to bytes. Those that are not within the text are left out.
#[cfg(any(target_os = "macos", test))]
fn to_bytes(text: &str, ranges: &[std::ops::Range<usize>]) -> Vec<std::ops::Range<usize>> {
    // Where each unit is. For the second half of a pair, that is where its character starts.
    let places: Vec<usize> = text.char_indices().flat_map(|(i, c)| std::iter::repeat_n(i, c.len_utf16())).chain([text.len()]).collect();
    ranges.iter().filter_map(|r| Some(*places.get(r.start)?..*places.get(r.end)?)).filter(|r| !r.is_empty()).collect()
}

/// The checker of the system, which knows the languages of the user and the words they taught it.
#[cfg(target_os = "macos")]
mod system {
    use crate::macos::string;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{Encode, Encoding, class, msg_send};
    use std::ffi::{CStr, c_char};
    use std::ops::Range;

    pub const AVAILABLE: bool = true;
    /// Whether it can be taught words.
    pub const LEARNS: bool = true;

    /// NSTextCheckingTypeSpelling.
    const SPELLING: u64 = 2;

    /// NSRange.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Span {
        start: usize,
        length: usize,
    }

    // SAFETY: the same fields as NSRange, with its name.
    unsafe impl Encode for Span {
        const ENCODING: Encoding = Encoding::Struct("_NSRange", &[usize::ENCODING, usize::ENCODING]);
    }

    /// Only on the main thread. Elsewhere there is none.
    fn checker() -> Option<Retained<AnyObject>> {
        // SAFETY: any thread may ask whether it is the main one, and only that one goes on.
        unsafe {
            let main: bool = msg_send![class!(NSThread), isMainThread];
            if !main {
                return None;
            }
            msg_send![class!(NSSpellChecker), sharedSpellChecker]
        }
    }

    /// The words that may be wrong.
    pub fn check(text: &str) -> Vec<Range<usize>> {
        let Some(checker) = checker() else { return vec![] };
        // `string` leaves zeros out, which would move what is after them.
        let words = string(&text.replace('\0', " "));
        let mut found = vec![];
        // SAFETY: on the main thread. The range is that of the whole text, and what is not wanted back can be null.
        unsafe {
            let length: usize = msg_send![&*words, length];
            let results: Option<Retained<AnyObject>> = msg_send![
                &*checker,
                checkString: &*words,
                range: Span { start: 0, length },
                types: SPELLING,
                options: std::ptr::null::<AnyObject>(),
                inSpellDocumentWithTag: 0isize,
                orthography: std::ptr::null_mut::<*mut AnyObject>(),
                wordCount: std::ptr::null_mut::<isize>()
            ];
            let Some(results) = results else { return vec![] };
            let count: usize = msg_send![&*results, count];
            for i in 0..count {
                let result: Retained<AnyObject> = msg_send![&*results, objectAtIndex: i];
                // It may also say what language the text is in.
                let kind: u64 = msg_send![&*result, resultType];
                if kind != SPELLING {
                    continue;
                }
                let Span { start, length } = msg_send![&*result, range];
                found.push(start..start.saturating_add(length));
            }
        }
        super::to_bytes(text, &found)
    }

    /// What a wrong word could be, the likeliest first.
    pub fn suggest(word: &str) -> Vec<String> {
        let Some(checker) = checker() else { return vec![] };
        let word = string(word);
        // SAFETY: on the main thread. The range is that of the whole word. Without a language it is that of the user.
        unsafe {
            let length: usize = msg_send![&*word, length];
            let guesses: Option<Retained<AnyObject>> = msg_send![
                &*checker,
                guessesForWordRange: Span { start: 0, length },
                inString: &*word,
                language: std::ptr::null::<AnyObject>(),
                inSpellDocumentWithTag: 0isize
            ];
            let Some(guesses) = guesses else { return vec![] };
            let count: usize = msg_send![&*guesses, count];
            let text = |i: usize| {
                let guess: Retained<AnyObject> = msg_send![&*guesses, objectAtIndex: i];
                let text: *const c_char = msg_send![&*guess, UTF8String];
                // The text goes away with the guess, so it is copied.
                (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned())
            };
            (0..count).filter_map(text).collect()
        }
    }

    /// Adds a word to the dictionary of the user, for all apps.
    pub fn learn(word: &str) {
        let Some(checker) = checker() else { return };
        // SAFETY: on the main thread, with a string that is never null.
        unsafe { msg_send![&*checker, learnWord: &*string(word)] }
    }
}

/// TODO: a dictionary for Linux and the web, and ISpellChecker on Windows. Until then nothing is marked.
#[cfg(not(target_os = "macos"))]
mod system {
    use std::ops::Range;

    /// Whether there is a checker. Without one the setting for it does not show.
    pub const AVAILABLE: bool = false;
    /// Whether it can be taught words.
    pub const LEARNS: bool = false;

    /// The words that may be wrong.
    pub fn check(_text: &str) -> Vec<Range<usize>> {
        vec![]
    }

    /// What a wrong word could be, the likeliest first.
    pub fn suggest(_word: &str) -> Vec<String> {
        vec![]
    }

    pub fn learn(_word: &str) {}
}

#[cfg(test)]
mod tests {
    use super::to_bytes;

    #[test]
    fn moves_ranges_to_bytes() {
        let parts = |text: &str, ranges: &[std::ops::Range<usize>]| -> Vec<String> {
            to_bytes(text, ranges).into_iter().map(|r| text[r].to_string()).collect()
        };
        assert_eq!(parts("a wrod", &[2..6]), ["wrod"]);
        assert_eq!(parts("d\u{e9}j\u{e0} wrod \u{e9}t\u{e9}s", &[0..4, 5..9, 10..14]), ["d\u{e9}j\u{e0}", "wrod", "\u{e9}t\u{e9}s"]);
        // An emoji is two units, and one with a skin tone four. A combining accent is one more.
        assert_eq!(parts("\u{1f600} wrod \u{1f44d}\u{1f3fd} teh e\u{301}h", &[3..7, 13..16, 17..20]), ["wrod", "teh", "e\u{301}h"]);
        // Half of an emoji does not split it, and what is past the end is left out.
        assert_eq!(to_bytes("\u{1f600}ab", &[1..3, 3..9, 9..12, 2..2]), [0..5]);
    }
}
