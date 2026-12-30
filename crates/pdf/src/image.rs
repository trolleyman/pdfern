//! Decoding image XObjects into premultiplied RGBA.
use crate::color::{Space, bits_at};
use crate::document::File;
use crate::object::{Data, Dict, Object, Stream};
use tiny_skia::{IntSize, Pixmap};

/// Interleaved samples as stored, before colour conversion.
pub(crate) struct Samples {
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// 0 if the codec does not say.
    pub(crate) components: usize,
    pub(crate) bits: usize,
    pub(crate) data: Vec<u8>,
    /// Set when the codec knows the colour space better than the dictionary.
    space: Option<Space>,
    pub(crate) alpha: Option<Vec<u8>>,
}

const MAX_PIXELS: usize = 1 << 28;
/// Images with more pixels than this are shrunk while they are decoded, if they can be.
const HUGE: usize = 1 << 24;
/// And no more pixels than this are kept of them, even if that shows when zoomed in far, as they would not fit in memory.
const MOST: usize = 1 << 26;

/// How to shrink an image while it is decoded.
struct Early<'a> {
    /// How many pixels of an image of some size become one.
    factor: &'a dyn Fn(usize, usize) -> usize,
    /// The samples of each pixel, if averages of them make sense.
    channels: Option<usize>,
    /// Also if the image is not huge.
    always: bool,
}

/// The part of a huge JPEG 2000 image that has some of its pixels, and the image without what is packed around it. Only decoding that part
/// takes less time and memory, and it can keep all of its pixels. None for other images.
pub fn seen_part(file: &File, stream: &Stream, wanted: impl FnOnce(f32, f32) -> Option<[usize; 4]>) -> Option<([usize; 4], Vec<u8>)> {
    let dict = &stream.dict;
    if !file.filters(stream).last().is_some_and(|f| f.0 == "JPXDecode") {
        return None;
    }
    let size = |key: &str| file.get(dict, key).int().and_then(|v| usize::try_from(v).ok()).unwrap_or(0);
    let (width, height) = (size("Width"), size("Height"));
    if width.checked_mul(height)? <= HUGE || !file.get(dict, "Mask").is_null() {
        return None;
    }
    let wanted = wanted(width as f32, height as f32)?;
    let (data, _) = file.decode_until_image(stream);
    if crate::jpx::size(&data) != Some((width, height)) {
        return None;
    }
    Some((crate::jpx::place(&data, wanted)?, data))
}

/// An image with only that part, together with its mask.
pub fn cut(file: &File, stream: &Stream, place: [usize; 4], data: &[u8]) -> Option<Stream> {
    let (wide, high) = (place[2] - place[0], place[3] - place[1]);
    let mut dict = stream.dict.clone();
    let name = |n: &str| Object::Name(n.into());
    let sized = |dict: &mut Dict| {
        dict.0.insert("Width".into(), Object::Int(wide as i64));
        dict.0.insert("Height".into(), Object::Int(high as i64));
        dict.0.remove("DecodeParms");
    };
    if let Some(mask) = file.get(&stream.dict, "SMask").stream() {
        let size = |key: &str| file.get(&mask.dict, key).int();
        let same = ["Width", "Height"].iter().all(|key| size(key) == file.get(&stream.dict, key).int());
        if !same || size("BitsPerComponent") != Some(8) {
            return None;
        }
        let row = size("Width")? as usize;
        let mut kept = Vec::with_capacity(wide * high);
        let mut at = 0;
        // Going through all of it, but only one part at a time.
        let whole = file.decode_to(mask, &mut |mut part: &[u8]| {
            while !part.is_empty() {
                let (x, y) = (at % row, at / row);
                let (now, rest) = part.split_at(part.len().min(row - x));
                if (place[1]..place[3]).contains(&y) {
                    let from = place[0].clamp(x, x + now.len()) - x;
                    let to = place[2].clamp(x, x + now.len()) - x;
                    kept.extend(&now[from..to]);
                }
                at += now.len();
                part = rest;
            }
            at < place[3] * row
        });
        if !whole && kept.len() < wide * high {
            return None;
        }
        kept.resize(wide * high, 0);
        let mut about = mask.dict.clone();
        about.0.remove("Filter");
        sized(&mut about);
        dict.0.insert("SMask".into(), Object::Stream(Stream { dict: about, data: Data::Owned(kept.into()) }.into()));
    }
    sized(&mut dict);
    dict.0.insert("Filter".into(), name("JPXDecode"));
    Some(Stream { dict, data: Data::Owned(crate::jpx::cut(data, place)?.into()) })
}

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

/// The colours that a JPEG 2000 file says it has, if they are plain ones.
pub(crate) fn jpx_space(data: &[u8]) -> Option<Space> {
    use hayro_jpeg2000::{ColorSpace, Image};
    match Image::new(data, &Default::default()).ok()?.color_space() {
        ColorSpace::Gray => Some(Space::Gray),
        ColorSpace::RGB => Some(Space::Rgb),
        ColorSpace::CMYK => Some(Space::Cmyk),
        _ => None,
    }
}

/// All samples of an image, as they are stored.
pub(crate) fn whole(file: &File, stream: &Stream) -> Option<Samples> {
    samples(file, stream, Early { factor: &|_, _| 1, channels: None, always: false }, &mut |_| {}).filter(|s| s.width > 0 && s.height > 0)
}

fn samples(file: &File, stream: &Stream, early: Early, warn: &mut dyn FnMut(&str)) -> Option<Samples> {
    let dict = &stream.dict;
    let size = |a, b| either(file, dict, a, b).int().and_then(|v| usize::try_from(v).ok()).unwrap_or(0);
    let (width, height) = (size("Width", "W"), size("Height", "H"));
    let mask = either(file, dict, "ImageMask", "IM").bool() == Some(true);
    let bits = if mask { 1 } else { size("BitsPerComponent", "BPC").clamp(0, 16) };
    let bits = if bits == 0 { 8 } else { bits };
    let pixels = width.checked_mul(height)?;
    let by = if (pixels > HUGE || early.always) && early.channels.is_some() {
        // A damaged file can name any size, so this can not go through all of them.
        let (mut low, mut least) = (0, pixels);
        while least - low > 1 {
            let middle = low + (least - low) / 2;
            if width.div_ceil(middle) * height.div_ceil(middle) <= MOST { least = middle } else { low = middle }
        }
        (early.factor)(width, height).max(least)
    } else {
        1
    };
    if let Some(channels) = early.channels.filter(|_| by > 1 && bits == 8 && pixels <= MAX_PIXELS) {
        let mut small = Shrink::new(width, height, channels, by);
        if file.decode_to(stream, &mut |part| small.push(part)) {
            let (data, width, height) = small.finish();
            return Some(Samples { width, height, components: 0, bits, data, space: None, alpha: None });
        }
    }
    let (data, codec) = file.decode_until_image(stream);
    let plain = |width, height, components, bits, data| Samples { width, height, components, bits, data, space: None, alpha: None };
    let Some((codec, params)) = codec else {
        return (pixels > 0 && pixels <= MAX_PIXELS).then(|| plain(width, height, 0, bits, data));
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
            let mut settings = hayro_jpeg2000::DecodeSettings::default();
            if by > 1 {
                // It is stored as ever finer steps, of which the last ones can be left out.
                // Rounded down, as it goes by how often this fits into the size.
                settings.target_resolution = Some(((width / by).max(1) as u32, (height / by).max(1) as u32));
            }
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
            rows.0.resize(columns.checked_mul(h).filter(|n| *n <= MAX_PIXELS)?, 255 - rows.2);
            Some(plain(columns, h, 1, 8, rows.0))
        }
        other => {
            warn(&format!("image codec {other}"));
            None
        }
    }
}

/// Averages whole blocks so that shrinking large images does not alias. The rows can come in parts of any length.
struct Shrink {
    size: (usize, usize),
    channels: usize,
    by: usize,
    /// The start of a row whose end did not come yet.
    waiting: Vec<u8>,
    sums: Vec<u32>,
    /// How many rows there were.
    rows: usize,
    out: Vec<u8>,
}

impl Shrink {
    fn new(w: usize, h: usize, channels: usize, by: usize) -> Shrink {
        let (nw, nh) = (w.div_ceil(by), h.div_ceil(by));
        let out = Vec::with_capacity(nw * nh * channels);
        Shrink { size: (w, h), channels, by, waiting: vec![], sums: vec![0; nw * channels], rows: 0, out }
    }

    /// Whether more is needed.
    fn push(&mut self, mut data: &[u8]) -> bool {
        let row = self.size.0 * self.channels;
        if !self.waiting.is_empty() {
            let part = data.len().min(row - self.waiting.len());
            self.waiting.extend_from_slice(&data[..part]);
            data = &data[part..];
            if self.waiting.len() < row {
                return true;
            }
            let mut whole = std::mem::take(&mut self.waiting);
            self.row(&whole);
            whole.clear();
            self.waiting = whole;
        }
        let rows = data.chunks_exact(row);
        let rest = rows.remainder();
        for whole in rows.take(self.size.1 - self.rows) {
            self.row(whole);
        }
        self.waiting.extend_from_slice(rest);
        self.rows < self.size.1
    }

    fn row(&mut self, row: &[u8]) {
        if self.rows == self.size.1 {
            return;
        }
        for (block, sums) in row.chunks(self.by * self.channels).zip(self.sums.chunks_exact_mut(self.channels)) {
            for pixel in block.chunks_exact(self.channels) {
                for (s, v) in sums.iter_mut().zip(pixel) {
                    *s += *v as u32;
                }
            }
        }
        self.rows += 1;
        let count = if self.rows % self.by == 0 { self.by } else { self.rows % self.by };
        if count == self.by || self.rows == self.size.1 {
            for (nx, s) in self.sums.chunks_exact(self.channels).enumerate() {
                let n = (((nx + 1) * self.by).min(self.size.0) - nx * self.by) * count;
                self.out.extend(s.iter().map(|s| ((*s as usize + n / 2) / n) as u8));
            }
            self.sums.fill(0);
        }
    }

    /// The pixels and their size. What is missing is black.
    fn finish(mut self) -> (Vec<u8>, usize, usize) {
        let row = self.size.0 * self.channels;
        if !self.waiting.is_empty() {
            let mut last = std::mem::take(&mut self.waiting);
            last.resize(row, 0);
            self.row(&last);
        }
        let blank = vec![0; row];
        while self.rows < self.size.1 {
            self.row(&blank);
        }
        (self.out, self.size.0.div_ceil(self.by), self.size.1.div_ceil(self.by))
    }
}

fn shrink(data: Vec<u8>, w: usize, h: usize, channels: usize, by: usize) -> (Vec<u8>, usize, usize) {
    if by <= 1 {
        return (data, w, h);
    }
    let mut small = Shrink::new(w, h, channels, by);
    small.push(&data);
    small.finish()
}

fn unpack(s: &Samples, components: usize) -> Vec<u16> {
    let count = s.width * components;
    let stride = (count * s.bits).div_ceil(8);
    let mut out = Vec::with_capacity(count * s.height);
    if matches!(s.bits, 1 | 2 | 4 | 8) {
        // Several in a byte, the first one highest. What is missing at the end is 0.
        let (each, most) = (8 / s.bits, (1u16 << s.bits) - 1);
        for y in 0..s.height {
            let row = s.data.get(y * stride..).unwrap_or_default();
            let all = row.iter().take(stride).flat_map(|b| (0..each).map(move |i| *b as u16 >> ((each - 1 - i) * s.bits) & most));
            out.extend(all.take(count));
            out.resize((y + 1) * count, 0);
        }
        return out;
    }
    for y in 0..s.height {
        let row = s.data.get(y * stride..).unwrap_or_default();
        out.extend((0..s.width * components).map(|i| bits_at(row, i * s.bits, s.bits) as u16));
    }
    out
}

/// Single channel coverage, for stencils and soft masks.
pub(crate) fn gray(
    file: &File,
    stream: &Stream,
    factor: &dyn Fn(usize, usize) -> usize,
    warn: &mut dyn FnMut(&str),
) -> Option<(Vec<u8>, usize, usize)> {
    let s = samples(file, stream, Early { factor, channels: Some(1), always: false }, warn).filter(|s| s.width > 0 && s.height > 0)?;
    let decode = file.numbers(&either(file, &stream.dict, "Decode", "D"));
    let (d0, d1) = if let [a, b, ..] = decode[..] { (a, b) } else { (0.0, 1.0) };
    let max = ((1u32 << s.bits) - 1) as f64;
    let step = s.components.max(1);
    let table = |v: u16| ((d0 + v as f64 / max * (d1 - d0)).clamp(0.0, 1.0) * 255.0).round() as u8;
    let values = if s.bits <= 8 {
        let lut: Vec<u8> = (0..=max as u16).map(table).collect();
        if s.bits == 8 && step == 1 && s.data.len() >= s.width * s.height {
            s.data[..s.width * s.height].iter().map(|v| lut[*v as usize]).collect()
        } else if matches!(s.bits, 1 | 2 | 4) && step == 1 {
            // Large scans have one bit for each pixel, so whole bytes are looked up at once.
            let each = 8 / s.bits;
            let bytes: Vec<[u8; 8]> = (0..256usize).map(|b| std::array::from_fn(|i| lut[b >> (8 - s.bits * (i % each + 1)) & max as usize])).collect();
            let stride = s.width.div_ceil(each);
            let mut out = Vec::with_capacity(stride * each * s.height);
            for y in 0..s.height {
                let row = s.data.get(y * stride..).unwrap_or_default();
                row.iter().take(stride).for_each(|b| out.extend_from_slice(&bytes[*b as usize][..each]));
                // What is missing at the end is 0.
                out.truncate(y * s.width + s.width);
                out.resize((y + 1) * s.width, lut[0]);
            }
            out
        } else {
            unpack(&s, step).iter().step_by(step).map(|v| lut[*v as usize]).collect()
        }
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
    is_part: bool,
    warn: &mut dyn FnMut(&str),
) -> Option<Pixmap> {
    let factor = |w: usize, h: usize| {
        let f = (w as f32 / target.0.max(1.0)).min(h as f32 / target.1.max(1.0));
        (f.floor() as usize).clamp(1, 256)
    };
    let finish = |data: Vec<u8>, w: usize, h: usize| Pixmap::from_vec(data, IntSize::from_wh(w as u32, h as u32)?);
    let dict = &stream.dict;
    if is_stencil(file, dict) {
        let (mask, w, h) = gray(file, stream, &factor, warn)?;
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

    let given = Space::new(file, &either(file, dict, "ColorSpace", "CS"), resources, 0);
    // The numbers of a palette have no averages, and those of a mask made from colours have to be exact.
    let averages = !matches!(given, Some(Space::Indexed { .. }) | None) && file.get(dict, "Mask").array().is_none();
    let channels = given.as_ref().filter(|_| averages).map(Space::components);
    let mut s = samples(file, stream, Early { factor: &factor, channels, always: is_part }, warn).filter(|s| s.width > 0 && s.height > 0)?;
    let (w, h) = (s.width, s.height);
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
        mask = gray(file, m, &factor, warn);
    } else if let Some(m) = file.get(dict, "Mask").stream() {
        // Without /ImageMask this is not a stencil, and viewers then read it as a soft mask.
        let stencil = is_stencil(file, &m.dict);
        mask = gray(file, m, &factor, warn)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_in_parts() {
        // Seven by five pixels of two channels.
        let data: Vec<u8> = (0..70).map(|i| (i * 3) as u8).collect();
        let whole = shrink(data.clone(), 7, 5, 2, 2);
        assert_eq!((whole.1, whole.2, whole.0.len()), (4, 3, 24));
        // The first block has the pixels 0, 1, 7 and 8, and the last only one.
        assert_eq!((whole.0[0], whole.0[23]), (24, 207));
        for part in [1, 5, 14, 33] {
            let mut small = Shrink::new(7, 5, 2, 2);
            data.chunks(part).for_each(|p| {
                small.push(p);
            });
            assert_eq!(small.finish(), whole, "{part}");
        }
        let mut cut = Shrink::new(7, 5, 2, 2);
        cut.push(&data[..20]);
        assert_eq!(cut.finish().0.len(), 24);
    }

    #[test]
    fn small_samples_are_unpacked() {
        for bits in [1, 2, 4, 8] {
            // One byte is missing at the end.
            let (width, height, components) = (5, 3, 3);
            let stride = (width * components * bits as usize).div_ceil(8);
            let data: Vec<u8> = (0..stride * height - 1).map(|i| (i * 73 + 41) as u8).collect();
            let s = Samples { width, height, components, bits, data, space: None, alpha: None };
            let slow = (0..height).flat_map(|y| (0..width * components).map(move |i| (y, i)));
            let slow: Vec<u16> = slow.map(|(y, i)| bits_at(s.data.get(y * stride..).unwrap_or_default(), i * bits, bits) as u16).collect();
            assert_eq!(unpack(&s, components), slow, "{bits}");
        }
    }
}
