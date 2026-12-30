//! Tokenising and object parsing, tolerant of malformed input.
use crate::object::{Dict, Object};
use std::sync::Arc;

/// What is nested deeper than this is left out.
const MAX_DEPTH: u32 = 256;

pub fn is_space(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}
pub fn is_delim(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

pub enum Item<'a> {
    Obj(Object),
    /// An operator or structural keyword.
    Word(&'a [u8]),
    /// A stray closing bracket.
    Close,
    Eof,
}

#[derive(Clone)]
pub struct Parser<'a> {
    pub data: &'a [u8],
    pub pos: usize,
    /// Whether `1 0 R` is a reference. False inside content streams.
    refs: bool,
}

impl<'a> Parser<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Self {
        Parser { data, pos: pos.min(data.len()), refs: true }
    }
    pub fn content(data: &'a [u8]) -> Self {
        Parser { data, pos: 0, refs: false }
    }
    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    pub fn skip_space(&mut self) {
        while let Some(b) = self.peek() {
            if b == b'%' {
                while !matches!(self.peek(), None | Some(b'\n' | b'\r')) {
                    self.pos += 1;
                }
            } else if is_space(b) {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    /// Consumes `word` if it is next.
    pub fn eat(&mut self, word: &[u8]) -> bool {
        self.skip_space();
        let found = self.data[self.pos..].starts_with(word);
        if found {
            self.pos += word.len();
        }
        found
    }

    pub fn uint(&mut self) -> Option<u64> {
        self.skip_space();
        let start = self.pos;
        let mut value = 0u64;
        while let Some(b @ b'0'..=b'9') = self.peek() {
            value = value.checked_mul(10)?.checked_add((b - b'0') as u64)?;
            self.pos += 1;
        }
        (self.pos > start).then_some(value)
    }

    /// Parses `n g obj` and returns the number and generation.
    pub fn object_header(&mut self) -> Option<(u32, u16)> {
        let num = self.uint()?;
        let generation = self.uint()?;
        self.eat(b"obj").then_some((num.try_into().ok()?, generation.min(65535) as u16))
    }

    pub fn object(&mut self) -> Object {
        match self.item(0) {
            Item::Obj(o) => o,
            _ => Object::Null,
        }
    }

    pub fn next(&mut self) -> Item<'a> {
        self.item(0)
    }

    fn item(&mut self, depth: u32) -> Item<'a> {
        self.skip_space();
        let Some(b) = self.peek() else { return Item::Eof };
        match b {
            b'0'..=b'9' | b'+' | b'-' | b'.' => Item::Obj(self.number()),
            b'/' => Item::Obj(Object::Name(self.name())),
            b'(' => Item::Obj(self.string()),
            b'<' if self.data.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                Item::Obj(Object::Dict(Arc::new(self.dict(depth))))
            }
            b'<' => Item::Obj(self.hex_string()),
            b'[' => {
                self.pos += 1;
                let mut out = Vec::new();
                if depth < MAX_DEPTH {
                    loop {
                        match self.item(depth + 1) {
                            Item::Obj(o) => out.push(o),
                            Item::Close | Item::Eof => break,
                            Item::Word(w) if matches!(w, b"endobj" | b"endstream") => {
                                self.pos -= w.len();
                                break;
                            }
                            Item::Word(_) => {}
                        }
                    }
                } else {
                    self.skip_nested();
                }
                Item::Obj(Object::Array(Arc::new(out)))
            }
            b'>' => {
                self.pos += if self.data.get(self.pos + 1) == Some(&b'>') { 2 } else { 1 };
                Item::Close
            }
            b']' | b')' | b'{' | b'}' => {
                self.pos += 1;
                Item::Close
            }
            _ => {
                let start = self.pos;
                while self.peek().is_some_and(|b| !is_space(b) && !is_delim(b)) {
                    self.pos += 1;
                }
                match &self.data[start..self.pos] {
                    b"true" => Item::Obj(Object::Bool(true)),
                    b"false" => Item::Obj(Object::Bool(false)),
                    b"null" => Item::Obj(Object::Null),
                    word => Item::Word(word),
                }
            }
        }
    }

    /// Goes to the end of an array or dictionary, after its opening bracket.
    fn skip_nested(&mut self) {
        let mut open = 1;
        while open > 0 {
            self.skip_space();
            let Some(b) = self.peek() else { return };
            let double = self.data.get(self.pos + 1) == Some(&b);
            match b {
                b'(' => drop(self.string()),
                b'/' => drop(self.name()),
                b'<' if !double => drop(self.hex_string()),
                b'<' | b'[' => {
                    open += 1;
                    self.pos += if b == b'<' { 2 } else { 1 };
                }
                b'>' | b']' => {
                    open -= 1;
                    self.pos += if b == b'>' && double { 2 } else { 1 };
                }
                _ if [&b"endobj"[..], b"stream", b"endstream"].iter().any(|w| self.data[self.pos..].starts_with(w)) => return,
                _ => self.pos += 1,
            }
        }
    }

    /// Parses dictionary entries after the opening `<<`.
    fn dict(&mut self, depth: u32) -> Dict {
        let mut out = Dict::default();
        if depth >= MAX_DEPTH {
            self.skip_nested();
            return out;
        }
        loop {
            match self.item(depth + 1) {
                Item::Obj(Object::Name(key)) => {
                    let before = self.pos;
                    match self.item(depth + 1) {
                        Item::Obj(value) => {
                            out.0.insert(key, value);
                        }
                        Item::Word(w) if matches!(w, b"endobj" | b"stream" | b"endstream") => {
                            self.pos = before;
                            return out;
                        }
                        Item::Word(_) => {}
                        Item::Close | Item::Eof => return out,
                    }
                }
                Item::Obj(_) => {}
                Item::Word(w) if matches!(w, b"endobj" | b"stream" | b"endstream") => {
                    self.pos -= w.len();
                    return out;
                }
                Item::Word(_) => {}
                Item::Close | Item::Eof => return out,
            }
        }
    }

    /// Parses inline image entries up to and including `ID`.
    pub fn inline_dict(&mut self) -> Dict {
        let mut out = Dict::default();
        while let Item::Obj(key) = self.item(0) {
            if let (Object::Name(key), Item::Obj(value)) = (key, self.item(0)) {
                out.0.insert(key, value);
            }
        }
        out
    }

    fn number(&mut self) -> Object {
        let start = self.pos;
        let mut negative = false;
        while let Some(b @ (b'+' | b'-')) = self.peek() {
            negative |= b == b'-';
            self.pos += 1;
        }
        let (mut value, mut scale, mut real) = (0f64, 1f64, false);
        let mut int = Some(0i64);
        while let Some(b) = self.peek() {
            match b {
                b'0'..=b'9' if real => {
                    scale /= 10.0;
                    value += (b - b'0') as f64 * scale;
                }
                b'0'..=b'9' => {
                    let digit = (b - b'0') as i64;
                    value = value * 10.0 + digit as f64;
                    int = int.and_then(|i| i.checked_mul(10)?.checked_add(digit));
                }
                b'.' if !real => real = true,
                // Some writers emit things like `12.-34`; ignore the tail as Acrobat does.
                b'-' | b'.' => {
                    while matches!(self.peek(), Some(b'0'..=b'9' | b'-' | b'.')) {
                        self.pos += 1;
                    }
                    break;
                }
                _ => break,
            }
            self.pos += 1;
        }
        if real || int.is_none() {
            return Object::Real(if negative { -value } else { value });
        }
        let int = int.unwrap_or(0);
        if self.refs && !negative && self.data[start] != b'+' {
            let mut ahead = self.clone();
            if ahead.peek().is_some_and(is_space)
                && let Some(generation) = ahead.uint()
                && ahead.eat(b"R")
                && ahead.peek().is_none_or(|b| is_space(b) || is_delim(b))
                && let Ok(num) = u32::try_from(int)
            {
                self.pos = ahead.pos;
                return Object::Ref(num, generation.min(65535) as u16);
            }
        }
        Object::Int(if negative { -int } else { int })
    }

    fn name(&mut self) -> Arc<str> {
        self.pos += 1;
        let mut out = String::new();
        while let Some(b) = self.peek() {
            if is_space(b) || is_delim(b) {
                break;
            }
            self.pos += 1;
            if b == b'#'
                && let Some(hex) = self.data.get(self.pos..self.pos + 2)
                && let (Some(hi), Some(lo)) = (hex_digit(hex[0]), hex_digit(hex[1]))
            {
                self.pos += 2;
                out.push((hi << 4 | lo) as char);
            } else {
                out.push(b as char);
            }
        }
        out.into()
    }

    fn hex_string(&mut self) -> Object {
        self.pos += 1;
        let mut out = Vec::new();
        let mut high = None;
        while let Some(b) = self.peek() {
            self.pos += 1;
            if b == b'>' {
                break;
            }
            if let Some(d) = hex_digit(b) {
                match high.take() {
                    Some(h) => out.push(h << 4 | d),
                    None => high = Some(d),
                }
            }
        }
        out.extend(high.map(|h| h << 4));
        Object::Str(out.into())
    }

    fn string(&mut self) -> Object {
        self.pos += 1;
        let mut out = Vec::new();
        let mut nesting = 1;
        while let Some(b) = self.peek() {
            self.pos += 1;
            match b {
                b'(' => nesting += 1,
                b')' => {
                    nesting -= 1;
                    if nesting == 0 {
                        break;
                    }
                }
                b'\r' => {
                    if self.peek() == Some(b'\n') {
                        self.pos += 1;
                    }
                    out.push(b'\n');
                    continue;
                }
                b'\\' => {
                    let Some(e) = self.peek() else { break };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\n' => {}
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'0'..=b'7' => {
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                if let Some(d @ b'0'..=b'7') = self.peek() {
                                    v = v * 8 + (d - b'0') as u32;
                                    self.pos += 1;
                                }
                            }
                            out.push(v as u8);
                        }
                        other => out.push(other),
                    }
                    continue;
                }
                _ => {}
            }
            out.push(b);
        }
        Object::Str(out.into())
    }
}

pub fn hex_digit(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

pub fn find(data: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let first = *needle.first()?;
    let mut pos = from;
    loop {
        pos += data.get(pos..)?.iter().position(|b| *b == first)?;
        if data[pos..].starts_with(needle) {
            return Some(pos);
        }
        pos += 1;
    }
}
