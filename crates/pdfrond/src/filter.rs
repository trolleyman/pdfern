//! Stream filters. Damaged data decodes as far as it can.
use crate::object::Dict;
use crate::parser::{hex_digit, is_space};

/// Refuse to inflate a single stream past this size.
const MAX_OUTPUT: usize = 1 << 29;

/// Takes what a filter gives, a part at a time. It returns whether it wants more.
pub type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> bool;

/// Inflates in fixed chunks, so that damaged data still gives everything before the damage. Returns whether there was any.
fn inflate(data: &[u8], zlib: bool, sink: Sink) -> bool {
    use miniz_oxide::inflate::core::{DecompressorOxide, TINFL_LZ_DICT_SIZE, decompress, inflate_flags::*};
    use miniz_oxide::inflate::TINFLStatus;
    let flags = TINFL_FLAG_IGNORE_ADLER32 | if zlib { TINFL_FLAG_PARSE_ZLIB_HEADER } else { 0 };
    let mut state = DecompressorOxide::new();
    let mut window = vec![0u8; TINFL_LZ_DICT_SIZE];
    let (mut read, mut at, mut any) = (0, 0, false);
    loop {
        let (status, used, written) = decompress(&mut state, &data[read..], &mut window, at, flags);
        read += used;
        any |= written > 0;
        let more = written == 0 || sink(&window[at..at + written]);
        at = (at + written) % TINFL_LZ_DICT_SIZE;
        if status != TINFLStatus::HasMoreOutput || !more {
            return any;
        }
    }
}

pub fn flate_to(data: &[u8], sink: Sink) {
    if inflate(data, true, sink) || data.len() < 2 {
        return;
    }
    // Skip stray line ends, or a bad header with usable data behind it.
    let start = data.iter().position(|b| !matches!(b, b'\r' | b'\n')).unwrap_or(0);
    if start > 0 { inflate(&data[start..], true, sink) } else { inflate(&data[2..], false, sink) };
}

pub fn flate(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len().saturating_mul(4).min(MAX_OUTPUT));
    flate_to(data, &mut |part| {
        out.extend_from_slice(part);
        out.len() < MAX_OUTPUT
    });
    out
}

/// What newer files can use in place of deflate. Returns whether the data goes on to its end without damage.
pub fn brotli_to(data: &[u8], sink: Sink) -> bool {
    use std::io::Read;
    let mut reader = brotli_decompressor::Decompressor::new(data, 4096);
    let mut part = vec![0; 1 << 15];
    loop {
        match reader.read(&mut part) {
            Ok(0) => return true,
            Ok(count) if sink(&part[..count]) => {}
            _ => return false,
        }
    }
}

pub fn brotli(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len().saturating_mul(4).min(MAX_OUTPUT));
    brotli_to(data, &mut |part| {
        out.extend_from_slice(part);
        out.len() < MAX_OUTPUT
    });
    out
}

pub fn lzw(data: &[u8], early: bool) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    // Each entry is a range of `out`, so no string table is needed.
    let mut table: Vec<(usize, usize)> = Vec::new();
    let (mut bits, mut count, mut width) = (0u32, 0u32, 9u32);
    let mut previous: Option<(usize, usize)> = None;
    for &byte in data {
        bits = bits << 8 | byte as u32;
        count += 8;
        if count < width {
            continue;
        }
        count -= width;
        let code = (bits >> count & ((1 << width) - 1)) as usize;
        bits &= (1 << count) - 1;
        if code == 256 {
            table.clear();
            width = 9;
            previous = None;
            continue;
        }
        if code == 257 || out.len() > MAX_OUTPUT {
            break;
        }
        let start = out.len();
        if code < 256 {
            out.push(code as u8);
        } else if let Some(&(s, l)) = table.get(code - 258) {
            out.extend_from_within(s..s + l);
        } else if let (true, Some((s, l))) = (code - 258 == table.len(), previous) {
            out.extend_from_within(s..s + l);
            out.push(out[s]);
        } else {
            break;
        }
        if let Some((s, l)) = previous
            && table.len() < 4096 - 258
        {
            table.push((s, l + 1));
        }
        previous = Some((start, out.len() - start));
        // The entry for this code is only added next time round, hence the extra one.
        let next = table.len() + 258 + 1 + early as usize;
        width = if next > 2048 { 12 } else if next > 1024 { 11 } else if next > 512 { 10 } else { 9 };
    }
    out
}

pub fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let digits: Vec<u8> = data.iter().take_while(|b| **b != b'>').filter_map(|b| hex_digit(*b)).collect();
    digits.chunks(2).map(|c| c[0] << 4 | c.get(1).unwrap_or(&0)).collect()
}

pub fn ascii85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 4 / 5);
    let mut group = [0u32; 5];
    let mut n = 0;
    let data = data.strip_prefix(b"<~").unwrap_or(data);
    for &b in data {
        match b {
            b'z' if n == 0 => out.extend([0; 4]),
            b'!'..=b'u' => {
                group[n] = (b - b'!') as u32;
                n += 1;
                if n == 5 {
                    let v = group.iter().fold(0u32, |v, d| v.wrapping_mul(85).wrapping_add(*d));
                    out.extend(v.to_be_bytes());
                    n = 0;
                }
            }
            b'~' => break,
            b if is_space(b) => {}
            _ => {}
        }
    }
    if n > 1 {
        group[n..].fill(84);
        let v = group.iter().fold(0u32, |v, d| v.wrapping_mul(85).wrapping_add(*d));
        out.extend(&v.to_be_bytes()[..n - 1]);
    }
    out
}

pub fn run_length_to(data: &[u8], sink: Sink) {
    let mut i = 0;
    while let Some(&n) = data.get(i) {
        i += 1;
        let more = if n < 128 {
            let end = (i + n as usize + 1).min(data.len());
            let part = &data[i..end];
            i = end;
            sink(part)
        } else if n > 128 {
            let Some(&b) = data.get(i) else { break };
            i += 1;
            sink(&[b; 128][..257 - n as usize])
        } else {
            false
        };
        if !more {
            break;
        }
    }
}

pub fn run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    run_length_to(data, &mut |part| {
        out.extend_from_slice(part);
        true
    });
    out
}

/// Undoes a PNG or TIFF predictor, a row at a time.
pub struct Unpredict {
    png: bool,
    colors: usize,
    bits: usize,
    columns: usize,
    /// The bytes of a row, without the one that says how a PNG row is predicted.
    row: usize,
    above: Vec<u8>,
    /// The start of a row whose end did not come yet.
    waiting: Vec<u8>,
}

impl Unpredict {
    /// None if there is nothing to undo.
    pub fn new(params: &Dict) -> Option<Unpredict> {
        let get = |k, d| params.raw(k).int().unwrap_or(d).clamp(1, 1 << 24) as usize;
        let predictor = get("Predictor", 1);
        if predictor < 2 {
            return None;
        }
        let (colors, bits, columns) = (get("Colors", 1).min(64), get("BitsPerComponent", 8).min(16), get("Columns", 1));
        let row = (colors * bits * columns).div_ceil(8);
        // No real picture is that wide, but a damaged file can say so.
        if row > 1 << 26 {
            return None;
        }
        Some(Unpredict { png: predictor != 2, colors, bits, columns, row, above: vec![0; row], waiting: vec![] })
    }

    pub fn push(&mut self, mut data: &[u8], sink: Sink) -> bool {
        let whole = self.row + self.png as usize;
        while !data.is_empty() {
            let part = data.len().min(whole - self.waiting.len());
            self.waiting.extend_from_slice(&data[..part]);
            data = &data[part..];
            if self.waiting.len() == whole && !self.flush(sink) {
                return false;
            }
        }
        true
    }

    /// Gives a row that is not whole as well, if there is one.
    pub fn flush(&mut self, sink: Sink) -> bool {
        if self.waiting.is_empty() {
            return true;
        }
        let mut line = std::mem::take(&mut self.waiting);
        let more = if self.png {
            let kind = line.remove(0);
            line.resize(self.row, 0);
            self.png_row(kind, &mut line);
            std::mem::swap(&mut self.above, &mut line);
            sink(&self.above)
        } else {
            self.tiff_row(&mut line);
            sink(&line)
        };
        line.clear();
        self.waiting = line;
        more
    }

    fn tiff_row(&self, line: &mut [u8]) {
        let colors = self.colors;
        match self.bits {
            8 => {
                for i in colors..line.len() {
                    line[i] = line[i].wrapping_add(line[i - colors]);
                }
            }
            16 => {
                for i in (colors * 2..line.len().saturating_sub(1)).step_by(2) {
                    let a = u16::from_be_bytes([line[i], line[i + 1]]);
                    let b = u16::from_be_bytes([line[i - colors * 2], line[i - colors * 2 + 1]]);
                    line[i..i + 2].copy_from_slice(&a.wrapping_add(b).to_be_bytes());
                }
            }
            bits => {
                let mask = (1u8 << bits) - 1;
                let mut left = vec![0u8; colors];
                for i in 0..self.columns * colors {
                    let (byte, shift) = (i * bits / 8, 8 - bits - i * bits % 8);
                    let Some(b) = line.get_mut(byte) else { break };
                    let v = (*b >> shift & mask).wrapping_add(left[i % colors]) & mask;
                    *b = *b & !(mask << shift) | v << shift;
                    left[i % colors] = v;
                }
            }
        }
    }

    fn png_row(&self, kind: u8, line: &mut [u8]) {
        let bpp = (self.colors * self.bits).div_ceil(8);
        for i in 0..line.len() {
            let a = if i >= bpp { line[i - bpp] } else { 0 };
            let b = self.above[i];
            let c = if i >= bpp { self.above[i - bpp] } else { 0 };
            let add = match kind {
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                4 => {
                    let p = a as i32 + b as i32 - c as i32;
                    let (pa, pb, pc) = ((p - a as i32).abs(), (p - b as i32).abs(), (p - c as i32).abs());
                    if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                }
                _ => 0,
            };
            line[i] = line[i].wrapping_add(add);
        }
    }
}

/// Undoes the predictor described by `params`.
pub fn unpredict(data: Vec<u8>, params: &Dict) -> Vec<u8> {
    let Some(mut rows) = Unpredict::new(params) else { return data };
    let mut out = Vec::with_capacity(data.len());
    let mut keep = |row: &[u8]| {
        out.extend_from_slice(row);
        true
    };
    rows.push(&data, &mut keep);
    rows.flush(&mut keep);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::Object;

    #[test]
    fn brotli_gives_what_it_can() {
        let hello = [0x0b, 0x02, 0x80, b'h', b'e', b'l', b'l', b'o', 0x03];
        assert_eq!(brotli(&hello), b"hello");
        assert!(brotli_to(&hello, &mut |_| true));
        assert!(!brotli_to(&hello[..5], &mut |_| true), "a part is missing");
        assert!(brotli(b"\xff\xff\xff").is_empty());
    }

    #[test]
    fn parts_give_the_same_as_everything_at_once() {
        for predictor in [2, 12, 15] {
            let entries = [("Predictor", predictor), ("Colors", 3), ("Columns", 5)];
            let params = Dict(entries.into_iter().map(|(k, v)| (k.into(), Object::Int(v))).collect());
            // The last row is cut off.
            let data: Vec<u8> = (0..70u32).map(|i| if i % 16 == 0 { (i / 16 % 5) as u8 } else { (i * 37 % 251) as u8 }).collect();
            let whole = unpredict(data.clone(), &params);
            assert!(!whole.is_empty());
            let (mut rows, mut out) = (Unpredict::new(&params).unwrap(), vec![]);
            let mut keep = |row: &[u8]| {
                out.extend_from_slice(row);
                true
            };
            data.chunks(7).for_each(|part| {
                rows.push(part, &mut keep);
            });
            rows.flush(&mut keep);
            assert_eq!(out, whole, "{predictor}");
        }
        assert_eq!(run_length(&[2, 1, 2, 3, 254, 9, 128, 7]), [1, 2, 3, 9, 9, 9]);
    }
}
