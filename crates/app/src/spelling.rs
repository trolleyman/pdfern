//! Which words may be wrong, and what they could be instead: from the system on macOS and Windows, from its dictionaries on Linux, and
//! from our own on the web.
pub use system::{LEARNS, check, is_available, learn, suggest};

#[cfg(target_family = "wasm")]
pub use system::prepare;

/// Gets what `check` needs. Only the web has to wait for something.
#[cfg(not(target_family = "wasm"))]
pub async fn prepare() {}

/// How sure the system has to be that a text is not in the language of the user. Words with mistakes look like many others.
#[cfg(target_os = "macos")]
const SURE: f64 = 0.95;

/// Moves ranges that count in UTF-16, as systems do, to bytes. Those that are not within the text are left out.
#[cfg(any(target_os = "macos", windows, test))]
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

    pub fn is_available() -> bool {
        true
    }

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

/// The checker of Windows, which knows the languages that are installed and the words that the user taught it.
#[cfg(windows)]
mod system {
    use std::ops::Range;
    use windows::Win32::Globalization::{GetUserDefaultLocaleName, IEnumSpellingError, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
    use windows::core::{HSTRING, PWSTR};

    pub const LEARNS: bool = true;

    pub fn is_available() -> bool {
        checker().is_some()
    }

    fn make() -> Option<ISpellChecker> {
        // SAFETY: with texts that live until the calls return. Where it was done before, the first one does nothing.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let mut name = [0u16; 85];
            let length = GetUserDefaultLocaleName(&mut name).max(1) as usize - 1;
            let own = String::from_utf16_lossy(&name[..length]);
            let known = |name: &&str| factory.IsSupported(&HSTRING::from(*name)).is_ok_and(|b| b.as_bool());
            let language = [own.as_str(), "en-GB", "en-US"].into_iter().find(known)?;
            factory.CreateSpellChecker(&HSTRING::from(language)).ok()
        }
    }

    fn checker() -> Option<ISpellChecker> {
        thread_local!(static CHECKER: Option<ISpellChecker> = make());
        CHECKER.with(Clone::clone)
    }

    /// The words that may be wrong.
    pub fn check(text: &str) -> Vec<Range<usize>> {
        let Some(checker) = checker() else { return vec![] };
        let mut found = vec![];
        // A zero would end the text.
        let words = HSTRING::from(text.replace('\0', " "));
        // SAFETY: the text lives until the end, and each error is there if the call says so.
        unsafe {
            let Ok(errors): Result<IEnumSpellingError, _> = checker.Check(&words) else { return vec![] };
            loop {
                let mut error = None;
                if errors.Next(&mut error).is_err() {
                    break;
                }
                let Some(error) = error else { break };
                if let (Ok(start), Ok(length)) = (error.StartIndex(), error.Length()) {
                    found.push(start as usize..start as usize + length as usize);
                }
            }
        }
        super::to_bytes(text, &found)
    }

    /// What a wrong word of a text could be, the likeliest first.
    pub fn suggest(word: &str, _text: &str) -> Vec<String> {
        let mut all = vec![];
        let Some(checker) = checker() else { return all };
        // SAFETY: each text is read before it is given back.
        unsafe {
            let Ok(guesses) = checker.Suggest(&HSTRING::from(word)) else { return all };
            loop {
                let mut guess = [PWSTR::null()];
                let mut count = 0;
                let _ = guesses.Next(&mut guess, Some(&mut count));
                if count == 0 || guess[0].is_null() {
                    break;
                }
                all.extend(guess[0].to_string());
                CoTaskMemFree(Some(guess[0].0.cast()));
            }
        }
        all
    }

    /// Adds a word to the dictionary of the user, for all apps.
    pub fn learn(word: &str) {
        if let Some(checker) = checker() {
            // SAFETY: the text lives until the call returns.
            let _ = unsafe { checker.Add(&HSTRING::from(word)) };
        }
    }
}

/// Dictionaries in the format of Hunspell, which most desktops on Linux come with.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
mod files {
    use spellbook::Dictionary;
    use std::path::{Path, PathBuf};

    /// The languages to look for, such as `en_GB`, from the settings of the system.
    pub fn languages(settings: &[Option<String>]) -> Vec<String> {
        let own = settings.iter().flatten().flat_map(|s| s.split(':')).map(|s| s.split(['.', '@']).next().unwrap_or_default());
        let mut all: Vec<String> = own.filter(|s| s.len() > 1 && !matches!(*s, "POSIX")).map(str::to_string).collect();
        all.extend(["en_GB", "en_US"].map(str::to_string));
        all
    }

    /// The dictionary for the first of these languages that has one, or else for the same language elsewhere, such as `de_DE` for `de_LU`.
    pub fn find(folders: &[PathBuf], languages: &[String]) -> Option<PathBuf> {
        let mut names: Vec<PathBuf> = folders.iter().filter_map(|f| std::fs::read_dir(f).ok()).flatten().flatten().map(|e| e.path()).collect();
        names.retain(|p| p.extension().is_some_and(|e| e == "dic") && p.with_extension("aff").is_file());
        names.sort();
        let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().replace('-', "_");
        languages.iter().find_map(|language| {
            let short = language.split('_').next().unwrap_or(language);
            let exact = names.iter().find(|p| stem(p) == *language);
            exact.or_else(|| names.iter().find(|p| stem(p).split('_').next() == Some(short))).cloned()
        })
    }

    /// Files are in UTF-8, or older ones in Latin 1, which says so. Others are left out.
    fn read(path: &Path, latin: bool) -> Option<String> {
        let data = std::fs::read(path).ok()?;
        match String::from_utf8(data) {
            Ok(text) => Some(text),
            Err(e) if latin => Some(e.into_bytes().into_iter().map(char::from).collect()),
            Err(_) => None,
        }
    }

    pub fn load(dic: &Path) -> Option<Dictionary> {
        let aff = dic.with_extension("aff");
        let head = std::fs::read(&aff).ok()?;
        let latin = head.split(|b| *b == b'\n').any(|l| l.starts_with(b"SET ISO8859-1") && l.get(13).is_none_or(|b| !b.is_ascii_digit()));
        Dictionary::new(&read(&aff, latin)?, &read(dic, latin)?).ok()
    }
}

#[cfg(any(all(unix, not(target_os = "macos")), target_family = "wasm", test))]
mod hunspell {
    use spellbook::Dictionary;
    use std::ops::Range;
    use unicode_segmentation::UnicodeSegmentation;

    /// Small words that nearly every text has in one of the languages that are written the most with Latin letters.
    const SMALL: [&str; 72] = [
        "der", "die", "das", "und", "ist", "nicht", "ein", "eine", "mit", "auf", "le", "la", "les", "et", "des", "une", "est", "que", "qui", "dans",
        "pour", "el", "los", "las", "del", "por", "con", "para", "una", "es", "il", "di", "che", "non", "per", "sono", "della", "gli", "het", "een",
        "van", "dit", "niet", "zijn", "voor", "dat", "os", "em", "um", "uma", "não", "com", "och", "att", "det", "som", "är", "på", "af", "og",
        "ikke", "til", "jest", "nie", "się", "że", "ve", "bir", "bu", "ja", "ei", "on",
    ];

    /// The words that may be wrong. A text in another language has none. Addresses, numbers and abbreviations in capitals are not looked at.
    pub fn check(dictionary: &Dictionary, text: &str) -> Vec<Range<usize>> {
        let mut found = vec![];
        let (mut at, mut words) = (0, 0);
        for part in text.split_inclusive(char::is_whitespace) {
            let from = at;
            at += part.len();
            if part.contains(['@', '/', '\\', '_']) || part.starts_with("www.") {
                continue;
            }
            for (i, word) in part.unicode_word_indices() {
                let plain = word.replace('\u{2019}', "'");
                let is_word = word.chars().count() > 1 && !word.chars().any(char::is_numeric) && word.chars().any(char::is_lowercase);
                words += is_word as usize;
                if is_word && !dictionary.check(&plain) {
                    found.push(from + i..from + i + word.len());
                }
            }
        }
        let wrong = || found.iter().map(|r| &text[r.clone()]);
        let foreign = wrong().map(str::to_lowercase).filter(|w| SMALL.contains(&w.as_str())).collect::<std::collections::HashSet<_>>().len();
        // Many mistakes alone do not make another language, but nearly nothing else does.
        let is_other = found.len() > 4 && found.len() * 2 > words && foreign > 1 || found.len() > 20 && found.len() * 10 > words * 9;
        if is_other { vec![] } else { found }
    }
}

/// The dictionaries of the system, and the words that the user added here.
#[cfg(all(unix, not(target_os = "macos")))]
mod system {
    use super::{files, hunspell};
    use spellbook::Dictionary;
    use std::ops::Range;
    use std::path::PathBuf;
    use std::sync::{OnceLock, RwLock};

    pub const LEARNS: bool = true;
    static DICTIONARY: OnceLock<Option<RwLock<Dictionary>>> = OnceLock::new();

    fn place() -> Option<&'static PathBuf> {
        static PLACE: OnceLock<Option<PathBuf>> = OnceLock::new();
        let find = || {
            let settings = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"].map(|n| std::env::var(n).ok());
            let folders = ["/usr/share/hunspell", "/usr/share/myspell", "/usr/share/myspell/dicts", "/app/share/hunspell"].map(PathBuf::from);
            files::find(&folders, &files::languages(&settings))
        };
        PLACE.get_or_init(find).as_ref()
    }

    fn own_words() -> Option<PathBuf> {
        Some(crate::settings::folder()?.join("words"))
    }

    fn dictionary() -> Option<&'static RwLock<Dictionary>> {
        let load = || {
            let mut dictionary = files::load(place()?)?;
            let own = own_words().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
            own.lines().filter(|w| !w.is_empty()).for_each(|w| drop(dictionary.add(w)));
            Some(RwLock::new(dictionary))
        };
        DICTIONARY.get_or_init(load).as_ref()
    }

    pub fn is_available() -> bool {
        place().is_some()
    }

    /// The words that may be wrong.
    pub fn check(text: &str) -> Vec<Range<usize>> {
        dictionary().and_then(|d| Some(hunspell::check(&*d.read().ok()?, text))).unwrap_or_default()
    }

    /// What a wrong word of a text could be, the likeliest first.
    pub fn suggest(word: &str, _text: &str) -> Vec<String> {
        let mut all = vec![];
        if let Some(dictionary) = dictionary().and_then(|d| d.read().ok()) {
            dictionary.suggest(&word.replace('\u{2019}', "'"), &mut all);
        }
        all
    }

    /// Adds a word to the dictionary of the user, for this app.
    pub fn learn(word: &str) {
        use std::io::Write;
        // A slash would start its flags.
        let word = word.replace('/', "");
        if let Some(mut dictionary) = dictionary().and_then(|d| d.write().ok()) {
            let _ = dictionary.add(&word);
        }
        let file = own_words().and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok());
        if let Some(mut file) = file {
            let _ = writeln!(file, "{word}");
        }
    }
}

/// Browsers check their own text fields, but have nothing for others to ask. So this has English dictionaries of its own, which are
/// fetched once somebody types.
#[cfg(target_family = "wasm")]
mod system {
    use super::hunspell;
    use spellbook::Dictionary;
    use std::cell::RefCell;
    use std::ops::Range;

    pub const LEARNS: bool = true;
    /// Where the words that the user added are kept.
    const OWN: &str = "words";

    thread_local! {
        static DICTIONARY: RefCell<Option<Dictionary>> = const { RefCell::new(None) };
    }

    /// The dictionary for the language of the browser.
    fn name() -> Option<&'static str> {
        let language = web_sys::window()?.navigator().language()?.to_lowercase().replace('_', "-");
        match language.as_str() {
            "en" | "en-us" | "en-ph" => Some("en_US"),
            l if l.starts_with("en-") => Some("en_GB"),
            _ => None,
        }
    }

    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }

    fn own_words() -> String {
        storage().and_then(|s| s.get_item(OWN).ok()?).unwrap_or_default()
    }

    /// Fetches the dictionary, unless it is there. If this is dropped before the end, the next time finds what the browser has kept.
    pub async fn prepare() {
        let Some(name) = name().filter(|_| DICTIONARY.with_borrow(Option::is_none)) else { return };
        let mut parts = vec![];
        for kind in ["aff", "dic"] {
            let part = crate::fetch(&format!("spelling/{name}.{kind}")).await.and_then(|d| String::from_utf8(d).ok());
            let Some(part) = part else { return };
            parts.push(part);
        }
        let Ok(mut dictionary) = Dictionary::new(&parts[0], &parts[1]) else { return };
        own_words().lines().filter(|w| !w.is_empty()).for_each(|w| drop(dictionary.add(w)));
        DICTIONARY.set(Some(dictionary));
    }

    pub fn is_available() -> bool {
        name().is_some()
    }

    /// The words that may be wrong.
    pub fn check(text: &str) -> Vec<Range<usize>> {
        DICTIONARY.with_borrow(|d| d.as_ref().map(|d| hunspell::check(d, text)).unwrap_or_default())
    }

    /// What a wrong word of a text could be, the likeliest first.
    pub fn suggest(word: &str, _text: &str) -> Vec<String> {
        let mut all = vec![];
        DICTIONARY.with_borrow(|d| {
            if let Some(dictionary) = d {
                dictionary.suggest(&word.replace('\u{2019}', "'"), &mut all);
            }
        });
        all
    }

    /// Adds a word to the dictionary of the user, for this app in this browser.
    pub fn learn(word: &str) {
        // A slash would start its flags.
        let word = word.replace('/', "");
        DICTIONARY.with_borrow_mut(|d| {
            if let Some(dictionary) = d {
                let _ = dictionary.add(&word);
            }
        });
        if let Some(storage) = storage() {
            let _ = storage.set_item(OWN, &format!("{}{word}\n", own_words()));
        }
    }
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

    #[test]
    fn dictionaries_of_the_system() {
        use super::{files, hunspell};
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, data: &[u8]| std::fs::write(folder.path().join(name), data).unwrap();
        write("en_US.aff", b"SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\nSFX S Y 1\nSFX S 0 s .\n");
        write("en_US.dic", b"5\nthe\nfern/S\nis\ndon't\ngreen\n");
        // An old one in Latin 1, and one without its other half.
        write("de_DE.aff", b"SET ISO8859-1\n");
        write("de_DE.dic", b"1\ngr\xfcn\n");
        write("fr_FR.dic", b"1\nvert\n");
        let find = |settings: &[&str]| {
            let settings: Vec<_> = settings.iter().map(|s| Some(s.to_string())).collect();
            let found = files::find(&[folder.path().into()], &files::languages(&settings)).unwrap();
            found.file_stem().unwrap().to_string_lossy().into_owned()
        };
        assert_eq!([find(&["en_GB.UTF-8"]), find(&["", "de_LU@euro"]), find(&["C"]), find(&["fr_FR"])], ["en_US", "de_DE", "en_US", "en_US"]);
        let english = files::load(&folder.path().join("en_US.dic")).unwrap();
        let wrong = |text: &str| hunspell::check(&english, text).into_iter().map(|r| text[r].to_string()).collect::<Vec<_>>();
        assert_eq!(wrong("Teh ferns, the grene fern don\u{2019}t"), ["Teh", "grene"]);
        assert!(wrong("NASA 3rd me@exampel.com https://exampel.com the").is_empty());
        let mut guesses = vec![];
        english.suggest("teh", &mut guesses);
        assert!(guesses.contains(&"the".to_string()), "{guesses:?}");
        assert!(files::load(&folder.path().join("de_DE.dic")).unwrap().check("gr\u{fc}n"));
    }

    /// Those that come with the web version.
    #[test]
    fn dictionaries_of_our_own() {
        use super::{files, hunspell};
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/spelling");
        for (name, right, wrong) in [("en_US", "color", "colour"), ("en_GB", "colour", "color")] {
            let dictionary = files::load(&folder.join(format!("{name}.dic"))).unwrap();
            let text = format!("The {right} of a {wrong} isn\u{2019}t a mistaek");
            let found: Vec<&str> = hunspell::check(&dictionary, &text).into_iter().map(|r| &text[r]).collect();
            assert_eq!(found, [wrong, "mistaek"]);
            let mut guesses = vec![];
            dictionary.suggest("mistaek", &mut guesses);
            assert_eq!(guesses.first().map(String::as_str), Some("mistake"));
            assert!(hunspell::check(&dictionary, "Dit is een zin in een andere taal dan het Engels").is_empty());
            // Many mistakes are still mistakes.
            assert_eq!(hunspell::check(&dictionary, "awdwwddw Smething consttution awdawd dwaawd thingssss").len(), 6);
        }
    }

    /// Whichever checker the system has. Some have none for the language of the test.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn asks_the_system() {
        let text = "This sentence has a mistaek in it";
        println!("spelling is available: {}", super::is_available());
        if super::is_available() {
            let wrong: Vec<&str> = super::check(text).into_iter().map(|r| &text[r]).collect();
            println!("wrong: {wrong:?}, suggested: {:?}", super::suggest("mistaek", text));
            assert!(wrong.contains(&"mistaek"));
        }
    }
}
