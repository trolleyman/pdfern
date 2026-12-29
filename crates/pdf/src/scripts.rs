//! The usual scripts in forms: sums, and how numbers and dates look. Acrobat writes most of them itself, as calls of a few functions
//! whose names begin with `AF`. Of JavaScript there is as much as short formulas need. A script with anything else does nothing.
use crate::object::{Dict, Object};
use crate::{Document, Error, Fill, Input};
use std::collections::{BTreeMap, HashMap, HashSet};

/// How deep a formula can be nested, and fields.
const DEEPEST: usize = 48;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Name(String),
    Sign(&'static str),
}

/// None for anything that is not known.
fn tokens(script: &str) -> Option<Vec<Token>> {
    const SIGNS: [&str; 31] = [
        "===", "!==", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "+", "-", "*", "/", "%", "(", ")", "[", "]", "{", "}",
        ",", ";", ".", "=", "<", ">", "!", "?",
    ];
    let mut all = vec![];
    let mut rest = script.trim_start();
    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("//") {
            rest = after.split_once(['\n', '\r']).map_or("", |p| p.1);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/")?.1;
        } else if c.is_ascii_digit() || c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit()) {
            let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
            all.push(Token::Number(rest[..end].parse().ok()?));
            rest = &rest[end..];
        } else if c == '"' || c == '\'' {
            let mut text = String::new();
            let mut chars = rest.char_indices().skip(1);
            let end = loop {
                let (at, now) = chars.next()?;
                match now {
                    _ if now == c => break at + 1,
                    '\\' => match chars.next()?.1 {
                        'n' => text.push('\n'),
                        't' => text.push('\t'),
                        'r' => text.push('\r'),
                        'u' => {
                            let code: String = (0..4).filter_map(|_| Some(chars.next()?.1)).collect();
                            text.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?)?);
                        }
                        other => text.push(other),
                    },
                    _ => text.push(now),
                }
            };
            all.push(Token::Text(text));
            rest = &rest[end..];
        } else if c.is_alphabetic() || c == '_' || c == '$' {
            let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '$').unwrap_or(rest.len());
            all.push(Token::Name(rest[..end].into()));
            rest = &rest[end..];
        } else {
            let sign = SIGNS.into_iter().find(|s| rest.starts_with(s))?;
            all.push(Token::Sign(sign));
            rest = &rest[sign.len()..];
        }
        rest = rest.trim_start();
    }
    Some(all)
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Number(f64),
    Text(String),
    True(bool),
    List(Vec<Value>),
    /// A field by its name, whose value was not asked for yet.
    Field(String),
}

/// A number as JavaScript reads it from text. Nothing is 0, and other text is no number.
fn number_in(text: &str) -> f64 {
    let text = text.trim();
    if text.is_empty() {
        return 0.0;
    }
    if text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E')) { text.parse().unwrap_or(f64::NAN) } else { f64::NAN }
}

/// As few digits as it takes, without what calculating with binary fractions leaves at the end.
fn number_text(n: f64) -> String {
    if !n.is_finite() {
        return String::new();
    }
    let rounded = if n.abs() < 1e9 { (n * 1e8).round() / 1e8 } else { n };
    format!("{}", if rounded == 0.0 { 0.0 } else { rounded })
}

impl Value {
    fn number(&self) -> f64 {
        match self {
            Value::Number(n) => *n,
            Value::Text(t) => number_in(t),
            Value::True(t) => *t as u8 as f64,
            _ => f64::NAN,
        }
    }

    fn text(&self) -> String {
        match self {
            Value::Number(n) => number_text(*n),
            Value::Text(t) => t.clone(),
            Value::True(t) => t.to_string(),
            _ => String::new(),
        }
    }

    fn is_true(&self) -> bool {
        match self {
            Value::Number(n) => *n != 0.0 && !n.is_nan(),
            Value::Text(t) => !t.is_empty(),
            Value::True(t) => *t,
            _ => true,
        }
    }
}

/// How numbers are written.
#[derive(Clone, Debug, PartialEq)]
struct NumberStyle {
    decimals: usize,
    /// 0 for 1,234.56, then 1234.56, 1.234,56, 1234,56 and 1'234.56.
    separators: i64,
    /// Whether negative ones are in brackets instead of having a minus.
    brackets: bool,
    currency: String,
    before: bool,
    percent: bool,
}

impl NumberStyle {
    fn marks(&self) -> (Option<char>, char) {
        match self.separators {
            0 => (Some(','), '.'),
            2 => (Some('.'), ','),
            3 => (None, ','),
            4 => (Some('\''), '.'),
            _ => (None, '.'),
        }
    }

    fn write(&self, n: f64) -> String {
        let (thousands, point) = self.marks();
        let n = if self.percent { n * 100.0 } else { n };
        // A little more, as 1.005 is a little less than that in binary.
        let digits = format!("{:.*}", self.decimals, n.abs() + 1e-10);
        let (whole, part) = digits.split_once('.').unwrap_or((&digits, ""));
        let mut text = String::new();
        for (i, digit) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i) % 3 == 0 {
                text.extend(thousands);
            }
            text.push(digit);
        }
        if !part.is_empty() {
            text.push(point);
            text.push_str(part);
        }
        text = if self.before { format!("{}{text}", self.currency) } else { format!("{text}{}", self.currency) };
        if self.percent {
            text.push('%');
        }
        let negative = n < 0.0 && digits.bytes().any(|b| b.is_ascii_digit() && b != b'0');
        match (negative, self.brackets) {
            (true, true) => format!("({text})"),
            (true, false) => format!("-{text}"),
            _ => text,
        }
    }

    /// What somebody typed, as a plain number.
    fn read(&self, text: &str) -> Option<f64> {
        let (_, point) = self.marks();
        let currency = self.currency.trim();
        let text = if currency.is_empty() { text.to_string() } else { text.replace(currency, "") };
        let negative = text.contains('-') || text.trim().starts_with('(');
        let percent = self.percent && text.contains('%');
        let mut digits: String = text.chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '+' | '(' | ')' | '%' | '\'')).collect();
        // The other one only separates thousands, unless it stands alone and not before three digits, as when somebody
        // types 12.5 where 12,5 is usual.
        let other = if point == '.' { ',' } else { '.' };
        let lone = !digits.contains(point)
            && digits.matches(other).count() == 1
            && digits.split_once(other).is_some_and(|(before, after)| after.len() != 3 || before.is_empty() || before == "0");
        digits = if lone { digits.replace(other, ".") } else { digits.replace(other, "").replace(point, ".") };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return None;
        }
        let n: f64 = digits.parse().ok()?;
        Some(if negative { -n } else { n } / if percent { 100.0 } else { 1.0 })
    }
}

const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

fn days_in(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Year, month and day of what somebody typed, in the order that the format has them.
fn read_date(text: &str, format: &str) -> Option<(i64, i64, i64)> {
    let lower = text.to_lowercase();
    let named = MONTHS.iter().position(|m| lower.contains(&m[..3].to_lowercase())).map(|m| m as i64 + 1);
    let parts: Vec<&str> = text.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).collect();
    let numbers: Vec<i64> = parts.iter().map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let mut order: Vec<char> = vec![];
    for c in format.chars().filter(|c| matches!(c, 'd' | 'm' | 'y')) {
        if !order.contains(&c) {
            order.push(c);
        }
    }
    if parts.first().is_some_and(|p| p.len() == 4) {
        order = vec!['y', 'm', 'd'];
    }
    if named.is_some() {
        order.retain(|c| *c != 'm');
    }
    if numbers.len() != order.len() || order.is_empty() {
        return None;
    }
    let get = |what: char| order.iter().position(|c| *c == what).map(|i| numbers[i]);
    let (mut year, month, day) = (get('y').unwrap_or(2000), named.or(get('m'))?, get('d').unwrap_or(1));
    if year < 100 {
        year += if year < 50 { 2000 } else { 1900 };
    }
    ((1..=12).contains(&month) && (1..=days_in(year, month)).contains(&day) && year < 10_000).then_some((year, month, day))
}

fn write_date((year, month, day): (i64, i64, i64), format: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = format;
    while let Some(c) = rest.chars().next() {
        let length = rest.chars().take_while(|n| *n == c).count();
        let name = MONTHS[month as usize - 1];
        match (c, length) {
            ('d', 1) => out += &day.to_string(),
            ('d', 2) => out += &format!("{day:02}"),
            ('d', _) => {
                // By Sakamoto.
                let y = if month < 3 { year - 1 } else { year };
                let shift = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][month as usize - 1];
                let name = DAYS[(y + y / 4 - y / 100 + y / 400 + shift + day).rem_euclid(7) as usize];
                out += if length == 3 { &name[..3] } else { name };
            }
            ('m', 1) => out += &month.to_string(),
            ('m', 2) => out += &format!("{month:02}"),
            ('m', 3) => out += &name[..3],
            ('m', _) => out += name,
            ('y', 2) => out += &format!("{:02}", year % 100),
            ('y', _) => out += &format!("{year:04}"),
            // Times are left as they were typed.
            ('H' | 'h' | 'M' | 's' | 't', _) => return None,
            _ => out.extend(std::iter::repeat_n(c, length)),
        }
        rest = &rest[length * c.len_utf8()..];
    }
    Some(out)
}

/// Postcodes, telephone and social security numbers of the United States.
fn special(text: &str, kind: i64) -> Option<String> {
    let d: String = text.chars().filter(char::is_ascii_digit).collect();
    Some(match (kind, d.len()) {
        (0, 5) => d,
        (1, 9) => format!("{}-{}", &d[..5], &d[5..]),
        (2, 10) => format!("({}) {}-{}", &d[..3], &d[3..6], &d[6..]),
        (2, 7) => format!("{}-{}", &d[..3], &d[3..]),
        (3, 9) => format!("{}-{}-{}", &d[..3], &d[3..5], &d[5..]),
        _ => return None,
    })
}

/// What a script does with the value of its field.
struct Run<'a> {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    /// Whether this part is only read, as the other side of an `if`.
    idle: bool,
    known: HashMap<String, Value>,
    value: Value,
    /// Why a value is not allowed.
    refused: Option<String>,
    style: Option<NumberStyle>,
    /// The values of the field with a name, or of all below it.
    fields: &'a dyn Fn(&str) -> Vec<String>,
}

impl<'a> Run<'a> {
    fn new(script: &str, value: &str, fields: &'a dyn Fn(&str) -> Vec<String>) -> Option<Run<'a>> {
        let tokens = tokens(script)?;
        let value = Value::Text(value.into());
        Some(Run { tokens, at: 0, depth: 0, idle: false, known: HashMap::new(), value, refused: None, style: None, fields })
    }

    fn all(mut self) -> Option<Run<'a>> {
        while self.at < self.tokens.len() {
            self.statement()?;
        }
        Some(self)
    }

    fn sign(&mut self, sign: &str) -> bool {
        let is = matches!(self.tokens.get(self.at), Some(Token::Sign(s)) if *s == sign);
        self.at += is as usize;
        is
    }

    fn name(&mut self, name: &str) -> bool {
        let is = matches!(self.tokens.get(self.at), Some(Token::Name(n)) if n == name);
        self.at += is as usize;
        is
    }

    fn statement(&mut self) -> Option<()> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return None;
        }
        if self.sign("{") {
            while !self.sign("}") {
                self.statement()?;
            }
        } else if self.name("if") {
            if !self.sign("(") {
                return None;
            }
            let is = self.expression(0)?.is_true();
            if !self.sign(")") {
                return None;
            }
            let idle = self.idle;
            self.idle = idle || !is;
            self.statement()?;
            self.idle = idle || is;
            if self.name("else") {
                self.statement()?;
            }
            self.idle = idle;
        } else if !self.sign(";") {
            self.name("var");
            self.assignment()?;
            self.sign(";");
        }
        self.depth -= 1;
        Some(())
    }

    /// Something that gets a value, or only a call.
    fn assignment(&mut self) -> Option<()> {
        let start = self.at;
        let target = match self.tokens.get(self.at..) {
            Some([Token::Name(e), Token::Sign("."), Token::Name(v), ..]) if e == "event" && (v == "value" || v == "rc") => {
                self.at += 3;
                v.clone()
            }
            Some([Token::Name(n), ..]) => {
                self.at += 1;
                format!("var {n}")
            }
            _ => return self.expression(0).map(|_| ()),
        };
        let Some(Token::Sign(sign)) = self.tokens.get(self.at).cloned() else {
            self.at = start;
            return self.expression(0).map(|_| ());
        };
        if !matches!(sign, "=" | "+=" | "-=" | "*=" | "/=") {
            self.at = start;
            return self.expression(0).map(|_| ());
        }
        self.at += 1;
        let new = self.expression(0)?;
        let old = if target == "value" { Some(self.value.clone()) } else { self.known.get(&target).cloned() };
        let new = if sign == "=" { new } else { calculate(&sign[..1], &old?, &new)? };
        if self.idle {
            return Some(());
        }
        match target.as_str() {
            "value" => self.value = new,
            "rc" if !new.is_true() => self.refused = Some("the form does not allow it".into()),
            "rc" => {}
            _ => drop(self.known.insert(target, new)),
        }
        Some(())
    }

    /// The signs from the weakest to the strongest.
    fn expression(&mut self, level: usize) -> Option<Value> {
        const LEVELS: [&[&str]; 6] =
            [&["||"], &["&&"], &["===", "!==", "==", "!="], &["<=", ">=", "<", ">"], &["+", "-"], &["*", "/", "%"]];
        self.depth += 1;
        if self.depth > DEEPEST * LEVELS.len() {
            return None;
        }
        let value = if level == LEVELS.len() {
            self.single()?
        } else {
            let mut left = self.expression(level + 1)?;
            while let Some(sign) = LEVELS[level].iter().copied().find(|s| self.sign(s)) {
                let right = self.expression(level + 1)?;
                left = calculate(sign, &left, &right)?;
            }
            left
        };
        self.depth -= 1;
        Some(value)
    }

    fn list(&mut self, end: &str) -> Option<Vec<Value>> {
        let mut all = vec![];
        if self.sign(end) {
            return Some(all);
        }
        loop {
            all.push(self.expression(0)?);
            if self.sign(end) {
                return Some(all);
            }
            if !self.sign(",") {
                return None;
            }
        }
    }

    fn single(&mut self) -> Option<Value> {
        if self.sign("-") {
            return Some(Value::Number(-self.single_in(1)?.number()));
        }
        if self.sign("+") {
            return Some(Value::Number(self.single_in(1)?.number()));
        }
        if self.sign("!") {
            return Some(Value::True(!self.single_in(1)?.is_true()));
        }
        let token = self.tokens.get(self.at)?.clone();
        self.at += 1;
        let mut value = match token {
            Token::Number(n) => Value::Number(n),
            Token::Text(t) => Value::Text(t),
            Token::Sign("(") => {
                let value = self.expression(0)?;
                if !self.sign(")") {
                    return None;
                }
                value
            }
            Token::Sign("[") => Value::List(self.list("]")?),
            Token::Sign(_) => return None,
            Token::Name(name) => self.named(&name)?,
        };
        while self.sign(".") {
            let Token::Name(name) = self.tokens.get(self.at)?.clone() else { return None };
            self.at += 1;
            value = match (name.as_str(), &value) {
                ("value" | "valueAsString", Value::Field(field)) => {
                    let text = (self.fields)(field).into_iter().next()?;
                    let n = number_in(&text);
                    if name == "value" && !text.trim().is_empty() && n.is_finite() { Value::Number(n) } else { Value::Text(text) }
                }
                ("toFixed", _) if self.sign("(") => {
                    let places = self.list(")")?.first().map_or(0.0, Value::number).clamp(0.0, 20.0) as usize;
                    Value::Text(format!("{:.places$}", value.number()))
                }
                ("toString", Value::Number(_) | Value::Text(_)) if self.sign("(") && self.sign(")") => Value::Text(value.text()),
                ("length", Value::Text(t)) => Value::Number(t.chars().count() as f64),
                _ => return None,
            };
        }
        Some(value)
    }

    fn single_in(&mut self, deeper: usize) -> Option<Value> {
        self.depth += deeper;
        if self.depth > DEEPEST * 6 {
            return None;
        }
        let value = self.single();
        self.depth -= deeper;
        value
    }

    fn named(&mut self, name: &str) -> Option<Value> {
        match name {
            "true" | "false" => return Some(Value::True(name == "true")),
            "null" => return Some(Value::Text(String::new())),
            // `this.getField` is the same as `getField`.
            "this" => {
                let Some([Token::Sign("."), Token::Name(next), ..]) = self.tokens.get(self.at..).map(|t| &t[..t.len().min(3)]) else { return None };
                let next = next.clone();
                self.at += 2;
                return if next == "getField" { self.named(&next) } else { None };
            }
            "event" => {
                let is_value = self.sign(".") && self.name("value");
                return is_value.then(|| self.value.clone());
            }
            "new" => {
                if !self.name("Array") || !self.sign("(") {
                    return None;
                }
                return Some(Value::List(self.list(")")?));
            }
            "Math" => {
                let Some([Token::Sign("."), Token::Name(what), Token::Sign("("), ..]) = self.tokens.get(self.at..) else { return None };
                let what = what.clone();
                self.at += 3;
                let all: Vec<f64> = self.list(")")?.iter().map(Value::number).collect();
                let first = *all.first()?;
                return Some(Value::Number(match what.as_str() {
                    "round" => (first + 0.5).floor(),
                    "floor" => first.floor(),
                    "ceil" => first.ceil(),
                    "abs" => first.abs(),
                    "max" => all.into_iter().fold(f64::MIN, f64::max),
                    "min" => all.into_iter().fold(f64::MAX, f64::min),
                    "pow" => first.powf(*all.get(1)?),
                    _ => return None,
                }));
            }
            _ => {}
        }
        if !self.sign("(") {
            return self.known.get(&format!("var {name}")).cloned().or(self.idle.then(|| Value::Text(String::new())));
        }
        let all = self.list(")")?;
        let number = |i: usize| all.get(i).map_or(0.0, Value::number);
        let whole = |i: usize| all.get(i).map_or(0, |v| v.number() as i64);
        let text = |i: usize| all.get(i).map(Value::text).unwrap_or_default();
        let is = |i: usize| all.get(i).is_some_and(Value::is_true);
        let done = Some(Value::Text(String::new()));
        match name {
            "getField" => return Some(Value::Field(text(0))),
            "Number" => return Some(Value::Number(number(0))),
            "parseFloat" | "parseInt" => {
                let text = text(0);
                let end = text.trim().find(|c: char| !c.is_ascii_digit() && !(matches!(c, '.' | '-') && name == "parseFloat")).unwrap_or(text.trim().len());
                let n = text.trim()[..end].parse().unwrap_or(f64::NAN);
                return Some(Value::Number(if name == "parseInt" { f64::trunc(n) } else { n }));
            }
            "isNaN" => return Some(Value::True(number(0).is_nan())),
            // With a comma for the point as well.
            "AFMakeNumber" => {
                let n = all.first()?;
                let n = if let Value::Text(t) = n { number_in(&t.replacen(',', ".", 1)) } else { n.number() };
                return Some(Value::Number(if n.is_nan() { 0.0 } else { n }));
            }
            _ if self.idle => return done,
            "AFSimple_Calculate" => {
                let names: Vec<String> = match all.get(1)? {
                    Value::List(all) => all.iter().map(Value::text).collect(),
                    one => one.text().split(',').map(|n| n.trim().to_string()).collect(),
                };
                let found: Vec<String> = names.iter().flat_map(|n| (self.fields)(n)).collect();
                self.value = Value::Number(simple(&text(0), &found)?);
            }
            "AFNumber_Format" | "AFPercent_Format" => {
                let percent = name == "AFPercent_Format";
                let style = NumberStyle {
                    decimals: whole(0).clamp(0, 10) as usize,
                    separators: whole(1),
                    brackets: !percent && matches!(whole(2), 2 | 3),
                    currency: if percent { String::new() } else { text(4) },
                    before: is(5),
                    percent,
                };
                let value = self.value.text();
                if !value.trim().is_empty() {
                    let n = Some(number_in(&value)).filter(|n| n.is_finite()).or_else(|| style.read(&value));
                    self.value = n.map_or(Value::Text(value), |n| Value::Text(style.write(n)));
                }
                self.style = Some(style);
            }
            "AFDate_FormatEx" | "AFDate_Format" => {
                const FORMATS: [&str; 12] = [
                    "m/d", "m/d/yy", "mm/dd/yy", "mm/yy", "d-mmm", "d-mmm-yy", "dd-mmm-yy", "yy-mm-dd", "mmm-yy", "mmmm-yy", "mmm d, yyyy",
                    "mmmm d, yyyy",
                ];
                let format = if name == "AFDate_FormatEx" { text(0) } else { FORMATS.get(whole(0) as usize)?.to_string() };
                if let Some(date) = read_date(&self.value.text(), &format).and_then(|d| write_date(d, &format)) {
                    self.value = Value::Text(date);
                }
            }
            "AFSpecial_Format" => {
                if let Some(new) = special(&self.value.text(), whole(0)) {
                    self.value = Value::Text(new);
                }
            }
            "AFRange_Validate" => {
                let n = self.value.number();
                let (low, high) = (is(0).then(|| number(1)), is(2).then(|| number(3)));
                if !self.value.text().trim().is_empty() && (low.is_some_and(|l| n < l) || high.is_some_and(|h| n > h)) {
                    self.refused = Some(match (low, high) {
                        (Some(l), Some(h)) => format!("it has to be from {} to {}", number_text(l), number_text(h)),
                        (Some(l), None) => format!("it has to be at least {}", number_text(l)),
                        (_, h) => format!("it has to be at most {}", number_text(h.unwrap_or(0.0))),
                    });
                }
            }
            // For each key, which is checked at the end instead.
            "AFNumber_Keystroke" | "AFPercent_Keystroke" | "AFDate_KeystrokeEx" | "AFDate_Keystroke" | "AFSpecial_Keystroke" => {}
            _ => return None,
        }
        done
    }
}

fn calculate(sign: &str, a: &Value, b: &Value) -> Option<Value> {
    if matches!(a, Value::Field(_) | Value::List(_)) || matches!(b, Value::Field(_) | Value::List(_)) {
        return None;
    }
    let texts = matches!((a, b), (Value::Text(_), Value::Text(_)));
    let (x, y) = (a.number(), b.number());
    Some(match sign {
        "+" if matches!(a, Value::Text(_)) || matches!(b, Value::Text(_)) => Value::Text(a.text() + &b.text()),
        "+" => Value::Number(x + y),
        "-" => Value::Number(x - y),
        "*" => Value::Number(x * y),
        "/" => Value::Number(x / y),
        "%" => Value::Number(x % y),
        "==" => Value::True(if texts { a == b } else { x == y }),
        "!=" => Value::True(if texts { a != b } else { x != y }),
        "===" => Value::True(a == b),
        "!==" => Value::True(a != b),
        "<" => Value::True(if texts { a.text() < b.text() } else { x < y }),
        ">" => Value::True(if texts { a.text() > b.text() } else { x > y }),
        "<=" => Value::True(if texts { a.text() <= b.text() } else { x <= y }),
        ">=" => Value::True(if texts { a.text() >= b.text() } else { x >= y }),
        "&&" => if a.is_true() { b.clone() } else { a.clone() },
        "||" => if a.is_true() { a.clone() } else { b.clone() },
        _ => return None,
    })
}

/// The sum and the like of what fields say. Those with nothing in them count as 0, other than for the least and the most.
fn simple(what: &str, fields: &[String]) -> Option<f64> {
    let number = |t: &String| Some(number_in(&t.replacen(',', ".", 1))).filter(|n| n.is_finite()).unwrap_or(0.0);
    let all: Vec<f64> = fields.iter().map(number).collect();
    let filled = || fields.iter().filter(|t| !t.trim().is_empty()).map(number);
    Some(match what {
        "SUM" => all.iter().sum(),
        "PRD" => if all.is_empty() { 0.0 } else { all.iter().product() },
        "AVG" => if all.is_empty() { 0.0 } else { all.iter().sum::<f64>() / all.len() as f64 },
        "MIN" => filled().reduce(f64::min).unwrap_or(0.0),
        "MAX" => filled().reduce(f64::max).unwrap_or(0.0),
        _ => return None,
    })
}

/// A field without others below it.
struct Leaf {
    name: String,
    num: u32,
    dict: Dict,
}

impl Document {
    /// The script of a field for one of its events: `K` for keys, `F` for its look, `V` to check it and `C` to calculate it.
    fn script(&self, widget: &Dict, event: &str) -> Option<String> {
        let mut now = widget.clone();
        for _ in 0..DEEPEST {
            let actions = self.file.get(&now, "AA");
            if let Some(action) = actions.dict().map(|a| self.file.get(a, event))
                && let Some(action) = action.dict()
            {
                let script = self.form_text(&self.file.get(action, "JS"));
                return Some(script).filter(|s| !s.trim().is_empty() && s.len() < 100_000);
            }
            now = self.file.get(&now, "Parent").dict().cloned()?;
        }
        None
    }

    /// What a field shows for its value, as its form wants it.
    pub(crate) fn formatted(&self, widget: &Dict, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let run = self.script(widget, "F").and_then(|s| Run::new(&s, text, &|_| vec![])?.all());
        run.map_or(text.into(), |r| r.value.text())
    }

    /// What is stored for something typed, or why it is not allowed.
    fn checked(&self, widget: &Dict, text: &str) -> Result<String, Error> {
        let mut text = text.to_string();
        if text.trim().is_empty() {
            return Ok(text);
        }
        let style = self.script(widget, "F").and_then(|s| Run::new(&s, "", &|_| vec![])?.all()?.style);
        if let Some(style) = style {
            // Numbers are stored the same everywhere, as other fields calculate with them.
            text = number_text(style.read(&text).ok_or_else(|| Error("only a number can go here".into()))?);
        }
        let refused = self.script(widget, "V").and_then(|s| Run::new(&s, &text, &|_| vec![])?.all()?.refused);
        refused.map_or(Ok(text), |why| Err(Error(why)))
    }

    /// A version with something else in a field, on every page that shows it, and in what is calculated from it.
    pub fn fill(&self, page: usize, id: usize, fill: Fill) -> Result<Document, Error> {
        let text;
        let fill = match fill {
            Fill::Text(typed) => {
                let widget = self.file.pages.get(page).and_then(|p| Some(self.file.resolve(self.file.get(&p.dict, "Annots").array()?.get(id)?)));
                text = match widget.as_ref().and_then(Object::dict) {
                    Some(widget) => self.checked(widget, typed)?,
                    None => typed.into(),
                };
                Fill::Text(&text)
            }
            other => other,
        };
        let new = self.fill_in(page, id, fill, false)?;
        Ok(new.calculated().unwrap_or(new))
    }

    fn leaves(&self) -> Vec<Leaf> {
        let mut all = vec![];
        let mut seen = HashSet::new();
        let fields = self.form().dict().map(|f| self.file.get(f, "Fields")).unwrap_or_default();
        let mut open: Vec<(Object, String, usize)> = fields.array().unwrap_or_default().iter().rev().map(|f| (f.clone(), String::new(), 0)).collect();
        while let Some((field, above, depth)) = open.pop() {
            let Object::Ref(num, _) = field else { continue };
            if depth > DEEPEST || !seen.insert(num) {
                continue;
            }
            let Some(dict) = self.file.object(num).dict().cloned() else { continue };
            let own = self.form_text(&self.file.get(&dict, "T"));
            let name = if above.is_empty() || own.is_empty() { above + &own } else { format!("{above}.{own}") };
            let kids = self.file.get(&dict, "Kids");
            let named = |k: &&Object| self.file.resolve(k).dict().is_some_and(|k| k.has("T"));
            let below: Vec<Object> = kids.array().unwrap_or_default().iter().filter(named).cloned().collect();
            if below.is_empty() {
                all.push(Leaf { name, num, dict });
            } else {
                open.extend(below.into_iter().rev().map(|k| (k, name.clone(), depth + 1)));
            }
        }
        all
    }

    /// With everything that is calculated from other fields. None if there is nothing new.
    fn calculated(&self) -> Option<Document> {
        let leaves = self.leaves();
        let mut scripts: BTreeMap<u32, (usize, String)> =
            leaves.iter().enumerate().filter_map(|(i, l)| Some((l.num, (i, self.script(&l.dict, "C")?)))).collect();
        if scripts.is_empty() {
            return None;
        }
        // The form says in which order, as sums can be part of others.
        let order = self.form().dict().map(|f| self.file.get(f, "CO")).unwrap_or_default();
        let order = order.array().unwrap_or_default().iter().filter_map(|o| if let Object::Ref(num, _) = o { Some(*num) } else { None });
        let order: Vec<u32> = order.chain(leaves.iter().map(|l| l.num)).collect();
        let mut values: Vec<String> = leaves.iter().map(|l| self.form_text(&self.inherited(&l.dict, "V"))).collect();
        let mut new: Option<Document> = None;
        for num in order {
            let Some((i, script)) = scripts.remove(&num) else { continue };
            let find = |name: &str| -> Vec<String> {
                let below = format!("{name}.");
                let is = |l: &&(&Leaf, &String)| l.0.name == name || l.0.name.starts_with(&below);
                leaves.iter().zip(&values).collect::<Vec<_>>().iter().filter(is).map(|l| if l.1 == "Off" { String::new() } else { l.1.clone() }).collect()
            };
            let Some(run) = Run::new(&script, &values[i], &find).and_then(Run::all) else { continue };
            let value = match &run.value {
                Value::Number(n) => number_text(*n),
                Value::Text(t) if t == "NaN" => String::new(),
                other => other.text(),
            };
            if value == values[i] {
                continue;
            }
            let now = new.as_ref().unwrap_or(self);
            let shown = now.places_of(num, &leaves[i].dict);
            let place = now.file.pages.iter().enumerate().find_map(|(page, p)| {
                let list = now.file.get(&p.dict, "Annots");
                let id = list.array()?.iter().position(|a| matches!(a, Object::Ref(n, _) if shown.contains(n)))?;
                Some((page, id))
            });
            let Some((page, id)) = place else { continue };
            if !now.form_fields(page).iter().any(|f| f.id == id && matches!(f.input, Input::Text { .. })) {
                continue;
            }
            if let Ok(next) = now.fill_in(page, id, Fill::Text(&value), true) {
                values[i] = value;
                new = Some(next);
            }
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(script: &str, value: &str) -> Option<String> {
        let fields = |name: &str| match name {
            "a" => vec!["2".to_string()],
            "b" => vec!["3.5".into()],
            "empty" => vec![String::new()],
            "all" => vec!["1".into(), "".into(), "5".into()],
            _ => vec![],
        };
        Some(Run::new(script, value, &fields)?.all()?.value.text())
    }

    #[test]
    fn numbers_look_as_asked() {
        let format = |arguments: &str, value: &str| run(&format!("AFNumber_Format({arguments});"), value).unwrap();
        assert_eq!(format("2, 0, 0, 0, \"\", true", "1234567.891"), "1,234,567.89");
        assert_eq!(format("2, 2, 0, 0, \" \\u20ac\", false", "-1234.5"), "-1.234,50 \u{20ac}");
        assert_eq!(format("2, 0, 2, 0, \"$\", true", "-12"), "($12.00)");
        assert_eq!(format("0, 4, 0, 0, \"\", true", "1234.5"), "1'235");
        assert_eq!(format("2, 1, 0, 0, \"\", true", "1.005"), "1.01");
        assert_eq!(format("2, 0, 0, 0, \"\", true", "-0.001"), "0.00");
        assert_eq!(format("2, 0, 0, 0, \"\", true", "none"), "none");
        assert_eq!(run("AFPercent_Format(1, 1);", "0.256").unwrap(), "25.6%");
    }

    #[test]
    fn reads_what_people_type() {
        let style = |separators, currency: &str| NumberStyle { decimals: 2, separators, brackets: false, currency: currency.into(), before: true, percent: false };
        let read = |separators, text: &str| style(separators, "\u{a3}").read(text);
        assert_eq!(read(0, "1,234.5"), Some(1234.5));
        assert_eq!(read(0, "\u{a3}1,234"), Some(1234.0));
        assert_eq!(read(0, "12,5"), Some(12.5));
        assert_eq!(read(2, "1.234,5"), Some(1234.5));
        assert_eq!(read(2, "1.234"), Some(1234.0));
        assert_eq!(read(2, "12.5"), Some(12.5));
        assert_eq!((read(1, "(5)"), read(1, "- 5"), read(1, "0.125")), (Some(-5.0), Some(-5.0), Some(0.125)));
        assert_eq!((read(1, "five"), read(1, ""), read(1, "1.2.3")), (None, None, None));
    }

    #[test]
    fn dates_and_other_formats() {
        let date = |format: &str, value: &str| run(&format!("AFDate_FormatEx('{format}');"), value).unwrap();
        assert_eq!(date("dd/mm/yyyy", "3.2.26"), "03/02/2026");
        assert_eq!(date("mm/dd/yyyy", "3/2/1999"), "03/02/1999");
        assert_eq!(date("dddd d mmmm yyyy", "2026-12-29"), "Tuesday 29 December 2026");
        assert_eq!(date("d-mmm-yy", "5 March 2024"), "5-Mar-24");
        assert_eq!((date("dd/mm/yyyy", "31/2/2026"), date("HH:MM", "5:10")), ("31/2/2026".into(), "5:10".into()));
        assert_eq!(run("AFSpecial_Format(2);", "555 123 4567").unwrap(), "(555) 123-4567");
        assert_eq!(run("AFSpecial_Format(3);", "12").unwrap(), "12");
    }

    #[test]
    fn calculates_formulas() {
        let is = |script: &str, value: &str| assert_eq!(run(script, "").as_deref(), Some(value), "{script}");
        is("AFSimple_Calculate(\"SUM\", new Array (\"a\", \"b\", \"empty\"));", "5.5");
        is("AFSimple_Calculate('PRD', 'a, b')", "7");
        is("AFSimple_Calculate('AVG', ['all'])", "2");
        is("AFSimple_Calculate('MIN', ['all'])", "1");
        is("event.value = this.getField('a').value * getField(\"b\").value - 1;", "6");
        is("/** BVCALC a+b EVCALC **/ event.value=AFMakeNumber(getField(\"a\").value)+AFMakeNumber(getField(\"empty\").value)", "2");
        is("var x = getField('a').value; x += 1 // more\n if (x > 2 && x != 5) { event.value = (x / 3).toFixed(2) } else event.value = 'no';", "1.00");
        is("event.value = 0.1 + 0.2", "0.3");
        is("if (getField('empty').value == '') event.value = ''; else event.value = nonsense;", "");
        is("event.value = Math.round(getField('b').value) + -(2)", "2");
    }

    #[test]
    fn leaves_out_what_it_does_not_know() {
        for script in ["app.alert('hi')", "for (;;) {}", "event.value = this.info.Title", "while(1);", "event.value = (", "\"open", "{", "event.value = getField('missing').value", "x"] {
            assert_eq!(run(script, "1"), None, "{script}");
        }
        assert_eq!(run(&"(".repeat(100_000), ""), None);
        assert_eq!(run(&"-".repeat(100_000), ""), None);
        assert_eq!(run(&"{".repeat(100_000), ""), None);
    }

    /// An invoice: two lines with an amount and a price, their sums, and the sum of these with tax.
    fn invoice() -> Document {
        let action = |script: &str| format!("<</S/JavaScript/JS({})>>", script.replace('(', "\\(").replace(')', "\\)"));
        let money = action("AFNumber_Format(2, 0, 0, 0, \"$\", true);");
        let field = |num: usize, name: &str, extra: &str| {
            format!("{num} 0 obj <</Type/Annot/Subtype/Widget/FT/Tx/T({name})/Rect[10 {} 110 {}]{extra}>> endobj\n", num * 20, num * 20 + 15)
        };
        let product = |i: usize| action(&format!("event.value = getField(\"count{i}\").value * getField(\"price{i}\").value;"));
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[4 0 R 5 0 R 6 0 R 7 0 R 8 0 R 9 0 R 10 0 R 11 0 R]\
             /DA(/Helv 10 Tf 0 g)/CO[10 0 R 6 0 R 9 0 R 11 0 R]>>>> endobj\n\
             2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]/Annots[4 0 R 5 0 R 6 0 R 7 0 R 8 0 R 9 0 R 10 0 R 11 0 R]>> endobj\n{}{}{}{}{}{}{}{}\
             trailer <</Root 1 0 R/Size 12>>",
            field(4, "count1", &format!("/AA<</V{}>>", action("AFRange_Validate(true, 0, true, 100);"))),
            field(5, "price1", &format!("/AA<</F{money}>>")),
            field(6, "line1", &format!("/Ff 1/AA<</C{}/F{money}>>", product(1))),
            field(7, "count2", ""),
            field(8, "price2", &format!("/AA<</F{money}>>")),
            field(9, "line2", &format!("/Ff 1/AA<</C{}/F{money}>>", product(2))),
            field(10, "never", &format!("/AA<</C{}>>", action("app.alert(\"x\");"))),
            field(11, "total", &format!("/Ff 1/AA<</C{}/F{money}>>", action("AFSimple_Calculate(\"SUM\", new Array(\"line1\", \"line2\"));"))),
        );
        Document::open(file.into_bytes()).unwrap()
    }

    #[test]
    fn a_form_adds_itself_up() {
        let form = invoice();
        let said = |d: &Document, id: usize| d.form_fields(0)[id].text.clone();
        let filled = form.fill(0, 0, Fill::Text("3")).unwrap().fill(0, 1, Fill::Text("$1,200.50")).unwrap();
        // The value is plain, and only what shows is formatted.
        assert_eq!((said(&filled, 1), said(&filled, 2), said(&filled, 7)), ("1200.5".into(), "3601.5".into(), "3601.5".into()));
        let filled = filled.fill(0, 3, Fill::Text("2")).unwrap().fill(0, 4, Fill::Text("0.25")).unwrap();
        let filled = Document::open(filled.save()).unwrap();
        assert_eq!((said(&filled, 5), said(&filled, 7)), ("0.5".into(), "3602".into()));
        let text: String = filled.text(0).unwrap().iter().map(|c| c.text.clone()).collect();
        assert!(text.contains("$3,602.00") || !text.contains("3602"), "{text}");
        // Nobody can type in the sum, letters where a number goes, or too large a number.
        assert!(filled.fill(0, 7, Fill::Text("1")).is_err());
        assert_eq!(filled.fill(0, 1, Fill::Text("much")).err().unwrap().0, "only a number can go here");
        assert_eq!(filled.fill(0, 0, Fill::Text("101")).err().unwrap().0, "it has to be from 0 to 100");
        // Taking a number out counts as nothing.
        assert_eq!(said(&filled.fill(0, 1, Fill::Text("")).unwrap(), 7), "0.5");
    }
}
