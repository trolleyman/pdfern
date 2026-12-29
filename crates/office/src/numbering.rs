//! The numbers and bullets of lists as text. Word and PowerPoint share these.

/// How a number is written.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Numeral {
    #[default]
    Decimal,
    /// With a zero before numbers below ten.
    DecimalZero,
    LowerLetter,
    UpperLetter,
    LowerRoman,
    UpperRoman,
    /// 1st, 2nd and so on.
    Ordinal,
    /// The signs of old footnotes: a star, a dagger and so on.
    Marks,
    /// Not at all.
    Nothing,
}

impl Numeral {
    /// By the name that Word has for it, such as `lowerRoman`.
    pub fn word(name: &str) -> Numeral {
        match name {
            "decimalZero" => Numeral::DecimalZero,
            "lowerLetter" => Numeral::LowerLetter,
            "upperLetter" => Numeral::UpperLetter,
            "lowerRoman" => Numeral::LowerRoman,
            "upperRoman" => Numeral::UpperRoman,
            "ordinal" => Numeral::Ordinal,
            "chicago" => Numeral::Marks,
            "none" | "bullet" => Numeral::Nothing,
            _ => Numeral::Decimal,
        }
    }

    /// By the name that drawings have for it, such as `alphaLcParenR`, with what goes before and after the number.
    pub fn drawing(name: &str) -> (Numeral, &'static str, &'static str) {
        let numeral = match name {
            _ if name.starts_with("alphaLc") => Numeral::LowerLetter,
            _ if name.starts_with("alphaUc") => Numeral::UpperLetter,
            _ if name.starts_with("romanLc") => Numeral::LowerRoman,
            _ if name.starts_with("romanUc") => Numeral::UpperRoman,
            _ => Numeral::Decimal,
        };
        let (before, after) = match name {
            _ if name.ends_with("ParenBoth") => ("(", ")"),
            _ if name.ends_with("ParenR") => ("", ")"),
            _ if name.ends_with("Period") => ("", "."),
            _ if name.ends_with("Minus") => ("-", "-"),
            _ => ("", ""),
        };
        (numeral, before, after)
    }

    pub fn write(self, n: i32) -> String {
        // Letters are repeated after z. Without a limit a damaged file could ask for very long numbers.
        let repeated = |from: u8| match n {
            1..=780 => char::from(from + ((n - 1) % 26) as u8).to_string().repeat((n as usize - 1) / 26 + 1),
            _ => n.to_string(),
        };
        match self {
            Numeral::Decimal => n.to_string(),
            Numeral::DecimalZero => format!("{n:02}"),
            Numeral::LowerLetter => repeated(b'a'),
            Numeral::UpperLetter => repeated(b'A'),
            Numeral::LowerRoman => roman(n).to_lowercase(),
            Numeral::UpperRoman => roman(n),
            Numeral::Ordinal => {
                let end = match (n % 100, n % 10) {
                    (11..=13, _) => "th",
                    (_, 1) => "st",
                    (_, 2) => "nd",
                    (_, 3) => "rd",
                    _ => "th",
                };
                format!("{n}{end}")
            }
            Numeral::Marks => match n {
                1..=80 => ["*", "\u{2020}", "\u{2021}", "\u{a7}"][(n as usize - 1) % 4].repeat((n as usize - 1) / 4 + 1),
                _ => n.to_string(),
            },
            Numeral::Nothing => String::new(),
        }
    }
}

fn roman(n: i32) -> String {
    if !(1..4000).contains(&n) {
        return n.to_string();
    }
    const SIGNS: [(i32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let (mut left, mut text) = (n, String::new());
    for (value, sign) in SIGNS {
        while left >= value {
            text += sign;
            left -= value;
        }
    }
    text
}

/// Text in one of the fonts that have signs in the place of letters, such as Symbol and Wingdings, as the characters that all fonts
/// have for them. Most computers lack these fonts. `None` if the font is not one of these, and then the text stays as it is.
pub fn symbols(font: &str, text: &str) -> Option<String> {
    let table = match font.to_ascii_lowercase().as_str() {
        "symbol" => symbol,
        "wingdings" => wingdings,
        "wingdings 2" => wingdings2,
        "wingdings 3" => wingdings3,
        "webdings" => webdings,
        _ => return None,
    };
    // The signs are often written as private characters, which are the codes of the font with F000 added.
    let code = |c: char| if ('\u{f000}'..='\u{f0ff}').contains(&c) { c as u32 - 0xf000 } else { c as u32 };
    let one = |c: char| match code(c) {
        0x20 => ' ',
        v @ 0x21..=0xff => table(v as u8).unwrap_or('\u{2022}'),
        _ => c,
    };
    Some(text.chars().map(one).collect())
}

fn symbol(code: u8) -> Option<char> {
    const GREEK: &str = "\u{391}\u{392}\u{3a7}\u{394}\u{395}\u{3a6}\u{393}\u{397}\u{399}\u{3d1}\u{39a}\u{39b}\u{39c}\u{39d}\u{39f}\
        \u{3a0}\u{398}\u{3a1}\u{3a3}\u{3a4}\u{3a5}\u{3c2}\u{3a9}\u{39e}\u{3a8}\u{396}[\u{2234}]\u{22a5}_\u{203e}\
        \u{3b1}\u{3b2}\u{3c7}\u{3b4}\u{3b5}\u{3c6}\u{3b3}\u{3b7}\u{3b9}\u{3d5}\u{3ba}\u{3bb}\u{3bc}\u{3bd}\u{3bf}\
        \u{3c0}\u{3b8}\u{3c1}\u{3c3}\u{3c4}\u{3c5}\u{3d6}\u{3c9}\u{3be}\u{3c8}\u{3b6}{|}\u{223c}";
    const SIGNS: &str = "\u{3d2}\u{2032}\u{2264}\u{2044}\u{221e}\u{192}\u{2663}\u{2666}\u{2665}\u{2660}\u{2194}\u{2190}\u{2191}\
        \u{2192}\u{2193}\u{b0}\u{b1}\u{2033}\u{2265}\u{d7}\u{221d}\u{2202}\u{2022}\u{f7}\u{2260}\u{2261}\u{2248}\u{2026}\u{23d0}\
        \u{23af}\u{21b5}\u{2135}\u{2111}\u{211c}\u{2118}\u{2297}\u{2295}\u{2205}\u{2229}\u{222a}\u{2283}\u{2287}\u{2284}\u{2282}\
        \u{2286}\u{2208}\u{2209}\u{2220}\u{2207}\u{ae}\u{a9}\u{2122}\u{220f}\u{221a}\u{22c5}\u{ac}\u{2227}\u{2228}\u{21d4}\u{21d0}\
        \u{21d1}\u{21d2}\u{21d3}\u{25ca}\u{2329}\u{ae}\u{a9}\u{2122}\u{2211}";
    match code {
        0x22 => Some('\u{2200}'),
        0x24 => Some('\u{2203}'),
        0x27 => Some('\u{220b}'),
        0x2a => Some('\u{2217}'),
        0x2d => Some('\u{2212}'),
        0x40 => Some('\u{2245}'),
        0x21..=0x3f => Some(code as char),
        0x41..=0x7e => GREEK.chars().nth(code as usize - 0x41),
        0xa0 => Some('\u{20ac}'),
        0xa1..=0xe5 => SIGNS.chars().nth(code as usize - 0xa1),
        0xf1 => Some('\u{232a}'),
        0xf2 => Some('\u{222b}'),
        _ => None,
    }
}

fn wingdings(code: u8) -> Option<char> {
    let from = |first: u32, start: u8| char::from_u32(first + (code - start) as u32);
    Some(match code {
        0x21 => '\u{270f}',
        0x22 => '\u{2702}',
        0x23 => '\u{2701}',
        0x28 => '\u{260e}',
        0x29 => '\u{2706}',
        0x2a => '\u{2709}',
        0x36 => '\u{231b}',
        0x3e => '\u{2707}',
        0x3f => '\u{270d}',
        0x41 => '\u{270c}',
        0x45 => '\u{261c}',
        0x46 => '\u{261e}',
        0x47 => '\u{261d}',
        0x48 => '\u{261f}',
        0x4a => '\u{263a}',
        0x4c => '\u{2639}',
        0x4e => '\u{2620}',
        0x51 => '\u{2708}',
        0x52 => '\u{263c}',
        0x54 => '\u{2744}',
        0x58 => '\u{2720}',
        0x59 => '\u{2721}',
        0x5b => '\u{262f}',
        0x6c => '\u{25cf}',
        0x6d => '\u{274d}',
        0x6e => '\u{25a0}',
        0x6f => '\u{25a1}',
        0x70 | 0x71 => '\u{2751}',
        0x72 => '\u{2752}',
        0x73 | 0x74 => '\u{2b27}',
        0x75 => '\u{25c6}',
        0x76 => '\u{2756}',
        0x77 => '\u{2b25}',
        0x78 => '\u{2327}',
        0x7b => '\u{2740}',
        0x7c => '\u{273f}',
        0x7d => '\u{275d}',
        0x7e => '\u{275e}',
        0x80 => '\u{24ea}',
        0x81..=0x8a => from(0x2460, 0x81)?,
        0x8b => '\u{24ff}',
        0x8c..=0x95 => from(0x2776, 0x8c)?,
        0x9e => '\u{b7}',
        0x9f => '\u{2022}',
        0xa1 | 0xa2 | 0xa6 => '\u{25cb}',
        0xa4 | 0xa5 => '\u{25c9}',
        0xa7 => '\u{25aa}',
        0xa8 => '\u{25fb}',
        0xaa => '\u{2726}',
        0xab => '\u{2605}',
        0xac => '\u{2736}',
        0xad => '\u{2734}',
        0xae => '\u{2739}',
        0xb2 => '\u{27e1}',
        0xb5 => '\u{272a}',
        0xb6 => '\u{2730}',
        0xd5 => '\u{232b}',
        0xd6 => '\u{2326}',
        0xd8 => '\u{27a2}',
        0xdc => '\u{27b2}',
        0xdf | 0xe7 => '\u{2190}',
        0xe0 => '\u{2192}',
        0xe1 | 0xe9 => '\u{2191}',
        0xe2 | 0xea => '\u{2193}',
        0xe3 | 0xeb => '\u{2196}',
        0xe4 | 0xec => '\u{2197}',
        0xe5 | 0xed => '\u{2199}',
        0xe6 | 0xee => '\u{2198}',
        0xe8 => '\u{2794}',
        0xef => '\u{21e6}',
        0xf0 => '\u{21e8}',
        0xf1 => '\u{21e7}',
        0xf2 => '\u{21e9}',
        0xf3 => '\u{2b04}',
        0xfb => '\u{2718}',
        0xfc => '\u{2714}',
        0xfd => '\u{2612}',
        0xfe => '\u{2611}',
        _ => return None,
    })
}

fn wingdings2(code: u8) -> Option<char> {
    Some(match code {
        0x4f => '\u{2717}',
        0x50 => '\u{2713}',
        0x51 | 0x53 => '\u{2612}',
        0x52 => '\u{2611}',
        0x54 | 0x55 => '\u{2612}',
        0x97 => '\u{25cf}',
        0xa2 => '\u{25a0}',
        0xa3 => '\u{25a1}',
        0xae => '\u{25c6}',
        _ => return None,
    })
}

fn wingdings3(code: u8) -> Option<char> {
    Some(match code {
        0x70 => '\u{25b2}',
        0x71 => '\u{25bc}',
        0x74 | 0x7c => '\u{25c0}',
        0x75 | 0x7d | 0x84 => '\u{25b6}',
        _ => return None,
    })
}

fn webdings(code: u8) -> Option<char> {
    Some(match code {
        0x33 => '\u{25c0}',
        0x34 => '\u{25b6}',
        0x35 => '\u{25b2}',
        0x36 => '\u{25bc}',
        0x61 => '\u{2714}',
        0x63 => '\u{25a1}',
        0x67 => '\u{25a0}',
        0x6e => '\u{25cf}',
        0x72 => '\u{2716}',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_numbers() {
        let write = |n| [Numeral::LowerLetter, Numeral::UpperRoman, Numeral::Ordinal, Numeral::DecimalZero].map(|s| s.write(n));
        assert_eq!(write(1), ["a", "I", "1st", "01"]);
        assert_eq!(write(28), ["bb", "XXVIII", "28th", "28"]);
        assert_eq!(write(0), ["0", "0", "0th", "00"]);
        assert_eq!(write(-3)[1], "-3");
        assert_eq!(write(i32::MAX)[0], "2147483647");
        assert_eq!(Numeral::word("lowerRoman").write(1994), "mcmxciv");
        assert_eq!(Numeral::drawing("alphaUcParenBoth"), (Numeral::UpperLetter, "(", ")"));
        assert_eq!(Numeral::drawing("arabicPeriod"), (Numeral::Decimal, "", "."));
    }

    #[test]
    fn signs_become_characters() {
        assert_eq!(symbols("Symbol", "\u{f0b7}").as_deref(), Some("\u{2022}"));
        assert_eq!(symbols("Symbol", "abzWZ\u{e5}").as_deref(), Some("\u{3b1}\u{3b2}\u{3b6}\u{3a9}\u{396}\u{2211}"));
        assert_eq!(symbols("Symbol", "\u{ae}\u{b3}").as_deref(), Some("\u{2192}\u{2265}"));
        assert_eq!(symbols("Wingdings", "\u{f0a7} \u{f0fc}\u{82}").as_deref(), Some("\u{25aa} \u{2714}\u{2461}"));
        assert_eq!(symbols("Calibri", "a"), None);
    }
}
