//! Fonts that stand in for one of a document, for letters that it lacks or for a bold or italic look.
use crate::annotate::{compressed, dict, name, numbers};
use crate::document::File;
use crate::cff::{Keys, Letter};
use crate::font::{Font, Installed, plain_name, win_ansi_byte};
use crate::object::{Dict, Object};
use skrifa::raw::{FontRef, TableProvider};
use skrifa::Tag;
use std::fmt::Write;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Class {
    Sans,
    Serif,
    Mono,
}

/// What a font looks like, as far as its name and description tell.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Style {
    /// The name without anything about its style.
    pub family: String,
    pub class: Class,
    pub bold: bool,
    pub italic: bool,
}

/// The fonts of TeX: what their names begin with, their family, and whether they are bold or italic.
const TEX: [(&str, &str, Class, bool, bool); 22] = [
    ("cmbxti", "cm", Class::Serif, true, true),
    ("cmbx", "cm", Class::Serif, true, false),
    ("cmb", "cm", Class::Serif, true, false),
    ("cmti", "cm", Class::Serif, false, true),
    ("cmsl", "cm", Class::Serif, false, true),
    ("cmmi", "cm", Class::Serif, false, true),
    ("cmssbx", "cmss", Class::Sans, true, false),
    ("cmssi", "cmss", Class::Sans, false, true),
    ("cmss", "cmss", Class::Sans, false, false),
    ("cmtt", "cmtt", Class::Mono, false, false),
    ("cmr", "cm", Class::Serif, false, false),
    ("cmcsc", "cm", Class::Serif, false, false),
    ("sfbx", "sf", Class::Serif, true, false),
    ("sfti", "sf", Class::Serif, false, true),
    ("sfrm", "sf", Class::Serif, false, false),
    ("sfss", "sfss", Class::Sans, false, false),
    ("sftt", "sftt", Class::Mono, false, false),
    ("nimbusromno9lmedi", "nimbusromno9l", Class::Serif, true, false),
    ("nimbusromno9l", "nimbusromno9l", Class::Serif, false, false),
    ("nimbussanl", "nimbussanl", Class::Sans, false, false),
    ("lmroman", "lmroman", Class::Serif, false, false),
    ("lmsans", "lmsans", Class::Sans, false, false),
];

impl Style {
    pub(crate) fn of(file: &File, font: &Dict) -> Style {
        let below = file.get(font, "DescendantFonts");
        let below = below.array().and_then(|a| a.first()).map(|o| file.resolve(o)).unwrap_or_default();
        let descriptor = file.get(below.dict().unwrap_or(font), "FontDescriptor");
        let empty = Dict::default();
        let about = descriptor.dict().unwrap_or(&empty);
        let base = file.get(font, "BaseFont").name().unwrap_or_default().to_string();
        let number = |key: &str| file.get(about, key).num().unwrap_or(0.0);
        Style::named(&base, number("Flags") as i64, number("FontWeight"), number("ItalicAngle"))
    }

    fn named(base: &str, flags: i64, weight: f64, angle: f64) -> Style {
        let plain = plain_name(base);
        let has = |words: &[&str]| words.iter().any(|w| plain.contains(w));
        let bold = weight >= 700.0 || flags & 1 << 18 != 0 || has(&["bold", "demi", "black", "heavy"]);
        let italic = angle != 0.0 || flags & 1 << 6 != 0 || has(&["italic", "oblique"]) || base.ends_with("-It");
        if let Some((_, family, class, b, i)) = TEX.iter().find(|t| plain.starts_with(t.0)) {
            return Style { family: family.to_string(), class: *class, bold: bold || *b, italic: italic || *i || plain.ends_with("ital") };
        }
        let mono = has(&["courier", "mono", "consol", "typewriter"]) || flags & 1 != 0;
        let sans = has(&["helvetica", "arial", "sans", "calibri", "verdana", "tahoma", "segoe", "univers", "frutiger", "myriad", "gothic"]);
        let named = ["times", "serif", "roman", "georgia", "garamond", "cambria", "minion", "palatino", "bookman", "century", "caslon"];
        let serif = !sans && (has(&named) || flags & 2 != 0);
        let class = if mono { Class::Mono } else if serif { Class::Serif } else { Class::Sans };
        let mut family = plain.clone();
        for word in ["semibold", "demibold", "bold", "italic", "oblique", "demi", "black", "heavy", "medium", "light"] {
            family = family.replace(word, "");
        }
        Style { family, class, bold, italic }
    }

    fn standard(&self) -> &'static str {
        match (self.class, self.bold, self.italic) {
            (Class::Sans, false, false) => "Helvetica",
            (Class::Sans, false, true) => "Helvetica-Oblique",
            (Class::Sans, true, false) => "Helvetica-Bold",
            (Class::Sans, true, true) => "Helvetica-BoldOblique",
            (Class::Serif, false, false) => "Times-Roman",
            (Class::Serif, false, true) => "Times-Italic",
            (Class::Serif, true, false) => "Times-Bold",
            (Class::Serif, true, true) => "Times-BoldItalic",
            (Class::Mono, false, false) => "Courier",
            (Class::Mono, false, true) => "Courier-Oblique",
            (Class::Mono, true, false) => "Courier-Bold",
            (Class::Mono, true, true) => "Courier-BoldOblique",
        }
    }
}

enum Source {
    /// Another font of the same page.
    Page(Arc<str>, Arc<Font>),
    Standard(&'static str, Box<Font>),
    /// With the code, the character and the glyph of each letter.
    Installed(Installed, Vec<(u16, char, u32)>),
}

pub(crate) struct StandIn {
    source: Source,
    /// Whether nobody will see the difference: it is the same font, or one made to look like it.
    pub alike: bool,
    /// How much larger its letters have to be to look as high as the others.
    pub ratio: f32,
    /// Its object, and how many letters that has.
    object: Option<(usize, Vec<(u32, Object)>)>,
}

pub(crate) fn standard_dict(name_of: &str) -> Dict {
    dict([("Type", name("Font")), ("Subtype", name("Type1")), ("BaseFont", name(name_of)), ("Encoding", name("WinAnsiEncoding"))])
}

/// Whether a font allows to be put into documents, and in parts.
fn may_embed(font: &Installed) -> bool {
    let data = (*font.data.0).as_ref();
    let Ok(sfnt) = FontRef::from_index(data, font.data.1) else { return false };
    let rights = sfnt.os2().map_or(0, |t| t.fs_type());
    rights & 0xF != 2 && rights & 0x300 == 0
}

impl StandIn {
    pub(crate) fn on_page(name: Arc<str>, font: Arc<Font>) -> StandIn {
        StandIn { source: Source::Page(name, font), alike: false, ratio: 1.0, object: None }
    }

    /// The same font from the system, with this style.
    pub(crate) fn installed(style: &Style) -> Option<StandIn> {
        let names: &[&str] = match (style.bold, style.italic) {
            (false, false) => &[""],
            (true, false) => &["bold"],
            (false, true) => &["italic", "oblique"],
            (true, true) => &["bolditalic", "boldoblique"],
        };
        if style.family.len() < 3 {
            return None;
        }
        let font = names.iter().find_map(|n| Installed::named(&format!("{}{n}", style.family)))?;
        may_embed(&font).then_some(StandIn { source: Source::Installed(font, vec![]), alike: true, ratio: 1.0, object: None })
    }

    pub(crate) fn standard(file: &File, style: &Style) -> StandIn {
        let name = style.standard();
        let twins: &[&str] = match style.class {
            Class::Sans => &["arial", "helvetica", "liberationsans", "arimo", "nimbussan"],
            Class::Serif => &["times", "liberationserif", "tinos", "nimbusrom"],
            Class::Mono => &["courier", "liberationmono", "cousine", "nimbusmon"],
        };
        let narrow = ["narrow", "condensed", "rounded"].iter().any(|w| style.family.contains(w));
        let alike = !narrow && twins.iter().any(|t| style.family.starts_with(t));
        StandIn { source: Source::Standard(name, Box::new(Font::new(file, &standard_dict(name)))), alike, ratio: 1.0, object: None }
    }

    /// Any font of the system with this character.
    pub(crate) fn with(c: char) -> Option<StandIn> {
        let font = Installed::with(c).filter(may_embed)?;
        Some(StandIn { source: Source::Installed(font, vec![]), alike: false, ratio: 1.0, object: None })
    }

    /// The code of a character, and how wide it is in thousandths of the text size.
    pub(crate) fn encode(&mut self, c: char) -> Option<(Vec<u8>, f32)> {
        match &mut self.source {
            Source::Page(_, font) => {
                let code = font.encode(c)?;
                let wide = font.glyphs(&code).first()?.advance;
                Some((code, wide))
            }
            Source::Standard(_, font) => {
                let code = vec![win_ansi_byte(c)?];
                let wide = font.glyphs(&code).first()?.advance;
                Some((code, wide))
            }
            Source::Installed(font, glyphs) => {
                let glyph = font.program.by_char(c)?;
                let wide = font.program.advance(glyph)?;
                if !c.is_whitespace() {
                    font.program.outline(glyph)?;
                }
                let code = glyphs.iter().find(|g| g.1 == c).map(|g| g.0).unwrap_or_else(|| {
                    // Not in the order in which they come, as that could tell what a word was that is no longer there.
                    // The few characters that do not fit get codes that stand for none.
                    let large = glyphs.iter().filter(|g| g.1 as u32 > 0xFFFF).count() as u16;
                    let code = u16::try_from(c as u32).unwrap_or(0xD800 + large);
                    glyphs.push((code, c, glyph));
                    code
                });
                Some((code.to_be_bytes().to_vec(), wide))
            }
        }
    }

    /// How far a letter reaches up, in thousandths of the text size.
    pub(crate) fn top(&self, c: char) -> Option<f32> {
        match &self.source {
            Source::Page(_, font) => top(font, c),
            Source::Standard(_, font) => top(font, c),
            Source::Installed(font, _) => Some(font.program.outline(font.program.by_char(c)?)?.bounds().bottom()),
        }
    }

    /// See `Font::em`.
    pub(crate) fn em(&self) -> f32 {
        if let Source::Page(_, font) = &self.source { font.em() } else { 1.0 }
    }

    pub(crate) fn is_of_page(&self) -> bool {
        matches!(self.source, Source::Page(..))
    }

    /// Adds it to the fonts of a page, and returns its name there. `None` if it can not be written.
    pub(crate) fn add(&mut self, file: &File, fonts: &mut Dict, objects: &mut Vec<(u32, Object)>) -> Option<Arc<str>> {
        let count = match &self.source {
            Source::Page(name, _) => return Some(name.clone()),
            Source::Standard(wanted, _) => {
                // The page may have it from an earlier change.
                let same = |o: &Object| {
                    let font = file.resolve(o);
                    let is = |key: &str, value: &str| font.dict().is_some_and(|d| file.get(d, key).name() == Some(value));
                    let given = font.dict().is_some_and(|d| d.has("Widths") || d.has("FontDescriptor") || d.has("ToUnicode"));
                    is("BaseFont", wanted) && is("Encoding", "WinAnsiEncoding") && !given
                };
                if let Some((name, _)) = fonts.0.iter().find(|(_, o)| same(o)) {
                    return Some(name.clone());
                }
                0
            }
            Source::Installed(_, glyphs) => glyphs.len(),
        };
        if self.object.as_ref().is_none_or(|o| o.0 != count) {
            let made = match &self.source {
                Source::Standard(name, _) => vec![(file.fresh_number(), Object::Dict(standard_dict(name).into()))],
                Source::Installed(font, glyphs) => embedded(file, font, glyphs)?,
                Source::Page(..) => vec![],
            };
            self.object = Some((count, made));
        }
        let made = &self.object.as_ref()?.1;
        let number = made.first()?.0;
        objects.extend(made.iter().cloned());
        let free = (1..).map(|n| format!("PfT{n}")).find(|n| !fonts.has(n))?;
        fonts.0.insert(free.as_str().into(), Object::Ref(number, 0));
        Some(free.into())
    }
}

pub(crate) fn top(font: &Font, c: char) -> Option<f32> {
    let code = font.encode(c)?;
    Some(font.outline(font.glyphs(&code).first()?)?.bounds().bottom())
}

/// The objects of a font with only some of its letters. The font itself comes first.
fn embedded(file: &File, font: &Installed, glyphs: &[(u16, char, u32)]) -> Option<Vec<(u32, Object)>> {
    let data = (*font.data.0).as_ref();
    let mut glyphs = glyphs.to_vec();
    glyphs.sort();
    let mut remapper = subsetter::GlyphRemapper::new();
    glyphs.iter().for_each(|g| {
        remapper.remap(g.2 as u16);
    });
    let small = subsetter::subset(data, font.data.1, &remapper).ok()?;
    let sfnt = FontRef::from_index(data, font.data.1).ok()?;
    let subset = FontRef::new(&small).ok()?;
    let per_em = 1000.0 / sfnt.head().ok()?.units_per_em() as f32;
    let head = sfnt.head().ok()?;
    let bbox = [head.x_min(), head.y_min(), head.x_max(), head.y_max()].map(|v| v as f32 * per_em);
    let hhea = sfnt.hhea().ok()?;
    let (ascent, descent) = (hhea.ascender().to_i16() as f32 * per_em, hhea.descender().to_i16() as f32 * per_em);
    let angle = sfnt.post().map_or(0.0, |p| p.italic_angle().to_f64() as f32);
    let bold = sfnt.os2().is_ok_and(|t| t.us_weight_class() >= 600);

    let full = sfnt.name().ok().and_then(|table| {
        let wanted = table.name_record().iter().find(|r| r.name_id().to_u16() == 6)?;
        Some(wanted.string(table.string_data()).ok()?.to_string())
    });
    let full: String = full.unwrap_or("Font".into()).chars().filter(|c| c.is_ascii_graphic() && !"()<>[]{}/%#".contains(*c)).collect();
    // The tag says that letters are missing, and tells this one from others.
    let number = file.fresh_number();
    let tag: String = (0..6).map(|i| (b'A' + (number / 26u32.pow(i) % 26) as u8) as char).collect();
    let full = format!("{tag}+{full}");

    let mut map = String::from(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Adobe-Identity-UCS def /CMapType 2 def\n\
         1 begincodespacerange <0000> <FFFF> endcodespacerange\n",
    );
    for chunk in glyphs.chunks(100) {
        let _ = writeln!(map, "{} beginbfchar", chunk.len());
        for (code, c, _) in chunk {
            let mut units = [0; 2];
            let text = c.encode_utf16(&mut units).iter().fold(String::new(), |mut t, u| {
                let _ = write!(t, "{u:04X}");
                t
            });
            let _ = writeln!(map, "<{code:04X}> <{text}>");
        }
        map.push_str("endbfchar\n");
    }
    map.push_str("endcmap CMapName currentdict /CMap defineresource pop end end");

    let width = |g: &(u16, char, u32)| font.program.advance(g.2).unwrap_or(0.0);
    let widths = glyphs.iter().flat_map(|g| [Object::Int(g.0 as i64), numbers([width(g)])]);
    // Those go by glyphs, and two letters can share one. So this kind of font is written with the codes as they are.
    let cff = subset.table_data(Tag::new(b"CFF ")).map(|_| {
        let outlines: Vec<_> = glyphs.iter().map(|g| font.program.outline(g.2)).collect();
        let letters: Vec<Letter> = glyphs.iter().zip(&outlines).map(|(g, o)| Letter { outline: o.as_deref(), width: width(g) }).collect();
        let codes: Vec<u16> = glyphs.iter().map(|g| g.0).collect();
        crate::cff::font(&full, &letters, &Keys::Numbers(&codes), bbox.map(|v| v as i32))
    });
    let info = dict([
        ("Registry", Object::Str(b"Adobe"[..].into())),
        ("Ordering", Object::Str(b"Identity"[..].into())),
        ("Supplement", Object::Int(0)),
    ]);
    let mut objects = vec![];
    let mut add = |object: Object| {
        let number = file.fresh_number();
        objects.push((number, object));
        Object::Ref(number, 0)
    };
    let is_cff = cff.is_some();
    let program = match cff {
        Some(cff) => compressed(dict([("Subtype", name("CIDFontType0C"))]), &cff),
        None => compressed(dict([("Length1", Object::Int(small.len() as i64))]), &small),
    };
    let program = add(program);
    let map = add(compressed(Dict::default(), map.as_bytes()));
    let descriptor = add(Object::Dict(Arc::new(dict([
        ("Type", name("FontDescriptor")),
        ("FontName", name(&full)),
        ("Flags", Object::Int(4 | if angle != 0.0 { 64 } else { 0 })),
        ("FontBBox", numbers(bbox)),
        ("ItalicAngle", Object::Real(angle as f64)),
        ("Ascent", Object::Real(ascent as f64)),
        ("Descent", Object::Real(descent as f64)),
        ("CapHeight", Object::Real(ascent as f64)),
        ("StemV", Object::Int(if bold { 140 } else { 80 })),
        (if is_cff { "FontFile3" } else { "FontFile2" }, program),
    ]))));
    let mut below = dict([
        ("Type", name("Font")),
        ("Subtype", name(if is_cff { "CIDFontType0" } else { "CIDFontType2" })),
        ("BaseFont", name(&full)),
        ("CIDSystemInfo", Object::Dict(info.into())),
        ("FontDescriptor", descriptor),
        ("DW", Object::Int(0)),
        ("W", Object::Array(widths.collect::<Vec<_>>().into())),
    ]);
    if !is_cff {
        let mut bytes = vec![0; glyphs.last().map_or(0, |g| g.0 as usize * 2 + 2)];
        for (code, _, glyph) in &glyphs {
            let at = *code as usize * 2;
            bytes[at..at + 2].copy_from_slice(&remapper.get(*glyph as u16).unwrap_or(0).to_be_bytes());
        }
        let places = add(compressed(Dict::default(), &bytes));
        below.0.insert("CIDToGIDMap".into(), places);
    }
    let below = add(Object::Dict(below.into()));
    let whole = dict([
        ("Type", name("Font")),
        ("Subtype", name("Type0")),
        ("BaseFont", name(&full)),
        ("Encoding", name("Identity-H")),
        ("DescendantFonts", Object::Array(vec![below].into())),
        ("ToUnicode", map),
    ]);
    objects.insert(0, (number, Object::Dict(whole.into())));
    Some(objects)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_tell_the_style() {
        let style = |name: &str| Style::named(name, 4, 0.0, 0.0);
        let is = |name: &str, family: &str, class: Class, bold: bool, italic: bool| {
            assert_eq!(style(name), Style { family: family.into(), class, bold, italic }, "{name}");
        };
        is("ABCDEF+Arial,Bold", "arial", Class::Sans, true, false);
        is("TimesNewRomanPS-BoldItalicMT", "timesnewroman", Class::Serif, true, true);
        is("XYZABC+CMBX12", "cm", Class::Serif, true, false);
        is("CMR10", "cm", Class::Serif, false, false);
        is("Calibri-Light", "calibri", Class::Sans, false, false);
        assert_eq!(style("Helvetica").standard(), "Helvetica");
    }
}
