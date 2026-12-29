//! Which words may be wrong, and what they could be instead. Only macOS has a checker that is used so far.
//!
//! For the others, `check` and `suggest` in the `system` module at the end are to be filled in, and `AVAILABLE` set.
pub use system::{AVAILABLE, LEARNS, check, learn, suggest};

/// How sure the system has to be that a text is not in the language of the user. Words with mistakes look like many others.
#[cfg(target_os = "macos")]
const SURE: f64 = 0.95;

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

    // The class below is in there.
    #[link(name = "NaturalLanguage", kind = "framework")]
    unsafe extern "C" {}

    /// The language to check a text in: that of the user, unless it is clearly another one. The checker would guess by itself, but
    /// then takes `Teh` for a word, as it is one somewhere.
    fn language(checker: &AnyObject, text: &AnyObject) -> Retained<AnyObject> {
        // SAFETY: with objects that are checked or never null.
        unsafe {
            let own: Retained<AnyObject> = msg_send![checker, language];
            let guesses: Option<Retained<AnyObject>> = {
                let recognizer: Retained<AnyObject> = msg_send![class!(NLLanguageRecognizer), new];
                let _: () = msg_send![&*recognizer, processString: text];
                msg_send![&*recognizer, languageHypothesesWithMaximum: 1usize]
            };
            let Some(guesses) = guesses else { return own };
            let names: Retained<AnyObject> = msg_send![&*guesses, allKeys];
            let name: Option<Retained<AnyObject>> = msg_send![&*names, firstObject];
            let Some(name) = name else { return own };
            let about: Retained<AnyObject> = msg_send![&*guesses, objectForKey: &*name];
            let sure: f64 = msg_send![&*about, doubleValue];
            // It says `en`, where the user may have `en_GB`.
            let same: bool = msg_send![&*own, hasPrefix: &*name];
            let known: Retained<AnyObject> = msg_send![checker, availableLanguages];
            let is_known: bool = msg_send![&*known, containsObject: &*name];
            if sure >= super::SURE && !same && is_known { name } else { own }
        }
    }

    /// The words that may be wrong.
    pub fn check(text: &str) -> Vec<Range<usize>> {
        let Some(checker) = checker() else { return vec![] };
        // `string` leaves zeros out, which would move what is after them.
        let words = string(&text.replace('\0', " "));
        let mut found = vec![];
        let language = language(&checker, &words);
        // SAFETY: on the main thread. It starts within the text, and what is not wanted back can be null.
        unsafe {
            let length: usize = msg_send![&*words, length];
            let mut at = 0;
            while at < length {
                let next: Span = msg_send![
                    &*checker,
                    checkSpellingOfString: &*words,
                    startingAt: at as isize,
                    language: &*language,
                    wrap: false,
                    inSpellDocumentWithTag: 0isize,
                    wordCount: std::ptr::null_mut::<isize>()
                ];
                // Without one, it has no length and may be anywhere.
                if next.length == 0 || next.start < at || next.start >= length {
                    break;
                }
                at = next.start.saturating_add(next.length);
                found.push(next.start..at);
            }
        }
        super::to_bytes(text, &found)
    }

    /// What a wrong word of a text could be, the likeliest first.
    pub fn suggest(word: &str, text: &str) -> Vec<String> {
        let Some(checker) = checker() else { return vec![] };
        let language = language(&checker, &string(&text.replace('\0', " ")));
        let word = string(word);
        // SAFETY: on the main thread. The range is that of the whole word.
        unsafe {
            let length: usize = msg_send![&*word, length];
            let guesses: Option<Retained<AnyObject>> = msg_send![
                &*checker,
                guessesForWordRange: Span { start: 0, length },
                inString: &*word,
                language: &*language,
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

    /// What a wrong word of a text could be, the likeliest first.
    pub fn suggest(_word: &str, _text: &str) -> Vec<String> {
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
