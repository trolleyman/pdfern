//! Which font to ask for in place of one in the file, of which other programs may have never heard.
use crate::collect::Look;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Generic {
    Serif,
    Sans,
    Mono,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FontName {
    pub name: String,
    pub generic: Generic,
}

/// Names as they are in files, without spaces, and what the fonts are called.
const KNOWN: [(&str, &str); 38] = [
    ("timesnewroman", "Times New Roman"), ("times", "Times New Roman"), ("nimbusrom", "Times New Roman"), ("liberationserif", "Times New Roman"),
    ("tinos", "Times New Roman"), ("texgyretermes", "Times New Roman"), ("stix", "Times New Roman"), ("arialnarrow", "Arial Narrow"),
    ("arialblack", "Arial Black"), ("arialunicode", "Arial Unicode MS"), ("arial", "Arial"), ("helveticaneue", "Helvetica Neue"),
    ("helvetica", "Arial"), ("nimbussan", "Arial"), ("liberationsans", "Arial"), ("arimo", "Arial"), ("texgyreheros", "Arial"),
    ("couriernew", "Courier New"), ("courier", "Courier New"), ("nimbusmon", "Courier New"), ("liberationmono", "Courier New"),
    ("cousine", "Courier New"), ("calibri", "Calibri"), ("carlito", "Calibri"), ("cambria", "Cambria"), ("caladea", "Cambria"),
    ("georgia", "Georgia"), ("verdana", "Verdana"), ("tahoma", "Tahoma"), ("trebuchet", "Trebuchet MS"), ("consolas", "Consolas"),
    ("palatino", "Palatino Linotype"), ("bookantiqua", "Book Antiqua"), ("garamond", "Garamond"), ("segoeui", "Segoe UI"),
    ("comicsans", "Comic Sans MS"), ("centurygothic", "Century Gothic"), ("lucidaconsole", "Lucida Console"),
];

/// Words at the end of a name that say how bold or slanted it is, or who made it.
const ENDS: [&str; 26] = [
    "regular", "roman", "bold", "italic", "oblique", "book", "medium", "light", "semibold", "demibold", "demi", "black", "heavy", "thin",
    "extrabold", "extralight", "ital", "obli", "medi", "psmt", "mt", "ps", "it", "reg", "std", "pro",
];

pub(crate) fn font_name(look: &Look) -> FontName {
    let generic = if look.mono { Generic::Mono } else if look.serif { Generic::Serif } else { Generic::Sans };
    let fallback = match generic {
        Generic::Mono => "Courier New",
        Generic::Serif => "Times New Roman",
        Generic::Sans => "Arial",
    };
    let of = |name: &str| FontName { name: name.into(), generic };
    let given = look.family.clone().unwrap_or_else(|| look.name.clone());
    let short: String = given.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    if let Some((_, name)) = KNOWN.iter().find(|(start, _)| short.starts_with(start)) {
        return of(name);
    }
    // Those of TeX, and others that are only a code, mean nothing elsewhere.
    let tex = ["cm", "sf", "ec", "lm", "msam", "msbm", "eufm", "tx", "px", "pcr", "ptm", "phv", "utopia", "f"];
    let coded = short.len() < 3
        || short.starts_with("latinmodern")
        || tex.iter().any(|t| short.strip_prefix(t).is_some_and(|rest| rest.len() <= 7 && rest.ends_with(|c: char| c.is_ascii_digit())))
        || ["cid", "font", "unnamed", "untitled", "type3", "ttfont", "advp", "advt", "advo"].iter().any(|s| short.starts_with(s))
        || !given.chars().all(|c| c.is_alphanumeric() || " -_,.'&()".contains(c));
    if coded {
        return of(fallback);
    }
    if let Some(family) = &look.family {
        return of(family.trim());
    }
    // `OpenSans-SemiBoldItalic` is Open Sans.
    let first = look.name.split(['-', ',']).next().unwrap_or_default().replace('_', " ");
    let mut name = String::new();
    let letters: Vec<char> = first.chars().collect();
    for (i, c) in letters.iter().enumerate() {
        let starts = i > 0 && c.is_uppercase() && (letters[i - 1].is_lowercase() || letters.get(i + 1).is_some_and(|n| n.is_lowercase()) && letters[i - 1].is_uppercase());
        if starts && !name.ends_with(' ') {
            name.push(' ');
        }
        name.push(*c);
    }
    let mut words: Vec<&str> = name.split_whitespace().collect();
    while words.len() > 1 && words.last().is_some_and(|w| ENDS.contains(&w.to_lowercase().as_str())) {
        words.pop();
    }
    if words.is_empty() { of(fallback) } else { of(&words.join(" ")) }
}

/// The character that a letter of a symbol font stands for, as these number their letters themselves.
pub(crate) fn symbol(name: &str, c: char) -> Option<char> {
    let code = c as u32;
    let code = if (0xF020..=0xF0FF).contains(&code) { code - 0xF000 } else { return None };
    let lower = name.to_ascii_lowercase();
    if lower.contains("wingdings") {
        return Some(match code {
            0xFC | 0xFE => '\u{2713}',
            0xFB | 0xFD => '\u{2717}',
            0xA8 | 0x6F | 0x71 | 0x72 => '\u{2610}',
            0xE0 | 0xE8 | 0xF0 => '\u{2192}',
            0xD8 | 0xC4 => '\u{27A2}',
            0x76 => '\u{2756}',
            0xA7 | 0x6E => '\u{25AA}',
            0xA1 | 0x6D => '\u{25CB}',
            _ => '\u{2022}',
        });
    }
    if lower.contains("symbol") {
        let name = crate::tables::symbol::get(code as u8)?;
        return crate::font::unicode_of_name(name)?.chars().next();
    }
    char::from_u32(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_fonts() {
        let name = |name: &str| font_name(&Look { name: name.into(), serif: true, ..Default::default() }).name;
        assert_eq!(name("TimesNewRomanPS-BoldMT"), "Times New Roman");
        assert_eq!(name("OpenSans-SemiBoldItalic"), "Open Sans");
        assert_eq!(name("CMR10"), "Times New Roman");
        assert_eq!(name("GillSansMT"), "Gill Sans");
        assert_eq!(name("F1"), "Times New Roman");
        assert_eq!(symbol("ABCDEF+Wingdings-Regular", '\u{F0A7}'), Some('\u{25AA}'));
        assert_eq!(symbol("Symbol", '\u{F0B7}'), Some('\u{2022}'));
    }
}
