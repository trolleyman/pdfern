//! Device independent bitmaps, the pictures made of pixels in WMF, EMF and BMP files.
use super::Bytes;
use crate::theme::Rgb;
use krilla::image::Image;

/// How many pixels all pictures of one file can have.
pub const MOST_PIXELS: u64 = 1 << 26;

/// The same for each packed one, as a few bytes could be a huge picture.
const MOST_PACKED: u64 = 1 << 24;

/// Red, green, blue and how opaque it is for each pixel, from the top left.
#[derive(Clone)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct Dib {
    /// How opaque they are only means something for a few commands, so each reader of these has to look at it.
    pub pixels: Pixels,
    /// Whether the file has the lowest row first. Some commands count rows from there.
    pub upwards: bool,
}

/// Reads a bitmap from its header, and its pixels, which come right after the header and the colours if they are not given.
/// `palette` is for the rare ones that have numbers of the palette in the place of colours. `left` is how many pixels are allowed.
pub fn read(info: &[u8], bits: Option<&[u8]>, palette: &[Rgb], left: &mut u64) -> Option<Dib> {
    let head = Bytes(info);
    let size = head.u32(0)? as usize;
    let old = size == 12;
    if !old && !(40..=1024).contains(&size) {
        return None;
    }
    let (width, height, depth) = if old {
        (head.u16(4)? as i64, head.u16(6)? as i64, head.u16(10)?)
    } else {
        (head.i32(4)? as i64, head.i32(8)? as i64, head.u16(14)?)
    };
    let kind = if old { 0 } else { head.u32(16)? };
    let used = if old { 0 } else { head.u32(32)? as usize };
    let upwards = height > 0;
    let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height.unsigned_abs()).ok()?);
    let count = width as u64 * height as u64;
    let packed = matches!(kind, 1 | 2);
    if count == 0 || count > *left || packed && count > MOST_PACKED {
        return None;
    }

    // Which bits of a pixel are red, green, blue and how opaque it is.
    let mut masks = if depth == 16 { [0x7c00, 0x3e0, 0x1f, 0] } else { [0xff0000, 0xff00, 0xff, 0xff000000] };
    let mut after = size;
    if matches!(kind, 3 | 6) {
        for (i, mask) in masks.iter_mut().take(3).enumerate() {
            *mask = head.u32(40 + i * 4)?;
        }
        if size == 40 {
            after += if kind == 6 { 16 } else { 12 };
        }
    }
    let colors = if depth <= 8 && used == 0 { 1 << depth } else { used.min(if depth <= 8 { 1 << depth } else { 1 << 16 }) };
    let mut table: Vec<Rgb> = vec![];
    let each = match (old, palette.is_empty()) {
        (_, false) => 2,
        (true, _) => 3,
        _ => 4,
    };
    if depth <= 8 {
        for at in (0..colors).map(|i| after + i * each) {
            let color = match each {
                2 => head.u16(at).map(|i| palette.get(i as usize).copied().unwrap_or_default()),
                _ => head.get::<3>(at).map(|[b, g, r]| [r, g, b]),
            };
            table.push(color.unwrap_or_default());
        }
    }
    let bits = bits.or_else(|| info.get(after + colors * each..))?;

    let unpacked;
    let (bits, depth) = if packed {
        unpacked = unpack(bits, kind == 2, width as usize, height as usize);
        (&unpacked[..], 8)
    } else {
        (bits, depth)
    };
    if !matches!((kind, depth), (0..=2, 1 | 4 | 8 | 16 | 24 | 32) | (3 | 6, 16 | 32)) {
        return None;
    }
    let row = if packed { width as usize } else { (width as usize * depth as usize).div_ceil(32) * 4 };
    // Half of a picture is better than none, but so much must be there that it can not be used to take all memory.
    if (bits.len() as u64) < row as u64 * height as u64 / 2 {
        return None;
    }
    *left -= count;
    let part = |pixel: u32, mask: u32| {
        let (shift, most) = (mask.trailing_zeros().min(31), mask.checked_shr(mask.trailing_zeros()).unwrap_or(0));
        if most == 0 { 255 } else { ((((pixel & mask) >> shift) as u64 * 255 + most as u64 / 2) / most as u64) as u8 }
    };
    let mut data = Vec::with_capacity(count as usize * 4);
    for y in 0..height as usize {
        let y = if upwards { height as usize - 1 - y } else { y };
        let line = Bytes(bits.get(y * row..).unwrap_or_default());
        for x in 0..width as usize {
            let index = match depth {
                1 => line.u8(x / 8).map(|b| b >> (7 - x % 8) & 1),
                4 => line.u8(x / 2).map(|b| if x % 2 == 0 { b >> 4 } else { b & 15 }),
                8 => line.u8(x),
                _ => None,
            };
            let pixel = match depth {
                1..=8 => index.map(|i| table.get(i as usize).copied().unwrap_or_default()).map(|[r, g, b]| [r, g, b, 255]),
                16 => line.u16(x * 2).map(|p| p as u32).map(|p| [part(p, masks[0]), part(p, masks[1]), part(p, masks[2]), 255]),
                24 => line.get(x * 3).map(|[b, g, r]| [r, g, b, 255]),
                _ => line.u32(x * 4).map(|p| masks.map(|m| part(p, m))),
            };
            data.extend(pixel.unwrap_or([255; 4]));
        }
    }
    Some(Dib { pixels: Pixels { width, height, data }, upwards })
}

/// Unpacks the numbers of colours of a picture where repeated ones are counted (RLE), in rows without gaps.
fn unpack(data: &[u8], half: bool, width: usize, height: usize) -> Vec<u8> {
    let mut all = vec![0; width * height];
    let (mut x, mut y, mut at) = (0, 0, 0);
    let mut put = |x: &mut usize, y: usize, value: u8| {
        if *x < width && y < height {
            all[y * width + *x] = value;
        }
        *x += 1;
    };
    let nibble = |value: u8, i: usize| if i % 2 == 0 { value >> 4 } else { value & 15 };
    while let (Some(&count), Some(&value)) = (data.get(at), data.get(at + 1)) {
        at += 2;
        match (count, value) {
            (0, 0) => (x, y) = (0, y + 1),
            (0, 1) => break,
            (0, 2) => {
                let (Some(&right), Some(&up)) = (data.get(at), data.get(at + 1)) else { break };
                (x, y) = (x + right as usize, y + up as usize);
                at += 2;
            }
            (0, count) => {
                let count = count as usize;
                for i in 0..count {
                    let Some(&value) = data.get(at + if half { i / 2 } else { i }) else { break };
                    put(&mut x, y, if half { nibble(value, i) } else { value });
                }
                let length = if half { count.div_ceil(2) } else { count };
                at += length.next_multiple_of(2);
            }
            (count, value) => (0..count as usize).for_each(|i| put(&mut x, y, if half { nibble(value, i) } else { value })),
        }
    }
    all
}

impl Pixels {
    pub fn image(self) -> Image {
        Image::from_rgba8(self.data, self.width, self.height)
    }

    pub fn each(&mut self, mut change: impl FnMut(&mut [u8; 4])) {
        self.data.as_chunks_mut::<4>().0.iter_mut().for_each(&mut change);
    }

    pub fn opaque(mut self) -> Pixels {
        self.each(|p| p[3] = 255);
        self
    }

    /// Cuts out a part, given by its left, top, width and height, where the last two can be below 0 to flip it. Also gives where in
    /// that part the pixels are that there are: the left, top, right and bottom in a square with sides of 1.
    pub fn cut(self, [x, y, w, h]: [f64; 4]) -> Option<(Pixels, [f64; 4])> {
        let one = |from: f64, length: f64, all: u32| {
            let (low, high) = if length < 0.0 { (from + length, from) } else { (from, from + length) };
            let (first, last) = (low.max(0.0).floor(), high.min(all as f64).ceil());
            let place = |v: f64| if length < 0.0 { (high - v) / (high - low) } else { (v - low) / (high - low) };
            (last > first && high > low).then(|| (first as usize, last as usize, place(first), place(last)))
        };
        let (left, right, l, r) = one(x, w, self.width)?;
        let (top, bottom, t, b) = one(y, h, self.height)?;
        let (width, height) = ((right - left) as u32, (bottom - top) as u32);
        if (width, height) == (self.width, self.height) {
            return Some((self, [l, t, r, b]));
        }
        let row = self.width as usize * 4;
        let data = (top..bottom).flat_map(|y| &self.data[y * row + left * 4..y * row + right * 4]).copied().collect();
        Some((Pixels { width, height, data }, [l, t, r, b]))
    }
}
