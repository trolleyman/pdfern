//! Making files smaller: pictures get the pixels that show, photos become JPEGs, everything is compressed well, and what
//! nothing uses is left out. Pages keep their look but for the quality of pictures. Fonts stay whole.
use crate::Document;
use crate::color::Space;
use crate::document::{File, next_operator};
use crate::image::{self, Samples};
use crate::object::{Data, Dict, Object, Stream};
use crate::parser::Parser;
use miniz_oxide::deflate::compress_to_vec_zlib;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tiny_skia::Transform;

/// How much quality may go for size.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    /// Good enough to print.
    Best,
    /// Good on a screen.
    Good,
    /// Readable.
    Small,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Best, Level::Good, Level::Small];

    /// The most dots per inch that pictures keep, and the quality of JPEGs from 1 to 100.
    fn limits(self) -> (f32, u8) {
        match self {
            Level::Best => (300.0, 90),
            Level::Good => (150.0, 75),
            Level::Small => (96.0, 55),
        }
    }
}

/// Pictures with only this many times the pixels they need, along each side, keep them.
const SPARE: f32 = 1.25;
/// Making a JPEG once more costs quality, so it has to become smaller by at least this factor.
const WORTH: f32 = 0.8;
/// Pictures with more samples than this are left alone, as they take too much memory.
const MOST: usize = 1 << 28;
/// Data longer than this is compressed a little less, which is much faster.
const LONG: usize = 1 << 22;
/// More operators than this in all pages are not looked at, and pictures then keep their pixels.
const OPERATORS: usize = 20_000_000;

/// Works out smaller versions of a document for every level at once, a step at a time.
pub struct Shrinker {
    file: File,
    shown: Shown,
    /// The next page to look at.
    page: usize,
    objects: Vec<(u32, Object)>,
    /// The next one to make smaller.
    next: usize,
    /// Soft masks of pictures.
    masks: HashSet<u32>,
    /// Pictures that are the same as an earlier one. They get the same pixels, so that one is enough.
    same: HashMap<u32, u32>,
    /// By level.
    changes: [HashMap<u32, Object>; 3],
}

impl Shrinker {
    pub fn new(document: &Document) -> Shrinker {
        let mut file = document.file.clone();
        // What only the program that made the file has a use for, and small pictures of pages, which every viewer makes itself.
        let mut changes = vec![];
        for (num, object) in file.objects() {
            let Some(dict) = object.dict() else { continue };
            let is_page = matches!(object, Object::Dict(_)) && dict.raw("Type").name() == Some("Page");
            if !dict.has("PieceInfo") && !(is_page && dict.has("Thumb")) {
                continue;
            }
            let mut dict = dict.clone();
            let about = dict.0.remove("PieceInfo");
            if let Some(about) = about.filter(|_| crate::running::is_running(&file, object.dict().unwrap_or(&dict))) {
                // Headers and watermarks can still be changed.
                dict.0.insert("PieceInfo".into(), about);
                continue;
            }
            if is_page {
                dict.0.remove("Thumb");
            }
            let new = match &object {
                Object::Stream(s) => Object::Stream(Stream { dict, data: s.data.clone() }.into()),
                _ => Object::Dict(dict.into()),
            };
            changes.push((num, new));
        }
        if !changes.is_empty() {
            file = file.with(changes);
        }
        let mut objects = file.objects();
        let same = file.equal_parts(&objects);
        objects.retain(|(_, o)| o.stream().is_some());
        let mask = |o: &Object| if let Object::Ref(num, _) = o.dict()?.raw("SMask") { Some(*num) } else { None };
        let masks: HashSet<u32> = objects.iter().filter_map(|(_, o)| mask(o)).map(|n| same.get(&n).copied().unwrap_or(n)).collect();
        Shrinker { file, shown: Shown::default(), page: 0, objects, next: 0, masks, same, changes: Default::default() }
    }

    /// Does a part of the work. Whether there is more.
    pub fn step(&mut self) -> bool {
        if let Some(page) = self.file.pages.get(self.page) {
            let page = page.clone();
            Walk { file: &self.file, shown: &mut self.shown, open: vec![] }.page(&page);
            self.page += 1;
        } else if let Some((num, object)) = self.objects.get(self.next) {
            if self.next == 0 {
                // The largest use of any of them counts.
                for (num, first) in &self.same {
                    if let Some(size) = self.shown.sizes.remove(num) {
                        let most = self.shown.sizes.entry(*first).or_default();
                        *most = (most.0.max(size.0), most.1.max(size.1));
                    }
                }
            }
            if let Some(first) = self.same.get(num) {
                for all in &mut self.changes {
                    if let Some(new) = all.get(first).cloned() {
                        all.insert(*num, new);
                    }
                }
            } else if let Some(stream) = object.stream() {
                for (all, new) in self.changes.iter_mut().zip(smaller(&self.file, *num, stream, &self.shown, &self.masks)) {
                    all.extend(new.map(|new| (*num, new)));
                }
            }
            self.next += 1;
        }
        self.page < self.file.pages.len() || self.next < self.objects.len()
    }

    /// How much of the work is done, from 0 to 1.
    pub fn progress(&self) -> f32 {
        // Looking at a page is much less work than a picture.
        let part = |done: usize, all: usize| if all == 0 { 1.0 } else { done as f32 / all as f32 };
        0.1 * part(self.page, self.file.pages.len()) + 0.9 * part(self.next, self.objects.len())
    }

    /// The contents of the smaller file, once all steps are done. It has the same password as the document, if there is one.
    pub fn finish(&self, level: Level) -> Vec<u8> {
        let changes = &self.changes[level as usize];
        self.file.with(changes.iter().map(|(num, object)| (*num, object.clone()))).save_small()
    }
}

/// How large pictures are shown at most, by object number: width and height in inches.
#[derive(Default)]
struct Shown {
    sizes: HashMap<u32, (f32, f32)>,
    /// Forms and patterns with the scale they were gone through at, as doing so again finds nothing new.
    seen: HashSet<(u32, [u32; 4])>,
    operators: usize,
}

/// Goes through what pages draw, also what is hidden or only shows at times, to find how large pictures are.
struct Walk<'a> {
    file: &'a File,
    shown: &'a mut Shown,
    /// Forms and patterns that are being gone through.
    open: Vec<u32>,
}

fn matrix(m: &[f64]) -> Transform {
    if let [a, b, c, d, e, f] = *m {
        Transform::from_row(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32)
    } else {
        Transform::identity()
    }
}

impl Walk<'_> {
    fn page(&mut self, page: &crate::document::Page) {
        let unit = self.file.get(&page.dict, "UserUnit").num().filter(|u| *u > 0.0).unwrap_or(1.0) as f32;
        let base = Transform::from_scale(unit, unit);
        let mut data = vec![];
        let contents = self.file.get(&page.dict, "Contents");
        for part in contents.array().unwrap_or(std::slice::from_ref(&contents)) {
            if let Some(stream) = self.file.resolve(part).stream() {
                data.extend(self.file.decode(stream));
                data.push(b'\n');
            }
        }
        self.content(&data, page.resources.dict().unwrap_or(&Dict::default()), base);

        for annotation in self.file.get(&page.dict, "Annots").array().unwrap_or_default() {
            let annotation = self.file.resolve(annotation);
            let Some(dict) = annotation.dict() else { continue };
            let rect = self.file.numbers(dict.raw("Rect"));
            let looks = self.file.get(dict, "AP");
            for look in looks.dict().iter().flat_map(|d| d.0.values()) {
                match self.file.resolve(look) {
                    // One for each state.
                    Object::Dict(states) => states.0.values().for_each(|s| self.appearance(s, &rect, base)),
                    _ => self.appearance(look, &rect, base),
                }
            }
        }
    }

    /// The look of an annotation, which is stretched to fill its place.
    fn appearance(&mut self, look: &Object, rect: &[f64], base: Transform) {
        let object = self.file.resolve(look);
        let (Some(stream), &[left, bottom, right, top]) = (object.stream(), rect) else { return };
        let &[x0, y0, x1, y1] = &self.file.numbers(stream.dict.raw("BBox"))[..] else { return };
        let m = matrix(&self.file.numbers(stream.dict.raw("Matrix")));
        let (w, h) = ((x1 - x0).abs() as f32, (y1 - y0).abs() as f32);
        // The box around it once it is turned.
        let (w, h) = (w * m.sx.abs() + h * m.kx.abs(), w * m.ky.abs() + h * m.sy.abs());
        if w > 0.0 && h > 0.0 {
            let fit = Transform::from_scale((right - left).abs() as f32 / w, (top - bottom).abs() as f32 / h);
            self.form(look, base.pre_concat(fit), &Dict::default());
        }
    }

    /// Goes through a form or a pattern.
    fn form(&mut self, form: &Object, ctm: Transform, outer: &Dict) {
        let object = self.file.resolve(form);
        let (Object::Ref(num, _), Some(stream)) = (form, object.stream()) else { return };
        let ctm = ctm.pre_concat(matrix(&self.file.numbers(stream.dict.raw("Matrix"))));
        let scale = [ctm.sx, ctm.ky, ctm.kx, ctm.sy].map(f32::to_bits);
        if self.open.contains(num) || self.open.len() > 20 || !self.shown.seen.insert((*num, scale)) {
            return;
        }
        self.open.push(*num);
        let data = self.file.decode(stream);
        let resources = self.file.get(&stream.dict, "Resources");
        self.content(&data, resources.dict().unwrap_or(outer), ctm);
        self.open.pop();
    }

    fn content(&mut self, data: &[u8], resources: &Dict, base: Transform) {
        let file = self.file;
        let named = |kind: &str, operands: &[Object]| -> Object {
            let all = file.get(resources, kind);
            let name = operands.last().and_then(Object::name);
            name.and_then(|n| Some(all.dict()?.raw(n).clone())).unwrap_or_default()
        };
        let (mut ctm, mut stack, mut operands) = (base, vec![], vec![]);
        let mut p = Parser::content(data);
        while let Some(op) = next_operator(&mut p, &mut operands) {
            self.shown.operators += 1;
            if self.shown.operators > OPERATORS {
                return;
            }
            match op {
                b"q" if stack.len() < 1000 => stack.push(ctm),
                b"Q" => ctm = stack.pop().unwrap_or(ctm),
                b"cm" => {
                    let m: Vec<f64> = operands.iter().filter_map(Object::num).collect();
                    ctm = ctm.pre_concat(matrix(&m));
                }
                b"Do" => {
                    let object = named("XObject", &operands);
                    let target = file.resolve(&object);
                    let Some(stream) = target.stream() else { continue };
                    if file.get(&stream.dict, "Subtype").name() != Some("Image") {
                        self.form(&object, ctm, resources);
                        continue;
                    }
                    let size = (ctm.sx.hypot(ctm.ky) / 72.0, ctm.kx.hypot(ctm.sy) / 72.0);
                    for part in [&object, stream.dict.raw("SMask")] {
                        if let Object::Ref(num, _) = part {
                            let most = self.shown.sizes.entry(*num).or_default();
                            *most = (most.0.max(size.0), most.1.max(size.1));
                        }
                    }
                }
                b"BI" => {
                    p.inline_dict();
                    p.pos = (crate::interpret::inline_end(data, (p.pos + 1).min(data.len())) + 2).min(data.len());
                }
                b"gs" => {
                    let state = file.resolve(&named("ExtGState", &operands));
                    let mask = state.dict().map(|d| file.get(d, "SMask")).unwrap_or_default();
                    if let Some(mask) = mask.dict() {
                        self.form(mask.raw("G"), ctm, resources);
                    }
                }
                // Patterns do not move with what they fill.
                b"scn" | b"SCN" => self.form(&named("Pattern", &operands), base, resources),
                _ => {}
            }
        }
    }
}

/// The same stream in fewer bytes for each level, or none where it stays as it is.
fn smaller(file: &File, num: u32, stream: &Stream, shown: &Shown, masks: &HashSet<u32>) -> [Option<Object>; 3] {
    let dict = &stream.dict;
    // Elsewhere, or for other programs to find without unpacking it.
    if dict.has("F") || dict.raw("Type").name() == Some("Metadata") {
        return Default::default();
    }
    let is_picture = file.get(dict, "Subtype").name() == Some("Image") && !image::is_stencil(file, dict);
    if is_picture && let Some(pictures) = smaller_picture(file, num, stream, shown, masks) {
        return pictures;
    }
    let packed = pack(file, stream);
    [packed.clone(), packed.clone(), packed]
}

/// Whether what a stream holds can be read to its end. If not, other programs may make something else of it.
fn is_whole(file: &File, stream: &Stream) -> bool {
    match file.filters(stream).first() {
        Some((name, _)) if matches!(name.as_str(), "FlateDecode" | "Fl") => {
            use miniz_oxide::inflate::{TINFLStatus, core::*};
            let (mut state, mut window) = (DecompressorOxide::new(), vec![0; TINFL_LZ_DICT_SIZE]);
            let (data, mut read, mut at) = (file.bytes(stream), 0, 0);
            loop {
                let flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER;
                let (status, used, written) = decompress(&mut state, &data[read..], &mut window, at, flags);
                read += used;
                at = (at + written) % TINFL_LZ_DICT_SIZE;
                if status != TINFLStatus::HasMoreOutput {
                    return status == TINFLStatus::Done;
                }
            }
        }
        Some((name, _)) if name == "BrotliDecode" => crate::filter::brotli_to(file.bytes(stream).as_ref(), &mut |_| true),
        _ => true,
    }
}

fn deflated(data: &[u8]) -> Vec<u8> {
    compress_to_vec_zlib(data, if data.len() > LONG { 6 } else { 9 })
}

/// A stream with other data in it, which is compressed by a filter.
pub(crate) fn refilled(dict: &Dict, data: Vec<u8>, filter: &str, params: Option<Dict>) -> Object {
    let mut dict = dict.clone();
    for key in ["Filter", "DecodeParms", "DP", "DL"] {
        dict.0.remove(key);
    }
    dict.0.insert("Filter".into(), Object::Name(filter.into()));
    dict.0.extend(params.map(|p| ("DecodeParms".into(), Object::Dict(p.into()))));
    Object::Stream(Stream { dict, data: Data::Owned(data.into()) }.into())
}

/// Any stream compressed better, if that is possible without a loss.
fn pack(file: &File, stream: &Stream) -> Option<Object> {
    let old = file.bytes(stream).len();
    if old < 32 || !is_whole(file, stream) {
        return None;
    }
    let (data, None) = file.decode_until_image(stream) else { return None };
    // As much as is ever unpacked, so there may be more.
    if data.is_empty() || data.len() >= 1 << 29 {
        return None;
    }
    let new = deflated(&data);
    // The words for the filter take some room too.
    let room = if stream.dict.has("Filter") { 0 } else { 20 };
    (new.len() + room < old).then(|| refilled(&stream.dict, new, "FlateDecode", None))
}

/// Pixels with 8 bits for each of some channels.
pub(crate) struct Pixels {
    pub(crate) data: Vec<u8>,
    pub(crate) size: (usize, usize),
    pub(crate) channels: usize,
}

/// Smaller versions of a picture, or none if nothing is known about it that would allow more than for any other stream.
fn smaller_picture(file: &File, num: u32, stream: &Stream, shown: &Shown, masks: &HashSet<u32>) -> Option<[Option<Object>; 3]> {
    let dict = &stream.dict;
    let filters = file.filters(stream);
    let codec = filters.last().map(|f| f.0.as_str()).unwrap_or_default();
    // Black and white with a codec made for that. Nothing here could do better.
    if matches!(codec, "JBIG2Decode" | "CCITTFaxDecode" | "CCF") {
        return None;
    }
    let is_jpeg = matches!(codec, "DCTDecode" | "DCT");
    let is_lossy = is_jpeg || codec == "JPXDecode";
    let int = |key: &str| file.get(dict, key).int().and_then(|v| usize::try_from(v).ok()).unwrap_or(0);
    let (width, height, bits) = (int("Width"), int("Height"), int("BitsPerComponent"));
    // Colours that stand for transparency have to stay exact, and colours mixed with a mask have to go with it pixel by pixel.
    let mask = file.get(dict, "SMask");
    let is_mixed = dict.has("Matte") || mask.dict().is_some_and(|m| m.has("Matte"));
    let samples = width.checked_mul(height)?.checked_mul(4)?;
    if is_mixed || file.get(dict, "Mask").array().is_some() || samples > MOST || !is_lossy && !matches!(bits, 8 | 16) {
        return None;
    }
    // JPEG 2000 can say it itself.
    let own = codec == "JPXDecode" && !dict.has("ColorSpace");
    let space = if own { image::jpx_space(&file.decode_until_image(stream).0)? } else { Space::new(file, dict.raw("ColorSpace"), &Dict::default(), 0)? };
    let channels = match &space {
        Space::Gray | Space::Rgb | Space::Cmyk | Space::Cal { .. } | Space::Icc(_) => space.components(),
        Space::Tint { inputs: 1, .. } => 1,
        // The numbers of a palette have no averages, and those of others are not what a JPEG is made for.
        _ => return None,
    };
    if !is_whole(file, stream) {
        return Some(Default::default());
    }

    // As many pixels as show at each level.
    let is_known = shown.operators <= OPERATORS;
    let factors = Level::ALL.map(|level| {
        let size = shown.sizes.get(&num).filter(|s| is_known && s.0 > 0.0 && s.1 > 0.0);
        let factor = size.map_or(1.0, |s| (width as f32 / (s.0 * level.limits().0)).min(height as f32 / (s.1 * level.limits().0)));
        if factor >= SPARE { factor } else { 1.0 }
    });
    let is_mask = masks.contains(&num);
    let pixels = eight_bits(image::whole(file, stream)?, channels)?;
    let (width, height) = pixels.size;
    let old = file.bytes(stream).len();
    let mut dict = dict.clone();
    if own {
        let name = ["DeviceGray", "DeviceRGB", "DeviceCMYK"][channels / 2];
        dict.0.insert("ColorSpace".into(), Object::Name(name.into()));
    }
    let dict = &dict;

    // First without a loss, which also tells photos from drawings.
    let exact = (!is_lossy).then(|| lossless(&pixels));
    let is_photo = !is_mask && (is_lossy || exact.as_ref().is_some_and(|e| looks_like_photo(&pixels, e.0.len())));
    let exact = exact.filter(|e| e.0.len() < old).map(|(data, params)| picture(dict, &pixels, data, "FlateDecode", params));
    let size_of = |o: &Option<Object>| o.as_ref().and_then(Object::stream).map_or(old, |s| file.bytes(s).len());
    // Colours below what is transparent are often black, and must not get into those beside them.
    let weights = mask.stream().and_then(|m| image::gray(file, m, &|_, _| 1, &mut |_| {}));
    let weights = weights.filter(|w| factors != [1.0; 3] && (w.1, w.2) == pixels.size).map(|w| w.0);

    let mut last: Option<(f32, Pixels)> = None;
    let mut made = [0, 1, 2].map(|i| {
        let (factor, (_, quality)) = (factors[i], Level::ALL[i].limits());
        if factor == 1.0 {
            // At the best level, a JPEG only changes if it is far too large.
            let again = is_photo && !(is_lossy && i == 0);
            let new = again.then(|| jpeg(&pixels, quality)).flatten();
            let new = new.filter(|n| (n.len() as f32) < size_of(&exact) as f32 * WORTH);
            return new.map(|n| picture(dict, &pixels, n, "DCTDecode", None)).or_else(|| exact.clone());
        }
        if last.as_ref().is_none_or(|l| l.0 != factor) {
            let less = |side: usize| ((side as f32 / factor).ceil() as usize).clamp(1, side);
            last = Some((factor, resample(&pixels, (less(width), less(height)), weights.as_deref())));
        }
        let fewer = &last.as_ref()?.1;
        let new = if is_photo {
            jpeg(fewer, quality).map(|n| picture(dict, fewer, n, "DCTDecode", None))
        } else {
            let (data, params) = lossless(fewer);
            Some(picture(dict, fewer, data, "FlateDecode", params))
        };
        new.filter(|n| size_of(&Some(n.clone())) < size_of(&exact)).or_else(|| exact.clone())
    });
    // Fewer pixels can take more room, as they are not as even. Then the better picture is also the smaller one.
    for i in 1..3 {
        if size_of(&made[i]) >= size_of(&made[i - 1]) {
            made[i] = made[i - 1].clone();
        }
    }
    Some(made)
}

/// The samples as bytes, or none if there are not as many channels as the colours need.
fn eight_bits(s: Samples, channels: usize) -> Option<Pixels> {
    if !matches!(s.components, 0) && s.components != channels || s.alpha.is_some() {
        return None;
    }
    let mut data = if s.bits == 16 { s.data.into_iter().step_by(2).collect() } else { s.data };
    // What is missing is black for every reader.
    data.resize(s.width * s.height * channels, 0);
    Some(Pixels { data, size: (s.width, s.height), channels })
}

/// The object for a picture with other pixels.
pub(crate) fn picture(dict: &Dict, pixels: &Pixels, data: Vec<u8>, filter: &str, params: Option<Dict>) -> Object {
    let mut dict = dict.clone();
    dict.0.insert("Width".into(), Object::Int(pixels.size.0 as i64));
    dict.0.insert("Height".into(), Object::Int(pixels.size.1 as i64));
    dict.0.insert("BitsPerComponent".into(), Object::Int(8));
    dict.0.remove("SMaskInData");
    refilled(&dict, data, filter, params)
}

/// Whether a picture is made of soft changes, for which a JPEG is right, and not of areas and lines, which it would blur.
/// `packed` is its size without a loss.
fn looks_like_photo(pixels: &Pixels, packed: usize) -> bool {
    let n = pixels.channels;
    let count = pixels.data.len() / n;
    let step = (count / 20_000).max(1);
    let colors: HashSet<&[u8]> = pixels.data.chunks_exact(n).step_by(step).collect();
    // A drawing takes far less than a bit for each sample.
    colors.len() > if n == 1 { 64 } else { 500 } && packed * 8 > pixels.data.len() * 6 / 5
}

pub(crate) fn jpeg(pixels: &Pixels, quality: u8) -> Option<Vec<u8>> {
    use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
    let (w, h) = (u16::try_from(pixels.size.0).ok()?, u16::try_from(pixels.size.1).ok()?);
    let mut out = vec![];
    let mut encoder = Encoder::new(&mut out, quality);
    encoder.set_optimized_huffman_tables(true);
    // Colours with half the pixels do not show at a lower quality.
    let is_fine = quality >= 85 || pixels.channels == 4;
    encoder.set_sampling_factor(if is_fine { SamplingFactor::R_4_4_4 } else { SamplingFactor::R_4_2_0 });
    let done = match pixels.channels {
        1 => encoder.encode(&pixels.data, w, h, ColorType::Luma),
        3 => encoder.encode(&pixels.data, w, h, ColorType::Rgb),
        // The encoder turns ink around, as Photoshop does. In a PDF it is as the numbers say.
        4 => encoder.encode(&pixels.data.iter().map(|v| 255 - v).collect::<Vec<_>>(), w, h, ColorType::CmykAsYcck),
        _ => return None,
    };
    done.ok().map(|_| out)
}

/// Compressed without a loss, with the parameters that undo it.
fn lossless(pixels: &Pixels) -> (Vec<u8>, Option<Dict>) {
    let plain = deflated(&pixels.data);
    let n = pixels.channels;
    let row = pixels.size.0 * n;
    // Each row as the difference to what is beside or above it, whichever gives the smallest numbers. As in a PNG.
    let mut out = Vec::with_capacity(pixels.data.len() + pixels.size.1);
    let mut above = &vec![0; row][..];
    let mut tries: [Vec<u8>; 5] = Default::default();
    for now in pixels.data.chunks_exact(row) {
        for (kind, line) in tries.iter_mut().enumerate() {
            line.clear();
            line.extend((0..row).map(|i| {
                let left = if i >= n { now[i - n] } else { 0 };
                let corner = if i >= n { above[i - n] } else { 0 };
                let guess = match kind {
                    0 => 0,
                    1 => left,
                    2 => above[i],
                    3 => ((left as u16 + above[i] as u16) / 2) as u8,
                    _ => paeth(left, above[i], corner),
                };
                now[i].wrapping_sub(guess)
            }));
        }
        let cost = |line: &[u8]| line.iter().map(|v| (*v as i8).unsigned_abs() as u64).sum::<u64>();
        let best = (0..5).min_by_key(|k| cost(&tries[*k])).unwrap_or(0);
        out.push(best as u8);
        out.extend(&tries[best]);
        above = now;
    }
    let rows = deflated(&out);
    if rows.len() + 60 >= plain.len() {
        return (plain, None);
    }
    let params = [("Predictor", 15), ("Colors", n), ("BitsPerComponent", 8), ("Columns", pixels.size.0)];
    (rows, Some(Dict(params.into_iter().map(|(k, v)| (Arc::from(k), Object::Int(v as i64))).collect())))
}

/// Whichever of the three is nearest to left + above - corner.
fn paeth(left: u8, above: u8, corner: u8) -> u8 {
    let (a, b, c) = (left as i16, above as i16, corner as i16);
    let (da, db, dc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
    if da <= db && da <= dc {
        left
    } else if db <= dc {
        above
    } else {
        corner
    }
}

/// Fewer pixels, each the average of the area it covers. With `weights`, some count more than others.
fn resample(from: &Pixels, (nw, nh): (usize, usize), weights: Option<&[u8]>) -> Pixels {
    let ((w, h), n) = (from.size, from.channels);
    // Which pixels go into a new one, and how much of each.
    let parts = |new: usize, all: usize, count: usize| {
        let (start, end) = (new as f64 * all as f64 / count as f64, (new + 1) as f64 * all as f64 / count as f64);
        (start as usize..(end.ceil() as usize).min(all)).map(move |i| (i, (end.min(i as f64 + 1.0) - start.max(i as f64)) as f32))
    };
    let across: Vec<Vec<(usize, f32)>> = (0..nw).map(|x| parts(x, w, nw).collect()).collect();
    let mut data = Vec::with_capacity(nw * nh * n);
    let (mut sums, mut totals) = (vec![0f32; nw * n], vec![0f32; nw]);
    for y in 0..nh {
        sums.fill(0.0);
        totals.fill(0.0);
        for (row, high) in parts(y, h, nh) {
            for (x, some) in across.iter().enumerate() {
                for (column, wide) in some {
                    let at = row * w + column;
                    // Never nothing, so that there is a colour everywhere.
                    let part = high * wide * weights.map_or(1.0, |m| m[at] as f32 + 1e-4);
                    totals[x] += part;
                    for (sum, v) in sums[x * n..][..n].iter_mut().zip(&from.data[at * n..]) {
                        *sum += part * *v as f32;
                    }
                }
            }
        }
        data.extend(sums.iter().enumerate().map(|(i, s)| (s / totals[i / n].max(f32::MIN_POSITIVE)).round() as u8));
    }
    Pixels { data, size: (nw, nh), channels: n }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something like a photo: soft changes with a little noise.
    fn photo(w: usize, h: usize, n: usize) -> Vec<u8> {
        let mut noise = 1u32;
        let mut value = |x: usize, y: usize, c: usize| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let wave = ((x as f32 / 23.0 + c as f32).sin() + (y as f32 / 31.0).cos()) * 50.0 + 120.0;
            (wave + (noise >> 28) as f32) as u8
        };
        (0..w * h * n).map(|i| value(i / n % w, i / n / w, i % n)).collect()
    }

    /// A page with pictures. Each has entries for its dictionary, its data, and how large it is shown in points.
    fn page(pictures: &[(&str, &[u8], f32)]) -> Document {
        let mut data = b"%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Kids[3 0 R]/Count 1>> endobj\n".to_vec();
        let (mut content, mut names) = (String::new(), String::new());
        for (i, (entries, bytes, size)) in pictures.iter().enumerate() {
            let num = i + 10;
            data.extend(format!("{num} 0 obj <</Type/XObject/Subtype/Image{entries}/Length {}>> stream\n", bytes.len()).bytes());
            data.extend(*bytes);
            data.extend(b"\nendstream endobj\n");
            names += &format!("/X{num} {num} 0 R");
            if *size > 0.0 {
                content += &format!("q {size} 0 0 {size} 0 0 cm /X{num} Do Q ");
            }
        }
        data.extend(
            format!(
                "3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents 4 0 R/Thumb 10 0 R/Resources<</XObject<<{names}>>>>>> endobj\n\
                 4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\n5 0 obj (Nobody uses this) endobj\ntrailer <</Root 1 0 R>>\n",
                content.len()
            )
            .bytes(),
        );
        Document::open(data).unwrap()
    }

    fn shrunk(document: &Document, level: Level) -> Document {
        let mut work = Shrinker::new(document);
        while work.step() {}
        assert_eq!(work.progress(), 1.0);
        document.reopen(work.finish(level)).unwrap()
    }

    /// The pictures on the page, by the number in their name.
    fn picture(document: &Document, number: usize) -> Stream {
        let resources = document.file.pages[0].resources.clone();
        let all = document.file.get(resources.dict().unwrap(), "XObject");
        document.file.get(all.dict().unwrap(), &format!("X{number}")).stream().unwrap().as_ref().clone()
    }

    fn about(s: &Stream) -> (i64, &str) {
        (s.dict.raw("Width").int().unwrap(), s.dict.raw("Filter").name().unwrap())
    }

    /// The mean difference between how two documents look.
    fn difference(a: &Document, b: &Document) -> f64 {
        let [a, b] = [a, b].map(|d| d.render(0, 1.0).unwrap().rgba);
        a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64
    }

    #[test]
    fn photos_get_the_pixels_that_show() {
        for (space, n) in [("DeviceGray", 1), ("DeviceRGB", 3), ("DeviceCMYK", 4)] {
            let entries = format!("/Width 600/Height 600/BitsPerComponent 8/ColorSpace/{space}");
            // Two inches on each side, so 300 dots per inch.
            let old = page(&[(&entries, &photo(600, 600, n), 144.0)]);
            let sizes = Level::ALL.map(|level| {
                let new = shrunk(&old, level);
                let wide = match level {
                    Level::Best => 600,
                    Level::Good => 300,
                    Level::Small => 192,
                };
                assert_eq!(about(&picture(&new, 10)), (wide, "DCTDecode"), "{space} {level:?}");
                let difference = difference(&old, &new);
                assert!(difference < 4.0, "{space} {level:?}: {difference}");
                new.file.data.len()
            });
            assert!(sizes[0] > sizes[1] && sizes[1] > sizes[2] && sizes[0] < 600 * 600 * n / 2, "{space}: {sizes:?}");
        }
    }

    #[test]
    fn drawings_stay_exact() {
        // Few colours in areas, a palette, black and white, a colour that is transparent, and one that is never shown.
        let areas: Vec<u8> = (0..300 * 300).flat_map(|i| if (i % 300 / 40 + i / 300 / 40) % 2 == 0 { [250, 240, 10] } else { [10, 20, 90] }).collect();
        let palette: Vec<u8> = (0..300 * 300).map(|i| (i / 7 % 3) as u8).collect();
        let bits: Vec<u8> = (0..38 * 300).map(|i| (i * 7 % 256) as u8).collect();
        let noise = photo(300, 300, 3);
        let rgb = "/Width 300/Height 300/BitsPerComponent 8/ColorSpace/DeviceRGB";
        let old = page(&[
            (rgb, &areas, 150.0),
            ("/Width 300/Height 300/BitsPerComponent 8/ColorSpace[/Indexed/DeviceRGB 2<FF000000FF000000FF>]", &palette, 20.0),
            ("/Width 300/Height 300/BitsPerComponent 1/ColorSpace/DeviceGray", &bits, 20.0),
            (&format!("{rgb}/Mask[0 90 0 90 0 90]"), &noise, 20.0),
            (rgb, &noise, 0.0),
        ]);
        let new = shrunk(&old, Level::Good);
        assert_eq!(difference(&old, &new), 0.0);
        for (i, data) in [&areas, &palette, &bits, &noise].into_iter().enumerate() {
            let s = picture(&new, 10 + i);
            assert_eq!(about(&s), (300, "FlateDecode"), "{i}");
            assert!(new.file.decode(&s) == **data, "{i}");
        }
        // Nobody knows how large the last one is, so it keeps its pixels.
        assert_eq!(about(&picture(&new, 14)).0, 300);
        assert!(new.file.data.len() < old.file.data.len() / 2);
    }

    #[test]
    fn masks_stay_with_their_pictures() {
        // A red disc on black that is transparent. The black must not get into the edge.
        let inside = |i: usize| (i % 400).abs_diff(200).pow(2) + (i / 400).abs_diff(200).pow(2) < 150 * 150;
        let colors: Vec<u8> = (0..160_000).flat_map(|i| if inside(i) { [255, 0, 0] } else { [0, 0, 0] }).collect();
        let mask: Vec<u8> = (0..160_000).map(|i| if inside(i) { 255 } else { 0 }).collect();
        let size = "/Width 400/Height 400/BitsPerComponent 8";
        let old = page(&[
            (&format!("{size}/ColorSpace/DeviceRGB/SMask 11 0 R"), &colors, 72.0),
            (&format!("{size}/ColorSpace/DeviceGray"), &mask, 0.0),
        ]);
        let new = shrunk(&old, Level::Small);
        let s = picture(&new, 10);
        let m = new.file.get(&s.dict, "SMask").stream().unwrap().as_ref().clone();
        assert_eq!((about(&s), about(&m)), ((96, "FlateDecode"), (96, "FlateDecode")));
        let (colors, mask) = (new.file.decode(&s), new.file.decode(&m));
        assert!(mask.iter().any(|a| !matches!(a, 0 | 255)), "soft at the edge");
        assert!(colors.chunks(3).zip(&mask).all(|(c, a)| *a == 0 || c[0] >= 254));
        assert!(difference(&old, &new) < 1.0);
        // One that is mixed with its mask stays as it is.
        let matte = page(&[
            (&format!("{size}/ColorSpace/DeviceRGB/SMask 11 0 R"), &photo(400, 400, 3), 72.0),
            (&format!("{size}/ColorSpace/DeviceGray/Matte[0 0 0]"), &mask_of(400), 0.0),
        ]);
        assert_eq!(about(&picture(&shrunk(&matte, Level::Small), 10)), (400, "FlateDecode"));
    }

    fn mask_of(side: usize) -> Vec<u8> {
        photo(side, side, 1)
    }

    #[test]
    fn the_same_is_there_once_and_the_unused_not_at_all() {
        let entries = "/Width 100/Height 100/BitsPerComponent 8/ColorSpace/DeviceRGB";
        let data = photo(100, 100, 3);
        let old = page(&[(entries, &data, 100.0), (entries, &data, 50.0)]);
        let new = shrunk(&old, Level::Best);
        assert!(new.file.data.windows(4).filter(|w| w == b"/DCT").count() == 1);
        // Also with fewer pixels, of which the larger one needs more.
        let less = shrunk(&page(&[(entries, &data, 10.0), (entries, &data, 30.0)]), Level::Small);
        assert!(about(&picture(&less, 10)) == (40, "DCTDecode") && less.file.data.windows(4).filter(|w| w == b"/DCT").count() == 1);
        assert!(!new.file.pages[0].dict.has("Thumb") && !new.file.data.windows(6).any(|w| w == b"Nobody"));
        // It can be changed afterwards, and made smaller once more without another loss.
        let turned = new.reopen(new.rotate_page(0, 1).unwrap().save()).unwrap();
        assert_eq!((turned.page_turn(0), difference(&shrunk(&turned, Level::Best), &turned)), (90, 0.0));
        // Locked ones stay locked.
        let locked = shrunk(&old.with_password("a").unwrap(), Level::Best);
        assert!(locked.has_password() && Document::open(locked.file.data.to_vec()).is_err_and(|e| e.needs_password()));
        assert_eq!(difference(&locked, &new), 0.0);
    }

    #[test]
    fn averages() {
        let from = Pixels { data: vec![0, 100, 200, 100, 200, 60], size: (3, 2), channels: 1 };
        assert_eq!(resample(&from, (1, 1), None).data, [110]);
        assert_eq!(resample(&from, (3, 1), None).data, [50, 150, 130]);
        // The middle one goes half to each side.
        assert_eq!(resample(&from, (2, 1), None).data, [83, 137]);
        assert_eq!(resample(&from, (1, 1), Some(&[0, 0, 255, 0, 0, 0])).data, [200]);
    }
}
