//! Fonts in a document have only the letters that it uses, often numbered in the order in which they first came. So after
//! redaction, a font could still tell which letters were there, and even spell a word. This makes such fonts anew, with only the
//! letters that are left and in the order of the alphabet, and changes all text in them to the new numbers.
use crate::annotate::{compressed, dict, name, numbers};
use crate::cff::{self, Keys, Letter};
use crate::document::{File, next_operator};
use crate::font::{Font, Glyph, win_ansi_byte};
use crate::object::{Dict, Object};
use crate::parser::Parser;
use crate::save::write_plain;
use crate::stand_in::standard_dict;
use crate::Document;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;
use std::sync::Arc;
use tiny_skia::{Path, PathSegment};

/// The code of a letter, and how many bytes it has.
type Code = (u32, u8);

/// A font that is made anew.
struct Traced {
    font: Arc<Font>,
    dict: Dict,
    used: BTreeMap<Code, Glyph>,
    codes: HashMap<Code, Vec<u8>>,
}

/// Something that draws, with the fonts that it names.
enum Drawn {
    Page(u32, usize),
    Stream(u32),
}

/// The object with the program of a font.
fn program_of(file: &File, font: &Dict) -> Option<u32> {
    let below = file.get(font, "DescendantFonts");
    let below = below.array().and_then(|a| a.first()).map(|o| file.resolve(o)).unwrap_or_default();
    let descriptor = file.get(below.dict().unwrap_or(font), "FontDescriptor");
    let programs = ["FontFile", "FontFile2", "FontFile3"].into_iter().map(|k| descriptor.dict().map(|d| d.raw(k).clone()));
    programs.flatten().find_map(|o| if let Object::Ref(num, _) = o { Some(num) } else { None })
}

/// What tells a font from others: its program, or else itself.
pub(crate) fn mark_of(file: &File, object: &Object) -> Option<u32> {
    let resolved = file.resolve(object);
    program_of(file, resolved.dict()?).or(if let Object::Ref(num, _) = object { Some(*num) } else { None })
}

/// The fonts that resources name.
fn fonts_in(file: &File, resources: &Dict) -> Vec<(Arc<str>, Object)> {
    let fonts = file.get(resources, "Font");
    fonts.dict().map(|d| d.0.iter().map(|(n, o)| (n.clone(), o.clone())).collect()).unwrap_or_default()
}

/// Goes through content and gives each text in one of the fonts to `each`, with the number of the font, which may return a new text.
/// `None` if a text is in a font that is set elsewhere.
fn texts(file: &File, data: &[u8], resources: &Dict, each: &mut dyn FnMut(u32, &[u8]) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let fonts: HashMap<Arc<str>, u32> = fonts_in(file, resources).into_iter().filter_map(|(n, o)| if let Object::Ref(num, _) = o { Some((n, num)) } else { None }).collect();
    let mut out = Vec::with_capacity(data.len());
    let mut p = Parser::content(data);
    let mut operands = vec![];
    // Whether a font was set, and which one.
    let mut now: (bool, Option<u32>) = (false, None);
    let mut stack = vec![];
    loop {
        let start = p.pos;
        let Some(op) = next_operator(&mut p, &mut operands) else { break };
        match op {
            b"q" => stack.push(now),
            b"Q" => now = stack.pop().unwrap_or(now),
            b"Tf" => now = (true, operands.first().and_then(Object::name).and_then(|n| fonts.get(n)).copied()),
            b"gs" => {
                let all = file.get(resources, "ExtGState");
                let state = all.dict().zip(operands.last().and_then(Object::name)).map(|(d, n)| file.get(d, n));
                if let Some([font, ..]) = state.as_ref().and_then(Object::dict).map(|d| file.get(d, "Font")).as_ref().and_then(Object::array) {
                    now = (true, if let Object::Ref(num, _) = font { Some(*num) } else { None });
                }
            }
            b"BI" => {
                p.inline_dict();
                let from = (p.pos + 1).min(data.len());
                p.pos = (crate::interpret::inline_end(data, from) + 2).min(data.len());
            }
            b"Tj" | b"TJ" | b"'" | b"\"" => {
                if !now.0 {
                    return None;
                }
                if let Some(font) = now.1 {
                    let mut changed = false;
                    let mut text = |o: &Object| match o.str().and_then(|s| each(font, s)) {
                        Some(new) => {
                            changed = true;
                            Object::Str(new.into())
                        }
                        None => o.clone(),
                    };
                    let new: Vec<Object> = operands
                        .iter()
                        .map(|o| if let Some(all) = o.array() { Object::Array(all.iter().map(&mut text).collect::<Vec<_>>().into()) } else { text(o) })
                        .collect();
                    if changed {
                        out.push(b'\n');
                        for operand in &new {
                            write_plain(&mut out, operand);
                            out.push(b' ');
                        }
                        out.extend(op);
                        continue;
                    }
                }
            }
            _ => {}
        }
        out.extend(&data[start..p.pos]);
    }
    Some(out)
}

/// What a letter draws that is made of content of its own.
type Proc = (Vec<u8>, Object);

/// The resources of such letters, without the pictures and the like that none of them uses any more.
fn still_used(file: &File, resources: &Dict, procs: &[&Proc]) -> Dict {
    let mut used: HashSet<Arc<str>> = HashSet::new();
    for (data, _) in procs {
        let (mut p, mut operands) = (Parser::content(data), vec![]);
        while let Some(op) = next_operator(&mut p, &mut operands) {
            used.extend(operands.iter().filter_map(|o| if let Object::Name(n) = o { Some(n.clone()) } else { None }));
            if op == b"BI" {
                p.inline_dict();
                p.pos = (crate::interpret::inline_end(data, (p.pos + 1).min(data.len())) + 2).min(data.len());
            }
        }
    }
    let mut new = resources.clone();
    for kind in ["XObject", "Pattern", "ExtGState", "Properties", "Font", "Shading"] {
        if let Some(all) = file.get(resources, kind).dict() {
            let mut all = all.clone();
            all.0.retain(|n, _| used.contains(n));
            new.0.insert(kind.into(), Object::Dict(all.into()));
        }
    }
    new
}

fn shape(path: Option<&Path>) -> Vec<u32> {
    let mut out = vec![];
    for segment in path.iter().flat_map(|p| p.segments()) {
        let (kind, points) = match segment {
            PathSegment::MoveTo(a) => (0, vec![a]),
            PathSegment::LineTo(a) => (1, vec![a]),
            PathSegment::QuadTo(a, b) => (2, vec![a, b]),
            PathSegment::CubicTo(a, b, c) => (3, vec![a, b, c]),
            PathSegment::Close => (4, vec![]),
        };
        out.push(kind);
        out.extend(points.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits()]));
    }
    out
}

impl Traced {
    fn name(&self, file: &File) -> String {
        let name = file.get(&self.dict, "BaseFont").name().unwrap_or("Font").to_string();
        name.split_once('+').filter(|(tag, _)| tag.len() == 6).map_or(name.clone(), |(_, name)| name.to_string())
    }

    /// What tells the text of each code.
    fn map(simple: bool, mut told: Vec<(u16, &str)>) -> String {
        let mut map = String::from("/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Adobe-Identity-UCS def /CMapType 2 def\n");
        map.push_str(if simple { "1 begincodespacerange <00> <FF> endcodespacerange\n" } else { "1 begincodespacerange <0000> <FFFF> endcodespacerange\n" });
        told.sort();
        for chunk in told.chunks(100) {
            let _ = writeln!(map, "{} beginbfchar", chunk.len());
            for (code, text) in chunk {
                let text: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
                let _ = if simple { writeln!(map, "<{code:02X}> <{text}>") } else { writeln!(map, "<{code:04X}> <{text}>") };
            }
            map.push_str("endbfchar\n");
        }
        map.push_str("endcmap CMapName currentdict /CMap defineresource pop end end");
        map
    }

    /// Gives each letter a new code, and returns the objects of the new font. The first is the font itself, without a number.
    fn renew(&mut self, file: &File) -> Option<Vec<(u32, Object)>> {
        struct Kind {
            text: Option<String>,
            outline: Option<Arc<Path>>,
            width: f32,
            space: bool,
            old: Vec<Code>,
            proc: Option<Proc>,
        }
        let drawn = self.font.type3.is_some();
        let procs = file.get(&self.dict, "CharProcs");
        // The font may give several names to the same one, so these are the objects as they are in the file.
        let proc_of = |glyph: &Glyph| -> Option<Proc> {
            let object = procs.dict()?.raw(self.font.name(glyph)?).clone();
            Some((file.decode(file.resolve(&object).stream()?), object))
        };
        let simple = self.dict.raw("DescendantFonts").is_null();
        // Only what a letter is and looks like decides about its place.
        let mut kinds: BTreeMap<_, Kind> = BTreeMap::new();
        for (code, glyph) in &self.used {
            let (text, outline) = (self.font.unicode(glyph), self.font.outline(glyph));
            let space = simple && glyph.is_space;
            if !simple && glyph.is_space {
                // Spaces between words apply to it, and not to a code of two bytes.
                return None;
            }
            let proc = proc_of(glyph).filter(|_| drawn);
            let data = proc.as_ref().map(|p| p.0.clone());
            let key = (text.is_none(), text.clone(), glyph.advance.to_bits(), space, shape(outline.as_deref()), data);
            kinds.entry(key).or_insert(Kind { text, outline, width: glyph.advance, space, old: vec![], proc }).old.push(*code);
        }
        let kinds: Vec<Kind> = kinds.into_values().collect();

        let codes: Vec<u16> = if simple {
            // The usual code of a letter if it has one. The one of the space widens it, so nothing else gets that.
            let usual = |k: &Kind| {
                let mut chars = k.text.as_ref()?.chars();
                let c = chars.next().filter(|_| chars.next().is_none())?;
                win_ansi_byte(if c == ' ' { '\u{a0}' } else { c }).filter(|b| *b != 32)
            };
            let mut taken = HashSet::from([32]);
            let first: Vec<Option<u8>> = kinds.iter().map(|k| if k.space { Some(32) } else { usual(k).filter(|b| taken.insert(*b)) }).collect();
            let mut free = (33..=126).chain(161..=255).chain(128..=160).chain(1..=31).chain([127, 0]).filter(|b| !taken.contains(b));
            first.into_iter().map(|b| b.or_else(|| free.next()).map(u16::from)).collect::<Option<_>>()?
        } else {
            (1..=u16::try_from(kinds.len()).ok()?).collect()
        };
        for (kind, code) in kinds.iter().zip(&codes) {
            let new = if simple { vec![*code as u8] } else { code.to_be_bytes().to_vec() };
            self.codes.extend(kind.old.iter().map(|old| (*old, new.clone())));
        }
        if kinds.is_empty() {
            return Some(vec![(0, Object::Dict(standard_dict("Helvetica").into()))]);
        }

        let mut names: Vec<String> = vec![];
        for (i, kind) in kinds.iter().enumerate() {
            let mut chars = kind.text.iter().flat_map(|t| t.chars());
            let named = match (chars.next(), chars.next()) {
                (Some(c), None) if (c as u32) < 0x10000 => format!("uni{:04X}", c as u32),
                _ => format!("letter{i}"),
            };
            names.push(if names.contains(&named) { format!("{named}.alt{i}") } else { named });
        }
        let map = Self::map(simple, kinds.iter().zip(&codes).filter_map(|(k, c)| Some((*c, k.text.as_deref()?))).collect());
        let mut objects = vec![];
        let mut add = |object: Object| {
            let number = file.fresh_number();
            objects.push((number, object));
            Object::Ref(number, 0)
        };
        let map = add(compressed(Dict::default(), map.as_bytes()));
        let encoding = || {
            let mut order: Vec<(u16, usize)> = codes.iter().enumerate().map(|(i, c)| (*c, i)).collect();
            order.sort();
            let different: Vec<Object> = order.into_iter().flat_map(|(code, i)| [Object::Int(code as i64), name(&names[i])]).collect();
            Object::Dict(Arc::new(dict([("Type", name("Encoding")), ("Differences", Object::Array(different.into()))])))
        };
        if drawn {
            let mut new = self.dict.clone();
            let scale = file.numbers(self.dict.raw("FontMatrix")).first().copied().unwrap_or(0.001) as f32 * 1000.0;
            if scale == 0.0 {
                return None;
            }
            let mut widths = [0.0f32; 256];
            kinds.iter().zip(&codes).for_each(|(k, c)| widths[*c as usize] = k.width / scale);
            let left: Vec<&Proc> = kinds.iter().filter_map(|k| k.proc.as_ref()).collect();
            if let Some(resources) = file.get(&self.dict, "Resources").dict() {
                new.0.insert("Resources".into(), Object::Dict(still_used(file, resources, &left).into()));
            }
            let procs = kinds.iter().zip(&names).filter_map(|(k, n)| Some((n.as_str().into(), k.proc.as_ref()?.1.clone()))).collect();
            new.0.extend(
                dict([
                    ("CharProcs", Object::Dict(Dict(procs).into())),
                    // This says that it is not known.
                    ("FontBBox", numbers([0.0; 4])),
                    ("FirstChar", Object::Int(0)),
                    ("LastChar", Object::Int(255)),
                    ("Widths", numbers(widths)),
                    ("Encoding", encoding()),
                    ("ToUnicode", map),
                ])
                .0,
            );
            ["FontDescriptor", "Name"].into_iter().for_each(|k| drop(new.0.remove(k)));
            objects.insert(0, (0, Object::Dict(new.into())));
            return Some(objects);
        }

        let letters: Vec<Letter> = kinds.iter().map(|k| Letter { outline: k.outline.as_deref(), width: k.width }).collect();
        let mut bounds = [0i32; 4];
        for b in kinds.iter().filter_map(|k| Some(k.outline.as_ref()?.bounds())) {
            bounds = [bounds[0].min(b.left() as i32 - 1), bounds[1].min(b.top() as i32 - 1), bounds[2].max(b.right() as i32 + 1), bounds[3].max(b.bottom() as i32 + 1)];
        }
        let plain: String = self.name(file).chars().filter(|c| c.is_ascii_alphanumeric() || "-_,".contains(*c)).collect();
        let tag = file.fresh_number();
        let tag: String = (0..6).map(|i| (b'A' + (tag / 26u32.pow(i) % 26) as u8) as char).collect();
        let full = format!("{tag}+{plain}");
        let program = cff::font(&full, &letters, &if simple { Keys::Names(&names) } else { Keys::Numbers(&codes) }, bounds);

        let below = file.get(&self.dict, "DescendantFonts");
        let below = below.array().and_then(|a| a.first()).map(|o| file.resolve(o)).unwrap_or_default();
        let about = file.get(below.dict().unwrap_or(&self.dict), "FontDescriptor");
        let mut descriptor = Dict::default();
        // The others could tell something about the letters.
        for key in ["ItalicAngle", "Ascent", "Descent", "CapHeight", "XHeight", "StemV", "StemH", "Leading", "FontFamily", "FontStretch", "FontWeight"] {
            let value = about.dict().map(|d| file.get(d, key)).unwrap_or_default();
            if !value.is_null() {
                descriptor.0.insert(key.into(), value);
            }
        }
        let flags = about.dict().and_then(|d| file.get(d, "Flags").int()).unwrap_or(0);
        let kind = if simple { "Type1C" } else { "CIDFontType0C" };
        descriptor.0.extend(
            dict([
                ("Type", name("FontDescriptor")),
                ("FontName", name(&full)),
                ("Flags", Object::Int(flags & !32 | 4)),
                ("FontBBox", numbers(bounds.map(|v| v as f32))),
                ("FontFile3", add(compressed(dict([("Subtype", name(kind))]), &program))),
            ])
            .0,
        );
        if simple && kinds.iter().all(|k| k.outline.is_none()) {
            // The program is damaged, and readers show a font of their own instead, as they should go on to do.
            descriptor.0.remove("FontFile3");
        }
        let descriptor = add(Object::Dict(descriptor.into()));
        let whole = if simple {
            let mut widths = [0.0f32; 256];
            kinds.iter().zip(&codes).for_each(|(k, c)| widths[*c as usize] = k.width);
            dict([
                ("Type", name("Font")),
                ("Subtype", name("Type1")),
                ("BaseFont", name(&full)),
                ("FirstChar", Object::Int(0)),
                ("LastChar", Object::Int(255)),
                ("Widths", numbers(widths)),
                ("Encoding", encoding()),
                ("FontDescriptor", descriptor),
                ("ToUnicode", map),
            ])
        } else {
            let info = dict([
                ("Registry", Object::Str(b"Adobe"[..].into())),
                ("Ordering", Object::Str(b"Identity"[..].into())),
                ("Supplement", Object::Int(0)),
            ]);
            let below = add(Object::Dict(Arc::new(dict([
                ("Type", name("Font")),
                ("Subtype", name("CIDFontType0")),
                ("BaseFont", name(&full)),
                ("CIDSystemInfo", Object::Dict(info.into())),
                ("FontDescriptor", descriptor),
                ("DW", Object::Int(0)),
                ("W", Object::Array(vec![Object::Int(1), numbers(kinds.iter().map(|k| k.width))].into())),
            ]))));
            dict([
                ("Type", name("Font")),
                ("Subtype", name("Type0")),
                ("BaseFont", name(&full)),
                ("Encoding", name("Identity-H")),
                ("DescendantFonts", Object::Array(vec![below].into())),
                ("ToUnicode", map),
            ])
        };
        objects.insert(0, (0, Object::Dict(whole.into())));
        Some(objects)
    }
}

impl Document {
    /// The marks of all fonts that a stream names, and those that it draws.
    pub(crate) fn font_marks(&self, stream: &Object, depth: usize, out: &mut HashSet<u32>) {
        let resolved = self.file.resolve(stream);
        let Some(stream) = resolved.stream().filter(|_| depth < 8) else { return };
        let resources = self.file.get(&stream.dict, "Resources");
        let Some(resources) = resources.dict() else { return };
        out.extend(fonts_in(&self.file, resources).iter().filter_map(|(_, o)| mark_of(&self.file, o)));
        let below = self.file.get(resources, "XObject");
        below.dict().iter().flat_map(|d| d.0.values()).for_each(|o| self.font_marks(o, depth + 1, out));
    }

    /// A version in which the fonts with these marks do not tell which letters were taken out, and the names of those for which that
    /// was not possible.
    pub(crate) fn without_traces(&self, marks: &HashSet<u32>) -> (Document, Vec<String>) {
        let file = &self.file;
        if marks.is_empty() {
            return (self.with([]), vec![]);
        }
        let objects = file.objects();
        let mut kept: HashSet<u32> = HashSet::new();
        let mut fonts: HashMap<u32, Traced> = HashMap::new();
        for (num, object) in &objects {
            let Some(dict) = object.dict() else { continue };
            if file.get(dict, "Type").name() != Some("Font") && !dict.has("BaseFont") && !dict.has("CharProcs") || dict.has("CIDSystemInfo") {
                continue;
            }
            // Others are not in the file, and have the usual codes.
            let inside = program_of(file, dict).is_some() || dict.has("CharProcs");
            if inside && mark_of(file, &Object::Ref(*num, 0)).is_some_and(|m| marks.contains(&m)) {
                let font = Arc::new(Font::new(file, dict));
                if font.type3.is_none() && font.substituted || font.is_vertical() {
                    kept.insert(*num);
                }
                fonts.insert(*num, Traced { font, dict: dict.clone(), used: BTreeMap::new(), codes: HashMap::new() });
            }
        }
        if fonts.is_empty() {
            return (self.with([]), vec![]);
        }

        // Fields of forms are written in these by programs that expect the old codes.
        let form = self.form();
        let shared = form.dict().map(|f| file.get(f, "DR")).unwrap_or_default();
        kept.extend(shared.dict().iter().flat_map(|d| fonts_in(file, d)).filter_map(|(_, o)| if let Object::Ref(num, _) = o { Some(num) } else { None }));

        // Everything that names one of them.
        let names = |resources: &Dict| {
            let states = file.get(resources, "ExtGState");
            let set = |o: &Object| file.resolve(o).dict().and_then(|d| Some(file.get(d, "Font").array()?.first()?.clone()));
            let mut all = fonts_in(file, resources).into_iter().map(|f| f.1).chain(states.dict().into_iter().flat_map(|d| d.0.values()).filter_map(set));
            all.any(|o| matches!(o, Object::Ref(num, _) if fonts.contains_key(&num)))
        };
        let mut drawn: Vec<(Drawn, Dict)> = vec![];
        let mut sound = true;
        for (index, page) in file.pages.iter().enumerate() {
            let resources = page.resources.dict().cloned().unwrap_or_default();
            if names(&resources) {
                match page.num {
                    Some(num) => drawn.push((Drawn::Page(num, index), resources)),
                    None => sound = false,
                }
            }
        }
        for (num, object) in &objects {
            match object {
                Object::Stream(s) => match file.get(&s.dict, "Resources").dict() {
                    Some(resources) if names(resources) => drawn.push((Drawn::Stream(*num), resources.clone())),
                    Some(_) => {}
                    // One without them uses those around it.
                    None if file.get(&s.dict, "Subtype").name() == Some("Form") => {
                        sound &= texts(file, &file.decode(s), &Dict::default(), &mut |_, _| None).is_some();
                    }
                    None => {}
                },
                // What the letters of other fonts draw is all below these resources.
                Object::Dict(d) if d.has("CharProcs") && file.get(d, "Resources").dict().is_some_and(names) => sound = false,
                _ => {}
            }
        }

        // First to know which letters are used, then to change them.
        let content: Vec<Vec<u8>> = drawn
            .iter()
            .map(|(what, _)| match what {
                Drawn::Page(_, index) => self.content_of(*index),
                Drawn::Stream(num) => file.object(*num).stream().map(|s| file.decode(s)).unwrap_or_default(),
            })
            .collect();
        for ((_, resources), data) in drawn.iter().zip(&content) {
            let mut each = |font: u32, text: &[u8]| {
                if let Some(traced) = fonts.get_mut(&font) {
                    let glyphs = traced.font.glyphs(text);
                    for glyph in glyphs {
                        traced.used.entry((glyph.code, glyph.count)).or_insert(glyph);
                    }
                }
                None
            };
            sound &= texts(file, data, resources, &mut each).is_some();
        }
        let mut changes = vec![];
        for (num, traced) in &mut fonts {
            if !sound || kept.contains(num) {
                kept.insert(*num);
                continue;
            }
            match traced.renew(file) {
                Some(mut objects) => {
                    objects[0].0 = *num;
                    changes.extend(objects);
                }
                None => drop(kept.insert(*num)),
            }
        }
        let mut each = |font: u32, text: &[u8]| {
            let traced = fonts.get(&font).filter(|_| !kept.contains(&font))?;
            Some(traced.font.glyphs(text).iter().flat_map(|g| traced.codes.get(&(g.code, g.count)).cloned().unwrap_or_default()).collect())
        };
        for ((what, resources), data) in drawn.iter().zip(&content) {
            let Some(new) = texts(file, data, resources, &mut each).filter(|n| n != data) else { continue };
            match what {
                Drawn::Page(num, index) => {
                    let stream = file.fresh_number();
                    changes.push((stream, compressed(Dict::default(), &new)));
                    let mut dict = (*file.pages[*index].dict).clone();
                    dict.0.insert("Contents".into(), Object::Ref(stream, 0));
                    changes.push((*num, Object::Dict(dict.into())));
                }
                Drawn::Stream(num) => {
                    let mut dict = file.object(*num).stream().map(|s| s.dict.clone()).unwrap_or_default();
                    ["DecodeParms", "Length"].into_iter().for_each(|k| drop(dict.0.remove(k)));
                    changes.push((*num, compressed(dict, &new)));
                }
            }
        }
        let mut names: Vec<String> = fonts.iter().filter(|(num, _)| kept.contains(num)).map(|(_, t)| t.name(file)).collect();
        names.sort();
        names.dedup();
        let mut new = self.with(changes);
        // It knows the old fonts by their numbers.
        new.cache = Default::default();
        (new, names)
    }

    /// What a page draws, in one piece.
    pub(crate) fn content_of(&self, page: usize) -> Vec<u8> {
        let mut data = vec![];
        let contents = self.file.get(&self.file.pages[page].dict, "Contents");
        for part in contents.array().unwrap_or(std::slice::from_ref(&contents)) {
            if let Some(stream) = self.file.resolve(part).stream() {
                data.extend(self.file.decode(stream));
                data.push(b'\n');
            }
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{PathBuilder, Rect};

    const FIRST: &str = "Zoë Quick met Ann";
    const SECOND: &str = "Quiet notes";

    /// Two pages with a line each, the second one in a form, in a font that numbers its letters in the order in which they come.
    fn file(simple: bool) -> Document {
        let mut order: Vec<char> = vec![];
        for c in FIRST.chars().chain(SECOND.chars()) {
            if !order.contains(&c) {
                order.push(c);
            }
        }
        let boxes: Vec<Path> = order.iter().map(|c| PathBuilder::from_rect(Rect::from_ltrb(50.0, 0.0, 450.0, 300.0 + *c as u32 as f32).unwrap())).collect();
        let letters: Vec<Letter> = boxes.iter().map(|b| Letter { outline: Some(b), width: 500.0 }).collect();
        let codes: Vec<u16> = (1..=order.len() as u16).collect();
        let names: Vec<String> = codes.iter().map(|c| format!("n{c}")).collect();
        let keys = if simple { Keys::Names(&names) } else { Keys::Numbers(&codes) };
        let program = cff::font("Test", &letters, &keys, [0, 0, 500, 700]);
        let hex = |text: &str| -> String {
            let code = |c| order.iter().position(|o| *o == c).unwrap() + 1;
            text.chars().map(|c| if simple { format!("{:02X}", code(c)) } else { format!("{:04X}", code(c)) }).collect()
        };
        let map: String = order.iter().enumerate().map(|(i, c)| if simple { format!("<{:02X}> <{:04X}>\n", i + 1, *c as u32) } else { format!("<{:04X}> <{:04X}>\n", i + 1, *c as u32) }).collect();
        let map = format!("begincmap 1 begincodespacerange {} endcodespacerange {} beginbfchar\n{map}endbfchar endcmap", if simple { "<00> <FF>" } else { "<0000> <FFFF>" }, order.len());
        let widths = "500 ".repeat(order.len());
        let about = "/FontDescriptor<</Type/FontDescriptor/FontName/ABCDEF+Test/Flags 4/FontFile3 8 0 R>>";
        let font = if simple {
            let names: String = names.iter().map(|n| format!("/{n}")).collect();
            format!("<</Type/Font/Subtype/Type1/BaseFont/ABCDEF+Test/FirstChar 1/LastChar {}/Widths[{widths}]/Encoding<</Differences[1{names}]>>{about}/ToUnicode 9 0 R>>", order.len())
        } else {
            format!("<</Type/Font/Subtype/Type0/BaseFont/ABCDEF+Test/Encoding/Identity-H/ToUnicode 9 0 R/DescendantFonts[<</Type/Font/Subtype/CIDFontType0\
                /BaseFont/ABCDEF+Test/CIDSystemInfo<</Registry(Adobe)/Ordering(Identity)/Supplement 0>>/W[1[{widths}]]{about}>>]>>")
        };
        let page = |num: u32, content: u32, resources: &str| format!("{num} 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents {content} 0 R/Resources<<{resources}>>>> endobj\n");
        let mut out = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count 2/Kids[3 0 R 4 0 R]>> endobj\n{}{}7 0 obj {font} endobj\n",
            page(3, 5, "/Font<</F 7 0 R>>"),
            page(4, 6, "/XObject<</X 10 0 R>>")
        )
        .into_bytes();
        let mut add = |num: u32, entries: &str, data: &[u8]| {
            out.extend(format!("{num} 0 obj <<{entries}/Length {}>> stream\n", data.len()).bytes());
            out.extend(data);
            out.extend(b"\nendstream endobj\n");
        };
        add(5, "", format!("BT /F 10 Tf 10 50 Td <{}> Tj ET", hex(FIRST)).as_bytes());
        add(6, "", b"/X Do");
        add(8, if simple { "/Subtype/Type1C" } else { "/Subtype/CIDFontType0C" }, &program);
        add(9, "", map.as_bytes());
        add(10, "/Type/XObject/Subtype/Form/BBox[0 0 200 100]/Resources<</Font<</F 7 0 R>>>>", format!("q BT /F 10 Tf 10 50 Td [<{}>] TJ ET Q", hex(SECOND)).as_bytes());
        out.extend(b"trailer <</Root 1 0 R>>");
        Document::open(out).unwrap()
    }

    fn text(document: &Document, page: usize) -> String {
        document.text(page).unwrap().into_iter().map(|c| c.text).collect()
    }

    #[test]
    fn fonts_forget_what_is_gone() {
        for simple in [true, false] {
            let old = file(simple);
            assert_eq!((text(&old, 0).as_str(), text(&old, 1).as_str()), (FIRST, SECOND));
            // "Quick" is at the letters 4 to 9, each 5 wide.
            let area = [10.0 + 4.0 * 5.0 + 0.2, 40.0, 10.0 + 9.0 * 5.0 - 0.2, 55.0];
            let new = old.redact(&[(0, area)]).unwrap();
            assert_eq!((new.texts.as_slice(), new.fonts.as_slice()), (&["Quick".to_string()][..], &[][..]));
            let new = Document::open(new.document.save()).unwrap();
            assert_eq!(text(&new, 0).split_whitespace().collect::<Vec<_>>(), ["Zoë", "met", "Ann"]);
            assert_eq!(text(&new, 1), SECOND);
            // The other page looks the same.
            let (a, b) = (old.render(1, 2.0).unwrap(), new.render(1, 2.0).unwrap());
            assert!(a.rgba.iter().zip(&b.rgba).all(|(a, b)| a.abs_diff(*b) < 8));

            // Only the letters that are left, each at its place in the alphabet, and no second font.
            let maps: Vec<String> = new.file.objects().iter().filter_map(|(_, o)| Some(String::from_utf8_lossy(&new.file.decode(o.stream()?)).into_owned())).filter(|t| t.contains("beginbfchar")).collect();
            assert_eq!(maps.len(), 1);
            let pairs: Vec<(u32, u32)> = maps[0]
                .lines()
                .filter_map(|l| l.strip_prefix('<')?.strip_suffix('>')?.split_once("> <"))
                .map(|(a, b)| (u32::from_str_radix(a, 16).unwrap(), u32::from_str_radix(b, 16).unwrap()))
                .collect();
            let mut left: Vec<u32> = "Zoë met AnnQuiet notes".chars().map(|c| c as u32).collect();
            left.sort();
            left.dedup();
            let mut told: Vec<u32> = pairs.iter().map(|p| p.1).collect();
            assert!(simple || told.is_sorted());
            told.sort();
            assert_eq!(told, left);
            let right = |(i, p): (usize, &(u32, u32))| if simple { p.0 == p.1 || *p == (0xA0, 32) } else { p.0 == i as u32 + 1 };
            assert!(pairs.iter().enumerate().all(right), "{pairs:?}");
            let programs = new.file.objects().iter().filter(|(_, o)| o.stream().is_some_and(|s| s.dict.has("Subtype") && !s.dict.has("BBox"))).count();
            assert_eq!(programs, 1);
        }
    }

    #[test]
    fn fonts_of_forms_stay_and_are_named() {
        let old = file(true);
        let root = old.file.resolve(old.file.trailer.raw("Root")).dict().unwrap().clone();
        let fonts = dict([("Font", Object::Dict(Arc::new(dict([("F", Object::Ref(7, 0))]))))]);
        let form = dict([("Fields", Object::Array(vec![].into())), ("DR", Object::Dict(fonts.into()))]);
        let mut root = root;
        root.0.insert("AcroForm".into(), Object::Dict(form.into()));
        let new = old.with([(1, Object::Dict(root.into()))]).redact(&[(0, [30.2, 40.0, 54.8, 55.0])]).unwrap();
        assert_eq!(new.fonts, ["Test"]);
        assert_eq!(text(&new.document, 1), SECOND);
    }
}
