//! Pictures of a page as files of their own: JPEG where it is stored as that, else PNG.
use super::frame::Frame;
use crate::collect::Image;
use crate::object::Dict;
use crate::{Document, image};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub data: Arc<Vec<u8>>,
    pub jpeg: bool,
    /// In pixels.
    pub size: (u32, u32),
    /// The part that shows: left, top, right and bottom as fractions.
    pub crop: [f32; 4],
    /// The text in it, for those who can not see it.
    pub about: String,
}

/// More dots to an inch do not make a difference on paper.
const FINE: f32 = 300.0 / 72.0;
/// For what is drawn with lines.
const DRAWN: f32 = 200.0 / 72.0;

/// Pictures that are used several times, such as a logo, by their number and size.
pub(crate) type Known = HashMap<(u32, u32, u32), Option<Picture>>;

/// A PNG of pixels with red, green, blue and opacity, which is not multiplied into the colours.
pub(crate) fn png(width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
    let opaque = rgba.chunks_exact(4).all(|p| p[3] == 255);
    let gray = opaque && rgba.chunks_exact(4).all(|p| p[0] == p[1] && p[1] == p[2]);
    let (kind, channels) = if gray { (0, 1) } else if opaque { (2, 3) } else { (6, 4) };
    let mut data = Vec::with_capacity((width * channels + 1) * height);
    let mut above = vec![0u8; width * channels];
    for row in rgba.chunks_exact(width * 4).take(height) {
        let line: Vec<u8> = row.chunks_exact(4).flat_map(|p| &p[..channels]).copied().collect();
        let left = |i: usize| if i < channels { 0 } else { line[i - channels] };
        let filters: [Vec<u8>; 3] = [
            line.clone(),
            line.iter().enumerate().map(|(i, v)| v.wrapping_sub(left(i))).collect(),
            line.iter().zip(&above).map(|(v, a)| v.wrapping_sub(*a)).collect(),
        ];
        // The usual guess: what has the smallest numbers gets the smallest.
        let cost = |l: &Vec<u8>| l.iter().map(|v| (*v as i8).unsigned_abs() as u64).sum::<u64>();
        let best = (0..3).min_by_key(|i| cost(&filters[*i])).unwrap_or(0);
        data.push(best as u8);
        data.extend_from_slice(&filters[best]);
        above = line;
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |name: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(name);
        out.extend(data);
        let sum = crc(&out[start..]);
        out.extend(sum.to_be_bytes());
    };
    let mut head = vec![];
    head.extend((width as u32).to_be_bytes());
    head.extend((height as u32).to_be_bytes());
    head.extend([8, kind, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&data, 6));
    chunk(b"IEND", &[]);
    out
}

fn crc(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|n| (0..8).fold(n as u32, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }))
    });
    !data.iter().fold(!0, |c, b| table[((c ^ *b as u32) & 255) as usize] ^ (c >> 8))
}

/// The size of a JPEG in pixels and how many colours it has.
fn jpeg_size(data: &[u8]) -> Option<(u32, u32, u8)> {
    let mut at = 2;
    loop {
        let [0xFF, marker, high, low] = *data.get(at..at + 4)? else { return None };
        if matches!(marker, 0xC0..=0xC2) {
            let f = data.get(at + 4..at + 10)?;
            return Some((u16::from_be_bytes([f[3], f[4]]) as u32, u16::from_be_bytes([f[1], f[2]]) as u32, f[5]));
        }
        at += 2 + u16::from_be_bytes([high, low]) as usize;
    }
}

impl Document {
    /// The data of a picture if it is a JPEG that any program shows as it should look.
    fn plain_jpeg(&self, image: &Image) -> Option<Picture> {
        let stream = image.object.stream()?;
        let dict: &Dict = &stream.dict;
        if ["SMask", "Mask", "Decode", "D"].iter().any(|k| !self.file.get(dict, k).is_null()) || image::is_stencil(&self.file, dict) {
            return None;
        }
        let space = self.file.get(dict, "ColorSpace");
        let sound = match space.name().or_else(|| space.array()?.first()?.name()) {
            Some("DeviceRGB" | "DeviceGray" | "CalRGB" | "CalGray" | "ICCBased") => true,
            Some(_) => false,
            None => space.is_null(),
        };
        let (data, codec) = self.file.decode_until_image(stream);
        let (codec, params) = codec?;
        if !sound || !matches!(codec.as_str(), "DCTDecode" | "DCT") || !data.starts_with(&[0xFF, 0xD8, 0xFF]) || params.has("ColorTransform") {
            return None;
        }
        let (width, height, colors) = jpeg_size(&data)?;
        let sound = matches!(colors, 1 | 3) && width > 0 && height > 0 && width.max(height) <= 8000;
        sound.then(|| Picture { data: data.into(), jpeg: true, size: (width, height), crop: [0.0, 0.0, 1.0, 1.0], about: String::new() })
    }

    /// A picture that lies upright on the page, at the size it has there in points.
    fn upright_picture(&self, image: &Image, size: (f32, f32), known: &mut Known) -> Option<Picture> {
        let target = (size.0 * FINE, size.1 * FINE);
        let stencil = image::is_stencil(&self.file, &image.object.stream()?.dict);
        let key = image.id.filter(|_| !stencil).map(|n| (n, target.0 as u32, target.1 as u32));
        if let Some(found) = key.and_then(|k| known.get(&k)) {
            return found.clone();
        }
        let decoded = || {
            let map = image::decode(&self.file, image.object.stream()?, &image.resources, image.color, target, false, &mut |_| {})?;
            let (width, height) = (map.width(), map.height());
            let mut rgba = map.take();
            for p in rgba.chunks_exact_mut(4).filter(|p| !matches!(p[3], 0 | 255)) {
                let alpha = p[3] as u32;
                p[..3].iter_mut().for_each(|v| *v = (*v as u32 * 255 / alpha).min(255) as u8);
            }
            let data = png(width as usize, height as usize, &rgba).into();
            Some(Picture { data, jpeg: false, size: (width, height), crop: [0.0, 0.0, 1.0, 1.0], about: String::new() })
        };
        let picture = self.plain_jpeg(image).or_else(decoded);
        if let Some(key) = key {
            known.insert(key, picture.clone());
        }
        picture
    }

    /// A picture on a page, and where it is on the page as it is read.
    pub(crate) fn picture_of(&self, page: usize, image: &Image, frame: &Frame, known: &mut Known) -> Option<(Picture, [f32; 4])> {
        let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)].map(|p| frame.point(crate::annotate::apply(image.ctm, p)));
        let [origin, right, up] = corners;
        let (w, h) = (right.0 - origin.0, origin.1 - up.1);
        let upright = (right.1 - origin.1).abs() < 0.02 * w.abs() && (up.0 - origin.0).abs() < 0.02 * h.abs() && w > 0.0 && h > 0.0;
        let whole = [origin.0, up.1, right.0, origin.1];
        let clip = frame.rect(image.clip);
        let seen = [whole[0].max(clip[0]), whole[1].max(clip[1]), whole[2].min(clip[2]), whole[3].min(clip[3])];
        if upright {
            if seen[2] - seen[0] < 1.0 || seen[3] - seen[1] < 1.0 {
                return None;
            }
            let mut picture = self.upright_picture(image, (w, h), known)?;
            let part = |v: f32, from: f32, size: f32| ((v - from) / size).clamp(0.0, 1.0);
            let crop = [part(seen[0], whole[0], w), part(seen[1], whole[1], h), part(seen[2], whole[0], w), part(seen[3], whole[1], h)];
            // Less than a hair is only rounding.
            let cut = crop[0] > 0.004 || crop[1] > 0.004 || crop[2] < 0.996 || crop[3] < 0.996;
            if cut {
                picture.crop = crop;
            }
            return Some((picture, if cut { seen } else { whole }));
        }
        let b = crate::annotate::bounds([(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|p| frame.point(crate::annotate::apply(image.ctm, p))));
        let seen = [b[0].max(clip[0]), b[1].max(clip[1]), b[2].min(clip[2]), b[3].min(clip[3])];
        Some((self.drawn_picture(page, seen, frame)?, seen))
    }

    /// What a part of a page looks like.
    pub(crate) fn drawn_picture(&self, page: usize, rect: [f32; 4], frame: &Frame) -> Option<Picture> {
        let [l, t, r, b] = frame.back(rect);
        let scale = DRAWN.min(4000.0 / (r - l).max(b - t).max(1.0));
        let area = [(l * scale).max(0.0) as u32, (t * scale).max(0.0) as u32, ((r - l) * scale).ceil() as u32, ((b - t) * scale).ceil() as u32];
        if area[2] == 0 || area[3] == 0 {
            return None;
        }
        let drawn = self.render_area(page, scale, area).ok()?;
        let (width, height, rgba) = frame.pixels(drawn.width as usize, drawn.height as usize, drawn.rgba);
        let data = png(width, height, &rgba).into();
        Some(Picture { data, jpeg: false, size: (width as u32, height as u32), crop: [0.0, 0.0, 1.0, 1.0], about: String::new() })
    }
}
