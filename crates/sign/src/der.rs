//! Just enough of DER, the format of certificates and signatures, to write and read signatures.

pub const SEQUENCE: u8 = 0x30;
pub const SET: u8 = 0x31;
pub const OCTETS: u8 = 0x04;
pub const INTEGER: u8 = 0x02;
pub const OID: u8 = 0x06;

pub fn value(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    match content.len() {
        n if n < 128 => out.push(n as u8),
        n => {
            let bytes: Vec<u8> = n.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect();
            out.push(0x80 | bytes.len() as u8);
            out.extend(bytes);
        }
    }
    out.extend(content);
    out
}

pub fn group(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    value(tag, &parts.concat())
}

/// A set, whose members have to be in order.
pub fn set(tag: u8, mut parts: Vec<Vec<u8>>) -> Vec<u8> {
    parts.sort();
    value(tag, &parts.concat())
}

/// One value: its tag, its content, and all of its bytes.
#[derive(Clone, Copy)]
pub struct Value<'a> {
    pub tag: u8,
    pub content: &'a [u8],
    pub all: &'a [u8],
}

/// Reads values one after the other. Also takes the lengths that end with two zero bytes, which some programs write.
#[derive(Clone, Copy)]
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn next(&mut self) -> Option<Value<'a>> {
        self.read(0)
    }

    fn read(&mut self, depth: usize) -> Option<Value<'a>> {
        let data = self.0;
        let (tag, first) = (*data.first()?, *data.get(1)? as usize);
        let (start, length) = match first {
            0x80 => {
                if depth > 16 {
                    return None;
                }
                let mut inner = Reader(&data[2..]);
                while !inner.0.starts_with(&[0, 0]) {
                    inner.read(depth + 1)?;
                }
                let end = data.len() - inner.0.len();
                self.0 = &inner.0[2..];
                return Some(Value { tag, content: &data[2..end], all: &data[..end + 2] });
            }
            n if n < 0x80 => (2, n),
            n => {
                let count = n - 0x80;
                let bytes = data.get(2..2 + count).filter(|_| count <= 4)?;
                (2 + count, bytes.iter().fold(0, |n, b| n << 8 | *b as usize))
            }
        };
        let end = start.checked_add(length)?;
        let content = data.get(start..end)?;
        self.0 = &data[end..];
        Some(Value { tag, content, all: &data[..end] })
    }

    /// The next value if it has this tag.
    pub fn take(&mut self, tag: u8) -> Option<Value<'a>> {
        if self.0.first() != Some(&tag) {
            return None;
        }
        self.next()
    }
}

impl<'a> Value<'a> {
    pub fn inside(&self) -> Reader<'a> {
        Reader(self.content)
    }

    /// Octets, which can be in several parts.
    pub fn octets(&self) -> Vec<u8> {
        if self.tag & 0x20 == 0 {
            return self.content.to_vec();
        }
        let (mut out, mut parts) = (vec![], self.inside());
        while let Some(part) = parts.next() {
            out.extend(part.content);
        }
        out
    }
}
