//! Stream filters. Damaged data decodes as far as it can.
use crate::object::Dict;
use crate::parser::{hex_digit, is_space};

/// Refuse to inflate a single stream past this size.
const MAX_OUTPUT: usize = 1 << 29;

/// Inflates in fixed chunks, so that damaged data still gives everything before the damage.
fn inflate(data: &[u8], zlib: bool) -> Vec<u8> {
    use miniz_oxide::inflate::core::{DecompressorOxide, TINFL_LZ_DICT_SIZE, decompress, inflate_flags::*};
    use miniz_oxide::inflate::TINFLStatus;
    let flags = TINFL_FLAG_IGNORE_ADLER32 | if zlib { TINFL_FLAG_PARSE_ZLIB_HEADER } else { 0 };
    let mut state = DecompressorOxide::new();
    let mut window = vec![0u8; TINFL_LZ_DICT_SIZE];
    let mut out = Vec::with_capacity(data.len().saturating_mul(4).min(MAX_OUTPUT));
    let (mut read, mut at) = (0, 0);
    while out.len() < MAX_OUTPUT {
        let (status, used, written) = decompress(&mut state, &data[read..], &mut window, at, flags);
        read += used;
        out.extend_from_slice(&window[at..at + written]);
        at = (at + written) % TINFL_LZ_DICT_SIZE;
        if status != TINFLStatus::HasMoreOutput {
            break;
        }
    }
    out
}

pub fn flate(data: &[u8]) -> Vec<u8> {
    let out = inflate(data, true);
    if !out.is_empty() || data.len() < 2 {
        return out;
    }
    // Skip stray line ends, or a bad header with usable data behind it.
    let start = data.iter().position(|b| !matches!(b, b'\r' | b'\n')).unwrap_or(0);
    if start > 0 { inflate(&data[start..], true) } else { inflate(&data[2..], false) }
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

pub fn run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&n) = data.get(i) {
        i += 1;
        if n < 128 {
            let end = (i + n as usize + 1).min(data.len());
            out.extend(&data[i..end]);
            i = end;
        } else if n > 128 {
            let Some(&b) = data.get(i) else { break };
            out.extend(std::iter::repeat_n(b, 257 - n as usize));
            i += 1;
        } else {
            break;
        }
    }
    out
}

/// Undoes the PNG or TIFF predictor described by `params`.
pub fn unpredict(data: Vec<u8>, params: &Dict) -> Vec<u8> {
    let get = |k, d| params.raw(k).int().unwrap_or(d).clamp(1, 1 << 24) as usize;
    let predictor = get("Predictor", 1);
    if predictor < 2 {
        return data;
    }
    let (colors, bits, columns) = (get("Colors", 1).min(64), get("BitsPerComponent", 8).min(16), get("Columns", 1));
    let bpp = (colors * bits).div_ceil(8);
    let row = (colors * bits * columns).div_ceil(8);
    if predictor == 2 {
        let mut data = data;
        for line in data.chunks_mut(row) {
            match bits {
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
                _ => {
                    let mask = (1u8 << bits) - 1;
                    let mut left = vec![0u8; colors];
                    for i in 0..columns * colors {
                        let (byte, shift) = (i * bits / 8, 8 - bits - i * bits % 8);
                        let Some(b) = line.get_mut(byte) else { break };
                        let v = (*b >> shift & mask).wrapping_add(left[i % colors]) & mask;
                        *b = *b & !(mask << shift) | v << shift;
                        left[i % colors] = v;
                    }
                }
            }
        }
        return data;
    }
    let mut out = Vec::with_capacity(data.len());
    let mut above = vec![0u8; row];
    let mut line = vec![0u8; row];
    for chunk in data.chunks(row + 1) {
        let kind = chunk[0];
        line.fill(0);
        line[..chunk.len() - 1].copy_from_slice(&chunk[1..]);
        for i in 0..row {
            let a = if i >= bpp { line[i - bpp] } else { 0 };
            let b = above[i];
            let c = if i >= bpp { above[i - bpp] } else { 0 };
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
        out.extend_from_slice(&line);
        std::mem::swap(&mut above, &mut line);
    }
    out
}
