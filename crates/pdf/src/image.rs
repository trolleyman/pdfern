//! Decoding image XObjects into premultiplied RGBA.
use crate::color::{Space, bits_at};
use crate::document::File;
use crate::object::{Dict, Object, Stream};
use tiny_skia::{IntSize, Pixmap};

/// Interleaved samples as stored, before colour conversion.
struct Samples {
    width: usize,
    height: usize,
    components: usize,
    bits: usize,
    data: Vec<u8>,
    /// Set when the codec knows the colour space better than the dictionary.
    space: Option<Space>,
    alpha: Option<Vec<u8>>,
}

const MAX_PIXELS: usize = 1 << 28;

fn either(file: &File, dict: &Dict, long: &str, short: &str) -> Object {
    let o = file.get(dict, long);
    if o.is_null() { file.get(dict, short) } else { o }
}

/// The component ids of a three component JPEG.
fn jpeg_components(data: &[u8]) -> Option<[u8; 3]> {
    let mut at = 2;
    loop {
        let [0xFF, marker, high, low] = *data.get(at..at + 4)? else { return None };
        if matches!(marker, 0xC0..=0xC2) {
            let frame = data.get(at + 4..at + 19)?;
            return (frame[5] == 3).then(|| [frame[6], frame[9], frame[12]]);
        }
        at += 2 + u16::from_be_bytes([high, low]) as usize;
    }
}

fn samples(file: &File, stream: &Stream, warn: &mut dyn FnMut(&str)) -> Option<Samples> {
    let dict = &stream.dict;
    let size = |a, b| either(file, dict, a, b).int().and_then(|v| usize::try_from(v).ok()).unwrap_or(0);
    let (width, height) = (size("Width", "W"), size("Height", "H"));
    let mask = either(file, dict, "ImageMask", "IM").bool() == Some(true);
    let bits = if mask { 1 } else { size("BitsPerComponent", "BPC").clamp(0, 16) };
    let bits = if bits == 0 { 8 } else { bits };
    let (data, codec) = file.decode_until_image(stream);
    let plain = |width, height, components, bits, data| Samples { width, height, components, bits, data, space: None, alpha: None };
    let Some((codec, params)) = codec else {
        return (width * height > 0 && width.checked_mul(height)? <= MAX_PIXELS).then(|| plain(width, height, 0, bits, data));
    };
    match codec.as_str() {
        "DCTDecode" | "DCT" => {
            use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
            let options = DecoderOptions::default().set_strict_mode(false).set_max_width(1 << 16).set_max_height(1 << 16);
            let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(&data[..]), options);
            d.decode_headers().ok()?;
            let input = d.input_colorspace()?;
            // Files without an Adobe marker may still hold plain RGB, marked in one of two ways.
            let transform = params.raw("ColorTransform").int();
            let is_rgb = jpeg_components(&data) == Some(*b"RGB") || transform == Some(0);
            let raw_rgb = input == ColorSpace::YCbCr && is_rgb && !data.windows(5).take(4096).any(|w| w == b"Adobe");
            let out = match input {
                ColorSpace::Luma | ColorSpace::CMYK | ColorSpace::YCCK => input,
                ColorSpace::YCbCr if raw_rgb => input,
                _ => ColorSpace::RGB,
            };
            d.set_options(options.jpeg_set_out_colorspace(out));
            let mut pixels = d.decode().ok()?;
            let info = d.info()?;
            let (w, h) = (info.width as usize, info.height as usize);
            let components = out.num_components();
            if out == ColorSpace::YCCK {
                for p in pixels.chunks_exact_mut(4) {
                    let (y, cb, cr) = (p[0] as f32, p[1] as f32 - 128.0, p[2] as f32 - 128.0);
                    p[0] = 255 - (y + 1.402 * cr) as u8;
                    p[1] = 255 - (y - 0.344136 * cb - 0.714136 * cr) as u8;
                    p[2] = 255 - (y + 1.772 * cb) as u8;
                }
            }
            Some(plain(w, h, components, 8, pixels))
        }
        "JPXDecode" => {
            let settings = hayro_jpeg2000::DecodeSettings::default();
            let image = hayro_jpeg2000::Image::new(&data, &settings).ok()?;
            let (w, h, colors) = (image.width() as usize, image.height() as usize, image.color_space().num_channels() as usize);
            let has_alpha = image.has_alpha();
            let mut context = Default::default();
            let pixels = image.decode(&mut context).ok()?.data_u8().ok()?;
            let total = colors + has_alpha as usize;
            let space = match colors {
                1 => Space::Gray,
                4 => Space::Cmyk,
                _ => Space::Rgb,
            };
            let (data, alpha) = if has_alpha {
                let alpha = pixels.iter().skip(colors).step_by(total).copied().collect();
                (pixels.chunks_exact(total).flat_map(|p| &p[..colors]).copied().collect(), Some(alpha))
            } else {
                (pixels, None)
            };
            // Palette indices must not be stretched to the full 8 bit range.
            let mut data: Vec<u8> = data;
            let depth = image.original_bit_depth() as u32;
            if colors == 1 && depth < 8 && file.get(dict, "ColorSpace").array().is_some() {
                let max = (1u32 << depth) - 1;
                data.iter_mut().for_each(|v| *v = ((*v as u32 * max + 127) / 255) as u8);
            }
            Some(Samples { width: w, height: h, components: colors, bits: 8, data, space: Some(space), alpha })
        }
        "JBIG2Decode" => {
            let settings = hayro_jbig2::DecodeSettings::default();
            let globals = params.raw("JBIG2Globals").stream().map(|s| file.decode(s));
            let globals = globals.and_then(|g| hayro_jbig2::Globals::new(&g, &settings).ok());
            let page = hayro_jbig2::Page::new_embedded(&data, globals.as_ref(), &settings).ok()?;
            let bitmap = page.decode().ok()?;
            Some(plain(bitmap.width() as usize, bitmap.height() as usize, 1, 8, bitmap.data_u8().ok()?))
        }
        "CCITTFaxDecode" | "CCF" => {
            let int = |k: &str, d| params.raw(k).int().unwrap_or(d);
            let flag = |k: &str, d| params.raw(k).bool().unwrap_or(d);
            let columns = int("Columns", 1728).clamp(1, 1 << 16) as usize;
            let k = int("K", 0);
            struct Rows(Vec<u8>, usize, u8);
            impl hayro_ccitt::Decoder for Rows {
                fn push_row(&mut self, changes: &[u32]) {
                    let start = self.0.len();
                    self.0.resize(start + self.1, 255 - self.2);
                    for pair in changes.chunks(2) {
                        let end = pair.get(1).map_or(self.1, |e| *e as usize).min(self.1);
                        let from = (pair[0] as usize).min(end);
                        self.0[start + from..start + end].fill(self.2);
                    }
                }
            }
            let mut rows = Rows(Vec::new(), columns, if flag("BlackIs1", false) { 255 } else { 0 });
            let settings = hayro_ccitt::DecodeSettings {
                columns: columns as u32,
                rows: int("Rows", height as i64).max(0) as u32,
                end_of_block: flag("EndOfBlock", true),
                end_of_line: flag("EndOfLine", false),
                rows_are_byte_aligned: flag("EncodedByteAlign", false),
                encoding: match k {
                    k if k < 0 => hayro_ccitt::EncodingMode::Group4,
                    0 => hayro_ccitt::EncodingMode::Group3_1D,
                    _ => hayro_ccitt::EncodingMode::Group3_2D,
                },
                strict: false,
                cancel: None,
            };
            // On damage, keep the rows decoded so far.
            let _ = hayro_ccitt::decode(&data, &mut rows, &settings);
            let h = if height == 0 { rows.0.len() / columns } else { height };
            rows.0.resize(columns.checked_mul(h)?, 255 - rows.2);
            Some(plain(columns, h, 1, 8, rows.0))
        }
        other => {
            warn(&format!("image codec {other}"));
            None
        }
    }
}

/// Averages whole blocks so that shrinking large images does not alias.
fn shrink(data: Vec<u8>, w: usize, h: usize, channels: usize, by: usize) -> (Vec<u8>, usize, usize) {
    if by <= 1 {
        return (data, w, h);
    }
    let (nw, nh) = (w.div_ceil(by), h.div_ceil(by));
    let mut out = Vec::with_capacity(nw * nh * channels);
    let mut sums = vec![0u32; nw * channels];
    for ny in 0..nh {
        sums.fill(0);
        let rows = ny * by..((ny + 1) * by).min(h);
        let row_count = rows.len();
        for y in rows {
            let row = &data[y * w * channels..(y + 1) * w * channels];
            for (x, pixel) in row.chunks_exact(channels).enumerate() {
                let at = x / by * channels;
                for (s, v) in sums[at..at + channels].iter_mut().zip(pixel) {
                    *s += *v as u32;
                }
            }
        }
        for (nx, s) in sums.chunks_exact(channels).enumerate() {
            let n = (((nx + 1) * by).min(w) - nx * by) * row_count;
            out.extend(s.iter().map(|s| ((*s as usize + n / 2) / n) as u8));
        }
    }
    (out, nw, nh)
}

fn unpack(s: &Samples, components: usize) -> Vec<u16> {
    let stride = (s.width * components * s.bits).div_ceil(8);
    let mut out = Vec::with_capacity(s.width * s.height * components);
    for y in 0..s.height {
        let row = s.data.get(y * stride..).unwrap_or_default();
        out.extend((0..s.width * components).map(|i| bits_at(row, i * s.bits, s.bits) as u16));
    }
    out
}

/// Single channel coverage, for stencils and soft masks.
fn gray(file: &File, stream: &Stream, warn: &mut dyn FnMut(&str)) -> Option<(Vec<u8>, usize, usize)> {
    let s = samples(file, stream, warn)?;
    let decode = file.numbers(&either(file, &stream.dict, "Decode", "D"));
    let (d0, d1) = if let [a, b, ..] = decode[..] { (a, b) } else { (0.0, 1.0) };
    let max = ((1u32 << s.bits) - 1) as f64;
    let step = s.components.max(1);
    let table = |v: u16| ((d0 + v as f64 / max * (d1 - d0)).clamp(0.0, 1.0) * 255.0).round() as u8;
    let values = if s.bits == 8 && step == 1 && s.data.len() >= s.width * s.height {
        let lut: Vec<u8> = (0..256).map(|v| table(v)).collect();
        s.data[..s.width * s.height].iter().map(|v| lut[*v as usize]).collect()
    } else {
        unpack(&s, step).iter().step_by(step).map(|v| table(*v)).collect()
    };
    Some((values, s.width, s.height))
}

pub fn is_stencil(file: &File, dict: &Dict) -> bool {
    either(file, dict, "ImageMask", "IM").bool() == Some(true)
}

/// Decodes an image for display at about `target` device pixels.
/// `color` is the fill colour, which stencil masks are painted with.
pub fn decode(
    file: &File,
    stream: &Stream,
    resources: &Dict,
    color: [f32; 3],
    target: (f32, f32),
    warn: &mut dyn FnMut(&str),
) -> Option<Pixmap> {
    let factor = |w: usize, h: usize| {
        let f = (w as f32 / target.0.max(1.0)).min(h as f32 / target.1.max(1.0));
        (f.floor() as usize).clamp(1, 256)
    };
    let finish = |data: Vec<u8>, w: usize, h: usize| Pixmap::from_vec(data, IntSize::from_wh(w as u32, h as u32)?);
    let dict = &stream.dict;
    if is_stencil(file, dict) {
        let (mask, w, h) = gray(file, stream, warn)?;
        let (mask, w, h) = shrink(mask, w, h, 1, factor(w, h));
        let data = mask
            .iter()
            .flat_map(|m| {
                let a = 255 - m;
                let c = color.map(|c| (c * a as f32).round() as u8);
                [c[0], c[1], c[2], a]
            })
            .collect();
        return finish(data, w, h);
    }

    let mut s = samples(file, stream, warn)?;
    let (w, h) = (s.width, s.height);
    let given = Space::new(file, &either(file, dict, "ColorSpace", "CS"), resources, 0);
    let mut space = match given {
        Some(g) if s.components == 0 || g.components() == s.components => g,
        _ => s.space.clone().unwrap_or(match s.components {
            3 => Space::Rgb,
            4 => Space::Cmyk,
            _ => Space::Gray,
        }),
    };
    if matches!(space, Space::Pattern(_)) {
        space = Space::Gray;
    }
    let n = space.components();
    let default = space.default_decode(s.bits);
    let mut decode = file.numbers(&either(file, dict, "Decode", "D"));
    if decode.len() < default.len() {
        decode = default.clone();
    }
    let plain = decode == default;
    let max = ((1u32 << s.bits) - 1) as f64;
    let key = file.get(dict, "Mask").array().map(|_| file.numbers(dict.raw("Mask"))).filter(|k| k.len() >= n * 2);

    let mut rgb: Vec<u8>;
    let mut alpha = s.alpha.clone();
    let fast = plain && s.bits == 8 && key.is_none();
    if fast && matches!(space, Space::Rgb) {
        rgb = s.data;
        rgb.resize(w * h * 3, 0);
    } else if fast && matches!(space, Space::Gray) {
        rgb = s.data.iter().take(w * h).flat_map(|v| [*v; 3]).collect();
        rgb.resize(w * h * 3, 0);
    } else if let (true, Space::Icc(profile)) = (fast, &space) {
        s.data.truncate(w * h * n);
        s.data.resize(w * h * n, 0);
        rgb = profile.bytes(&s.data);
    } else {
        let raw = unpack(&s, n);
        if let Some(key) = &key {
            let inside = |p: &[u16]| p.iter().zip(key.chunks(2)).all(|(v, k)| *v as f64 >= k[0] && *v as f64 <= k[1]);
            alpha = Some(raw.chunks_exact(n).map(|p| if inside(p) { 0 } else { 255 }).collect());
        }
        let value = |i: usize, v: u16| decode[i * 2] + v as f64 / max * (decode[i * 2 + 1] - decode[i * 2]);
        let byte = |c: [f32; 3]| c.map(|v| (v * 255.0).round() as u8);
        rgb = Vec::with_capacity(w * h * 3);
        if n == 1 && s.bits <= 8 {
            let lut: Vec<[u8; 3]> = (0..=max as u16).map(|v| byte(space.rgb(&[value(0, v)]))).collect();
            raw.iter().for_each(|v| rgb.extend(lut[*v as usize]));
        } else {
            let mut values = vec![0.0; n];
            let mut last: (Vec<u16>, [u8; 3]) = (vec![], [0; 3]);
            for p in raw.chunks_exact(n) {
                if last.0 != p {
                    for (i, v) in p.iter().enumerate() {
                        values[i] = value(i, *v);
                    }
                    last = (p.to_vec(), byte(space.rgb(&values)));
                }
                rgb.extend(last.1);
            }
        }
    }

    let mut mask = alpha.map(|a| (a, w, h));
    if let Some(m) = file.get(dict, "SMask").stream() {
        mask = gray(file, m, warn);
    } else if let Some(m) = file.get(dict, "Mask").stream() {
        // Without /ImageMask this is not a stencil, and viewers then read it as a soft mask.
        let stencil = is_stencil(file, &m.dict);
        mask = gray(file, m, warn)
            .map(|(v, w, h)| (if stencil { v.iter().map(|v| 255 - v).collect() } else { v }, w, h));
    }
    let (mut rgb, mut w, mut h) = shrink(rgb, w, h, 3, factor(w, h));
    let mask = mask.map(|(m, mw, mh)| shrink(m, mw, mh, 1, factor(mw, mh)));
    // A mask finer than the image must not be reduced to the image's resolution.
    if let Some((_, mw, mh)) = &mask
        && mw * mh > w * h
    {
        let mut big = Vec::with_capacity(mw * mh * 3);
        for y in 0..*mh {
            for x in 0..*mw {
                let at = ((y * h / mh) * w + x * w / mw) * 3;
                big.extend_from_slice(&rgb[at..at + 3]);
            }
        }
        (rgb, w, h) = (big, *mw, *mh);
    }
    let mut out = Vec::with_capacity(w * h * 4);
    match mask {
        None => rgb.chunks_exact(3).for_each(|p| out.extend([p[0], p[1], p[2], 255])),
        Some((m, mw, mh)) => {
            for y in 0..h {
                for x in 0..w {
                    let a = m[(y * mh / h) * mw + x * mw / w] as u32;
                    let at = (y * w + x) * 3;
                    let mul = |v: u8| ((v as u32 * a + 127) / 255) as u8;
                    out.extend([mul(rgb[at]), mul(rgb[at + 1]), mul(rgb[at + 2]), a as u8]);
                }
            }
        }
    }
    finish(out, w, h)
}
