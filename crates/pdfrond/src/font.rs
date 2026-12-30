//! Fonts: mapping character codes to outlines, widths and Unicode.
use crate::document::File;
use crate::object::{Dict, Object, Stream};
use crate::tables::*;
use hayro_cmap::{BfString, CMap, CMapName, CidFamily, WritingMode, load_embedded};
use skrifa::font::Kind;
use skrifa::raw::ps::cff::CffFontRef;
use skrifa::raw::FontRef;
use skrifa::{DrawMemory, GlyphId, GlyphSource, GlyphSourceOrder, PathSink, ScalerFont, Tag};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use tiny_skia::{Path, PathBuilder, Transform};

/// Outlines use 1000 units per em.
pub(crate) struct Program {
    font: skrifa::Font,
    scaler: ScalerFont,
    outlines: RwLock<HashMap<u32, Option<Arc<Path>>>>,
}

struct Sink(PathBuilder);
impl PathSink for Sink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to(cx, cy, x, y);
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.cubic_to(ax, ay, bx, by, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

/// The East Asian writing a font is for. Their fonts are too large to include, so they come from the system.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Script {
    Japanese,
    Korean,
    SimplifiedChinese,
    TraditionalChinese,
    /// Any font with this character, for text boxes.
    Character(char),
}

/// What a font that is missing from a document should look like.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Wanted {
    pub script: Script,
    pub serif: bool,
    pub bold: bool,
}

/// The data of a font file and the index of the font in it.
pub type SystemFont = (Arc<dyn AsRef<[u8]> + Send + Sync>, u32);

static SYSTEM_FONTS: OnceLock<fn(Wanted) -> Option<SystemFont>> = OnceLock::new();

/// Sets where fonts for East Asian text come from if a document lacks them. Only the first call counts.
pub fn set_system_fonts(find: fn(Wanted) -> Option<SystemFont>) {
    let _ = SYSTEM_FONTS.set(find);
}

/// Finds an installed font by its name, as `plain_name` writes it.
static NAMED_FONTS: OnceLock<fn(&str) -> Option<SystemFont>> = OnceLock::new();

/// Sets where fonts come from that are looked for by name. Only the first call counts.
pub fn set_named_fonts(find: fn(&str) -> Option<SystemFont>) {
    let _ = NAMED_FONTS.set(find);
}

/// The name of a font without what differs between programs: `ABCDEF+Arial,Bold` and `Arial-BoldMT` are both `arialbold`.
pub fn plain_name(name: &str) -> String {
    let name = name.split_once('+').map_or(name, |(tag, rest)| if tag.len() == 6 { rest } else { name });
    let name = name.replace("PSMT", "").replace("PS-", "-").replace("Regular", "");
    let name = name.strip_suffix("MT").or(name.strip_suffix("PS")).unwrap_or(&name);
    name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// A font of the system that is to go into a document.
pub(crate) struct Installed {
    pub program: Arc<Program>,
    pub data: SystemFont,
}

impl Installed {
    pub(crate) fn named(name: &str) -> Option<Installed> {
        static KNOWN: Mutex<BTreeMap<String, Option<(Arc<Program>, SystemFont)>>> = Mutex::new(BTreeMap::new());
        let find = NAMED_FONTS.get()?;
        let mut known = KNOWN.lock().unwrap();
        let found = known.entry(name.to_string()).or_insert_with(|| {
            let data = find(name)?;
            Some((Arc::new(Program::load(data.0.clone(), data.1)?), data))
        });
        found.clone().map(|(program, data)| Installed { program, data })
    }

    pub(crate) fn with(c: char) -> Option<Installed> {
        let data = SYSTEM_FONTS.get()?(Wanted { script: Script::Character(c), serif: false, bold: false })?;
        Some(Installed { program: program_with(c)?, data })
    }
}

impl Program {
    fn system(wanted: Wanted) -> Option<Program> {
        let (data, index) = SYSTEM_FONTS.get()?(wanted)?;
        Self::load(data, index)
    }

    fn load(data: Arc<dyn AsRef<[u8]> + Send + Sync>, index: u32) -> Option<Program> {
        let font = skrifa::Font::new(data, index)?;
        let scaler = ScalerFont::unhinted(font.clone(), Some(1000.0));
        Some(Program { font, scaler, outlines: Default::default() })
    }

    fn new(data: Vec<u8>) -> Option<Program> {
        let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(data);
        let mut font = skrifa::Font::new(data.clone(), 0)?;
        // Some embedded OpenType fonts lack `maxp`, so read the CFF table on its own.
        if matches!(font.kind(), Kind::Sfnt(..)) && font.num_glyphs() == 0 {
            let bytes = (*data).as_ref();
            let sfnt = FontRef::from_index(bytes, 0).ok()?;
            let record = sfnt.table_directory().table_records().iter().find(|r| r.tag() == Tag::new(b"CFF "))?;
            let start = record.offset() as usize;
            let cff: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(bytes.get(start..start.checked_add(record.length() as usize)?)?.to_vec());
            font = skrifa::Font::new(cff, 0)?;
        }
        let scaler = ScalerFont::unhinted(font.clone(), Some(1000.0));
        Some(Program { font, scaler, outlines: Default::default() })
    }

    pub(crate) fn is_sfnt(&self) -> bool {
        matches!(self.font.kind(), Kind::Sfnt(..))
    }
    fn by_name(&self, name: &str) -> Option<u32> {
        self.font.glyph_by_name(name).map(|g| g.to_u32()).filter(|g| *g != 0)
    }
    pub(crate) fn by_char(&self, c: char) -> Option<u32> {
        self.font.charmap().map_unicode(c).map(|g| g.to_u32()).filter(|g| *g != 0)
    }
    fn by_cmap(&self, platform: u16, encoding: u16, code: u32) -> Option<u32> {
        let charmap = self.font.charmap();
        charmap
            .encodings()
            .find(|e| e.sfnt_ids() == Some((platform, encoding)))
            .and_then(|e| charmap.map_code(e, code))
            .map(|g| g.to_u32())
            .filter(|g| *g != 0)
    }
    fn has_cmap(&self, platform: u16, encoding: u16) -> bool {
        self.font.charmap().encodings().any(|e| e.sfnt_ids() == Some((platform, encoding)))
    }
    fn cff(&self) -> Option<&CffFontRef<'_>> {
        self.font.outline_glyphs_with(GlyphSourceOrder::new(&[GlyphSource::Cff])).cff_font()
    }
    fn builtin(&self, code: u8) -> Option<u32> {
        match self.font.kind() {
            Kind::Type1(t) => t.encoding()?.map(code),
            Kind::Cff(cff, _) => cff.encoding()?.map(code),
            Kind::Sfnt(..) => self.cff()?.encoding()?.map(code),
        }
        .map(|g| g.to_u32())
    }
    fn name_of(&self, glyph: u32) -> Option<String> {
        let name = self.font.glyph_name(GlyphId::new(glyph))?;
        (!name.is_synthesized()).then(|| name.as_str().to_string())
    }
    pub(crate) fn advance(&self, glyph: u32) -> Option<f32> {
        self.is_sfnt().then(|| {
            self.font.glyph_metrics().h_advance(GlyphId::new(glyph)) * 1000.0 / self.font.units_per_em() as f32
        })
    }
    pub(crate) fn outline(&self, glyph: u32) -> Option<Arc<Path>> {
        if let Some(path) = self.outlines.read().unwrap().get(&glyph) {
            return path.clone();
        }
        let mut sink = Sink(PathBuilder::new());
        let path = self
            .scaler
            .outline(GlyphId::new(glyph))
            .and_then(|o| o.draw(DrawMemory::Scratch, &mut sink).ok())
            .and_then(|_| sink.0.finish())
            .map(Arc::new);
        self.outlines.write().unwrap().insert(glyph, path.clone());
        path
    }
}

pub struct Type3 {
    pub matrix: [f64; 6],
    pub resources: Object,
    pub procs: Vec<Option<Arc<Stream>>>,
}

enum Encoder {
    Simple { glyphs: Vec<u32>, widths: Vec<f32>, stretch: Vec<f32> },
    Composite { cmap: CMap, cid_to_gid: Option<Vec<u8>>, widths: HashMap<u32, f32>, default_width: f32, collection: Option<CMap>, by_cid: bool, vertical: Vertical },
}

#[derive(Default)]
struct Vertical {
    on: bool,
    default: (f32, f32),
    /// Advance, then the origin offset.
    metrics: HashMap<u32, [f32; 3]>,
}

pub struct Font {
    pub look: crate::collect::Look,
    /// Tells it from all others, for as long as the app runs.
    pub number: usize,
    encoder: Encoder,
    program: Option<Program>,
    pub type3: Option<Type3>,
    names: Vec<Option<String>>,
    to_unicode: Option<CMap>,
    /// The codes for each character, once somebody asks.
    codes: OnceLock<HashMap<char, Vec<Vec<u8>>>>,
    pub substituted: bool,
    pub missing_cjk: bool,
}

pub struct Glyph {
    pub code: u32,
    /// How many bytes the code has.
    pub count: u8,
    pub id: u32,
    /// In thousandths of an em.
    pub advance: f32,
    /// Horizontal stretch for substituted fonts.
    pub stretch: f32,
    /// A one byte code 32, to which word spacing applies.
    pub is_space: bool,
    pub origin: (f32, f32),
}

pub(crate) fn unicode_of_name(name: &str) -> Option<String> {
    if let Some(s) = glyph_names::get(name).or_else(|| tex_glyph_names::get(name)) {
        return Some(s.to_string());
    }
    let hex = |s: &str| u32::from_str_radix(s, 16).ok().and_then(char::from_u32).map(String::from);
    if let Some(h) = name.strip_prefix("uni").and_then(|h| h.get(..4)) {
        return hex(h);
    }
    if let Some(h) = name.strip_prefix('u').filter(|h| (4..=6).contains(&h.len())) {
        return hex(h);
    }
    let base = name.split('.').next().filter(|b| !b.is_empty() && b.len() < name.len())?;
    unicode_of_name(base)
}

/// Names such as `g0024` (hexadecimal) or `g36` and `g1009` (decimal) give the glyph index itself.
fn glyph_number(name: &str) -> Option<u32> {
    let digits = name.strip_prefix(['g', 'G'])?;
    let hex = digits.len() == 4 && (digits.starts_with('0') || digits.parse::<u32>().is_err());
    if hex { u32::from_str_radix(digits, 16).ok() } else { digits.parse().ok() }
}

struct Substitute {
    data: &'static [u8],
    metrics: Option<&'static phf::Map<&'static str, f32>>,
    /// The code page of a symbol font.
    symbols: Option<fn(u8) -> Option<&'static str>>,
}

fn substitute(name: &str, flags: i64, weight: f64, italic_angle: f64) -> Substitute {
    let name = name.split_once('+').map_or(name, |(tag, rest)| if tag.len() == 6 { rest } else { name });
    let lower = name.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    macro_rules! font {
        ($file:literal, $metrics:expr) => {
            Substitute { data: include_bytes!(concat!("../assets/fonts/Foxit", $file, ".pfb")), metrics: $metrics, symbols: None }
        };
    }
    if has(&["dingbats"]) {
        return Substitute { symbols: Some(zapf_dings::get), ..font!("Dingbats", Some(&metrics::ZAPF_DING_BATS)) };
    }
    if lower == "symbol" || lower.starts_with("symbol,") || lower == "symbolmt" {
        return Substitute { symbols: Some(symbol::get), ..font!("Symbol", Some(&metrics::SYMBOL)) };
    }
    let bold = weight >= 700.0 || flags & 1 << 18 != 0 || has(&["bold", "demi", "black", "heavy"]);
    let italic = italic_angle != 0.0 || flags & 1 << 6 != 0 || has(&["italic", "oblique"]);
    let mono = has(&["courier", "mono", "consol"]) || flags & 1 != 0;
    let sans = has(&["helvetica", "arial", "sans", "calibri", "verdana", "tahoma"]);
    let serif = !sans && (has(&["times", "serif", "roman", "georgia", "garamond", "cambria"]) || flags & 2 != 0);
    match (mono, serif, bold, italic) {
        (true, _, false, false) => font!("Fixed", Some(&metrics::COURIER)),
        (true, _, true, false) => font!("FixedBold", Some(&metrics::COURIER_BOLD)),
        (true, _, false, true) => font!("FixedItalic", Some(&metrics::COURIER_OBLIQUE)),
        (true, _, true, true) => font!("FixedBoldItalic", Some(&metrics::COURIER_BOLD_OBLIQUE)),
        (_, true, false, false) => font!("Serif", Some(&metrics::TIMES_ROMAN)),
        (_, true, true, false) => font!("SerifBold", Some(&metrics::TIMES_BOLD)),
        (_, true, false, true) => font!("SerifItalic", Some(&metrics::TIMES_ITALIC)),
        (_, true, true, true) => font!("SerifBoldItalic", Some(&metrics::TIMES_BOLD_ITALIC)),
        (_, _, false, false) => font!("Sans", Some(&metrics::HELVETICA)),
        (_, _, true, false) => font!("SansBold", Some(&metrics::HELVETICA_BOLD)),
        (_, _, false, true) => font!("SansItalic", Some(&metrics::HELVETICA_OBLIQUE)),
        (_, _, true, true) => font!("SansBoldItalic", Some(&metrics::HELVETICA_BOLD_OBLIQUE)),
    }
}

impl Font {
    pub fn new(file: &File, dict: &Dict) -> Font {
        let to_unicode = file.get(dict, "ToUnicode").stream().and_then(|s| CMap::parse(&file.decode(s), load_embedded));
        let mut font = match file.get(dict, "Subtype").name() {
            Some("Type0") => Self::composite(file, dict, to_unicode.as_ref()),
            Some("Type3") => Self::type3(file, dict),
            _ => Self::simple(file, dict),
        };
        font.to_unicode = to_unicode;
        font.look = crate::collect::Look::new(file, dict);
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        font.number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        font
    }

    fn embedded(file: &File, descriptor: &Dict) -> Option<Program> {
        ["FontFile2", "FontFile3", "FontFile"]
            .iter()
            .find_map(|k| Program::new(file.decode(file.get(descriptor, k).stream()?)))
    }

    /// Glyph names by code, whether a base encoding was given, and which codes came from Differences.
    fn encoding(file: &File, dict: &Dict) -> (Vec<Option<String>>, bool, Vec<bool>) {
        let encoding = file.get(dict, "Encoding");
        let base = match &encoding {
            Object::Name(n) => Some(n.to_string()),
            o => o.dict().and_then(|d| file.get(d, "BaseEncoding").name().map(str::to_string)),
        };
        let table: Option<fn(u8) -> Option<&'static str>> = match base.as_deref() {
            Some("WinAnsiEncoding") => Some(win_ansi::get),
            Some("MacRomanEncoding") => Some(mac_roman::get),
            Some("MacExpertEncoding") => Some(mac_expert::get),
            Some("StandardEncoding") => Some(standard::get),
            _ => None,
        };
        let mut names: Vec<Option<String>> =
            (0..=255u8).map(|c| table.and_then(|t| t(c)).map(str::to_string)).collect();
        let mut different = vec![false; 256];
        if let Some(d) = encoding.dict() {
            let mut code = 0usize;
            for o in file.get(d, "Differences").array().unwrap_or_default() {
                match file.resolve(o) {
                    Object::Name(n) => {
                        if code < 256 {
                            names[code] = Some(n.to_string());
                            different[code] = true;
                        }
                        code += 1;
                    }
                    o => code = o.int().unwrap_or(0).clamp(0, 256) as usize,
                }
            }
        }
        (names, table.is_some(), different)
    }

    fn simple(file: &File, dict: &Dict) -> Font {
        let descriptor = file.get(dict, "FontDescriptor");
        let empty = Dict::default();
        let descriptor = descriptor.dict().unwrap_or(&empty);
        let flags = file.get(descriptor, "Flags").int().unwrap_or(0);
        let number = |k: &str| file.get(descriptor, k).num().unwrap_or(0.0);
        let base_font = file.get(dict, "BaseFont").name().unwrap_or_default().to_string();
        let (mut names, has_base, different) = Self::encoding(file, dict);

        let embedded = Self::embedded(file, descriptor);
        let substituted = embedded.is_none();
        let mut sub = None;
        let program = embedded.or_else(|| {
            let s = substitute(&base_font, flags, number("FontWeight"), number("ItalicAngle"));
            let p = Program::new(s.data.to_vec());
            sub = Some(s);
            p
        });
        let mut glyphs = vec![0u32; 256];
        if let Some(p) = &program {
            let truetype = p.is_sfnt() && p.cff().is_none();
            let symbolic = flags & 4 != 0;
            // The font numbers its characters itself, so names would find the wrong ones.
            let own_codes = p.has_cmap(3, 0) && !p.has_cmap(3, 1);
            for code in 0..=255u8 {
                let i = code as usize;
                if let Some(s) = &sub {
                    if let Some(table) = s.symbols {
                        if !different[i] {
                            names[i] = table(code).map(str::to_string);
                        }
                    } else if names[i].is_none() {
                        names[i] = standard::get(code).map(str::to_string);
                    }
                } else if !has_base && !different[i] && !truetype {
                    if let Some(g) = p.builtin(code) {
                        glyphs[i] = g;
                        names[i] = p.name_of(g);
                        continue;
                    }
                    if names[i].is_none() {
                        names[i] = standard::get(code).map(str::to_string);
                    }
                } else if names[i].is_none() && !symbolic {
                    names[i] = standard::get(code).map(str::to_string);
                }
                let by_name = || {
                    let name = names[i].as_deref()?;
                    let unicode = || unicode_of_name(name).and_then(|s| s.chars().next());
                    if truetype {
                        unicode()
                            .and_then(|c| p.by_cmap(3, 1, c as u32).or_else(|| p.by_char(c)))
                            .or_else(|| {
                                let c = mac_roman::get_inverse(name).or_else(|| mac_os_roman::get_inverse(name))?;
                                p.by_cmap(1, 0, c as u32)
                            })
                            .or_else(|| p.by_name(name))
                            .or_else(|| glyph_number(name))
                    } else {
                        p.by_name(name).or_else(|| unicode().and_then(|c| p.by_char(c)))
                    }
                };
                let by_code = || {
                    let c = code as u32;
                    if !truetype {
                        return if sub.is_none() { p.builtin(code) } else { None };
                    }
                    [c, 0xF000 + c, 0xF100 + c, 0xF200 + c]
                        .iter()
                        .find_map(|c| p.by_cmap(3, 0, *c))
                        .or_else(|| p.by_cmap(1, 0, c))
                        .or_else(|| p.by_char(code as char))
                        .or_else(|| (p.font.charmap().encodings().next().is_none()).then_some(c))
                };
                let glyph = if truetype && symbolic && (!different[i] || own_codes) {
                    by_code().or_else(by_name)
                } else {
                    by_name().or_else(by_code)
                };
                glyphs[i] = glyph.unwrap_or(0);
            }
        }

        let first = file.get(dict, "FirstChar").int().unwrap_or(0);
        let given = file.get(dict, "Widths").array().map(|_| file.numbers(dict.raw("Widths")));
        let missing = number("MissingWidth") as f32;
        // Without /Widths, the font should be one of the standard ones, even if embedded.
        let metrics = match &sub {
            Some(s) => s.metrics,
            None if given.is_none() => substitute(&base_font, flags, number("FontWeight"), number("ItalicAngle")).metrics,
            None => None,
        };
        let natural = |i: usize| {
            let name = match names[i].as_deref() {
                Some("nbspace") => Some("space"),
                Some("sfthyphen") => Some("hyphen"),
                Some(".notdef") if given.is_none() => standard::get(i as u8),
                n => n,
            };
            metrics
                .and_then(|m| m.get(name?).copied())
                .or_else(|| program.as_ref()?.advance(glyphs[i]))
        };
        // The real standard fonts keep their shape whatever /Widths says.
        let exact = sub.as_ref().is_some_and(|s| s.symbols.is_some())
            || matches!(base_font.split('-').next(), Some("Helvetica" | "Courier" | "Times"));
        let mut widths = Vec::with_capacity(256);
        let mut stretch = vec![1.0; 256];
        for i in 0..256usize {
            let stated = given
                .as_ref()
                .map(|w| usize::try_from(i as i64 - first).ok().and_then(|j| w.get(j)).map_or(missing, |w| *w as f32));
            widths.push(stated.or_else(|| natural(i)).unwrap_or(missing));
            if let (true, Some(w), Some(n)) = (substituted && !exact, stated, natural(i))
                && w > 0.0
                && n > 0.0
                && (w / n - 1.0).abs() > 0.02
                // Much wider ones are spaced out rather than stretched.
                && w / n <= 1.6
            {
                stretch[i] = (w / n).max(0.4);
            }
        }
        Font {
            number: 0,
            look: Default::default(),
            encoder: Encoder::Simple { glyphs, widths, stretch },
            program,
            type3: None,
            names,
            to_unicode: None,
            codes: OnceLock::new(),
            substituted,
            missing_cjk: false,
        }
    }

    fn type3(file: &File, dict: &Dict) -> Font {
        let (names, _, _) = Self::encoding(file, dict);
        let procs = file.get(dict, "CharProcs");
        let procs = names
            .iter()
            .map(|n| procs.dict().and_then(|d| file.get(d, n.as_deref()?).stream().cloned()))
            .collect();
        let m = file.numbers(dict.raw("FontMatrix"));
        let matrix = m.try_into().unwrap_or([0.001, 0.0, 0.0, 0.001, 0.0, 0.0]);
        let first = file.get(dict, "FirstChar").int().unwrap_or(0);
        let given = file.numbers(dict.raw("Widths"));
        let widths = (0..256i64)
            .map(|i| usize::try_from(i - first).ok().and_then(|j| given.get(j)).map_or(0.0, |w| (*w * matrix[0] * 1000.0) as f32))
            .collect();
        Font {
            number: 0,
            look: Default::default(),
            encoder: Encoder::Simple { glyphs: (0..256).collect(), widths, stretch: vec![1.0; 256] },
            program: None,
            type3: Some(Type3 { matrix, resources: file.get(dict, "Resources"), procs }),
            names,
            to_unicode: None,
            codes: OnceLock::new(),
            substituted: false,
            missing_cjk: false,
        }
    }

    fn composite(file: &File, dict: &Dict, to_unicode: Option<&CMap>) -> Font {
        let empty = Dict::default();
        let descendants = file.get(dict, "DescendantFonts");
        let cid_font = file.resolve(descendants.array().and_then(|a| a.first()).unwrap_or(&Object::Null));
        let cid_font = cid_font.dict().unwrap_or(&empty);
        let descriptor = file.get(cid_font, "FontDescriptor");
        let descriptor = descriptor.dict().unwrap_or(&empty);

        let encoding = file.get(dict, "Encoding");
        let mut vertical = Vertical::default();
        let cmap = match &encoding {
            Object::Name(n) => {
                vertical.on = n.ends_with("-V") || &**n == "V";
                match &**n {
                    "Identity-V" => Some(CMap::identity_v()),
                    "Identity-H" => None,
                    n => load_embedded(CMapName::from_bytes(n.as_bytes())).and_then(|d| CMap::parse(d, load_embedded)),
                }
            }
            Object::Stream(s) => {
                let cmap = CMap::parse(&file.decode(s), load_embedded);
                vertical.on = file.get(&s.dict, "WMode").int() == Some(1)
                    || cmap.as_ref().is_some_and(|c| c.metadata().writing_mode == Some(WritingMode::Vertical));
                cmap
            }
            _ => None,
        }
        .unwrap_or_else(CMap::identity_h);

        let info = file.get(cid_font, "CIDSystemInfo");
        let text = |k: &str| info.dict().and_then(|d| file.get(d, k).str().map(<[u8]>::to_vec)).unwrap_or_default();
        let ordering = text("Ordering");
        let collection = CidFamily::from_registry_ordering(&text("Registry"), &ordering)
            .ucs2_cmap()
            .and_then(load_embedded)
            .and_then(|d| CMap::parse(d, load_embedded));

        let embedded = Self::embedded(file, descriptor);
        let substituted = embedded.is_none();
        let number = |k: &str| file.get(descriptor, k).num().unwrap_or(0.0);
        let name = file.get(dict, "BaseFont").name().unwrap_or_default().to_string();
        let system = || {
            let script = match &ordering[..] {
                b"Japan1" | b"Japan2" => Script::Japanese,
                b"Korea1" | b"KR" => Script::Korean,
                b"GB1" => Script::SimplifiedChinese,
                b"CNS1" => Script::TraditionalChinese,
                _ => return None,
            };
            let lower = name.to_ascii_lowercase();
            let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
            let sans = has(&["gothic", "sans", "hei", "dotum", "gulim"]);
            let serif = !sans && (has(&["mincho", "ming", "song", "sung", "sun", "batang", "myeongjo", "serif"]) || number("Flags") as i64 & 2 != 0);
            let bold = number("FontWeight") >= 700.0 || number("Flags") as i64 & 1 << 18 != 0 || has(&["bold", "heavy", "black"]);
            Program::system(Wanted { script, serif, bold })
        };
        let system = if substituted && collection.is_some() { system() } else { None };
        let missing_cjk = substituted && collection.is_some() && system.is_none();
        let program = embedded.or(system).or_else(|| {
            Program::new(substitute(&name, number("Flags") as i64, number("FontWeight"), number("ItalicAngle")).data.to_vec())
        });
        let cid_to_gid = file.get(cid_font, "CIDToGIDMap").stream().map(|s| file.decode(s));

        let mut widths = HashMap::new();
        let w = file.get(cid_font, "W");
        let mut items = w.array().unwrap_or_default().iter().map(|o| file.resolve(o));
        while let (Some(first), Some(second)) = (items.next().and_then(|o| o.int()), items.next()) {
            if let Some(list) = second.array() {
                for (i, w) in list.iter().enumerate() {
                    widths.insert(first as u32 + i as u32, file.resolve(w).num().unwrap_or(0.0) as f32);
                }
            } else if let (Some(last), Some(w)) = (second.int(), items.next().and_then(|o| o.num())) {
                for cid in first..=last.min(first.saturating_add(65535)) {
                    widths.insert(cid as u32, w as f32);
                }
            }
        }
        let dw2 = file.numbers(cid_font.raw("DW2"));
        vertical.default = if let [y, w] = dw2[..] { (y as f32, w as f32) } else { (880.0, -1000.0) };
        let w2 = file.get(cid_font, "W2");
        let mut items = w2.array().unwrap_or_default().iter().map(|o| file.resolve(o));
        while let (Some(first), Some(second)) = (items.next().and_then(|o| o.int()), items.next()) {
            if second.array().is_some() {
                for (i, m) in file.numbers(&second).chunks_exact(3).enumerate() {
                    vertical.metrics.insert(first as u32 + i as u32, [m[0] as f32, m[1] as f32, m[2] as f32]);
                }
            } else if let Some(last) = second.int() {
                let m: Vec<f32> = items.by_ref().take(3).map(|o| o.num().unwrap_or(0.0) as f32).collect();
                if let [a, b, c] = m[..] {
                    for cid in first..=last.min(first.saturating_add(65535)) {
                        vertical.metrics.insert(cid as u32, [a, b, c]);
                    }
                }
            }
        }
        Font {
            number: 0,
            look: Default::default(),
            missing_cjk,
            encoder: Encoder::Composite {
                by_cid: collection.is_some(),
                cmap,
                cid_to_gid,
                widths,
                default_width: file.get(cid_font, "DW").num().unwrap_or(1000.0) as f32,
                // Substitutes are looked up by Unicode, so give them a map even if there is none.
                collection: collection.or_else(|| if substituted { to_unicode.cloned() } else { None }),
                vertical,
            },
            program,
            type3: None,
            names: Vec::new(),
            to_unicode: None,
            codes: OnceLock::new(),
            substituted,
        }
    }

    /// How large its letters are compared to the text size. The glyphs of a Type 3 font can have any size.
    pub(crate) fn em(&self) -> f32 {
        let (Some(_), Encoder::Simple { widths, .. }) = (&self.type3, &self.encoder) else { return 1.0 };
        let mut widths: Vec<f32> = widths.iter().copied().filter(|w| *w > 0.0 && w.is_finite()).collect();
        widths.sort_by(f32::total_cmp);
        let usual = widths.get(widths.len() / 2).map_or(1.0, |w| w / 500.0);
        if (0.45..2.2).contains(&usual) { 1.0 } else { usual }
    }

    pub fn is_vertical(&self) -> bool {
        matches!(&self.encoder, Encoder::Composite { vertical, .. } if vertical.on)
    }

    pub fn glyphs(&self, bytes: &[u8]) -> Vec<Glyph> {
        let mut out = Vec::with_capacity(bytes.len());
        match &self.encoder {
            Encoder::Simple { glyphs, widths, stretch } => out.extend(bytes.iter().map(|b| {
                let i = *b as usize;
                Glyph {
                    code: *b as u32,
                    count: 1,
                    id: glyphs[i],
                    advance: widths[i],
                    stretch: stretch[i],
                    is_space: *b == 32,
                    origin: (0.0, 0.0),
                }
            })),
            Encoder::Composite { cmap, cid_to_gid, widths, default_width, collection, by_cid, vertical } => {
                let mut pos = 0;
                while pos < bytes.len() {
                    let (code, len) = read_code(cmap, &bytes[pos..]);
                    pos += len;
                    let cid = cmap.lookup_cid_code(code, len as u8).unwrap_or(0);
                    let id = match (&self.program, cid_to_gid) {
                        (Some(p), _) if self.substituted => collection
                            .as_ref()
                            .and_then(|c| c.lookup_bf_string(if *by_cid { cid } else { code }))
                            .and_then(|s| match s {
                                BfString::Char(c) => p.by_char(c),
                                BfString::String(s) => p.by_char(s.chars().next()?),
                            })
                            .unwrap_or(0),
                        (Some(p), None) if p.font.is_cid_keyed() => {
                            p.font.glyph_by_cid(cid).map_or(0, |g| g.to_u32())
                        }
                        (_, Some(map)) => {
                            let i = cid as usize * 2;
                            map.get(i..i + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as u32)
                        }
                        _ => cid,
                    };
                    let width = widths.get(&cid).copied().unwrap_or(*default_width);
                    let (advance, origin) = if vertical.on {
                        match vertical.metrics.get(&cid) {
                            Some([w, x, y]) => (*w, (*x, *y)),
                            None => (vertical.default.1, (width / 2.0, vertical.default.0)),
                        }
                    } else {
                        (width, (0.0, 0.0))
                    };
                    out.push(Glyph { code, count: len as u8, id, advance, stretch: 1.0, is_space: len == 1 && code == 32, origin });
                }
            }
        }
        out
    }

    /// The code of a character, if the font can surely draw it.
    pub(crate) fn encode(&self, c: char) -> Option<Vec<u8>> {
        let codes = self.codes.get_or_init(|| {
            let mut codes: HashMap<char, Vec<Vec<u8>>> = HashMap::new();
            let mut add = |bytes: &[u8]| {
                let glyphs = self.glyphs(bytes);
                let [glyph] = &glyphs[..] else { return };
                let named = || self.names.get(glyph.code as usize).is_some_and(Option::is_some);
                let told = self.to_unicode.as_ref().is_some_and(|m| m.lookup_bf_string(glyph.code).is_some());
                // Without either, what a code of a simple font stands for is only a guess.
                if glyph.count as usize != bytes.len() || !told && !matches!(self.encoder, Encoder::Composite { .. }) && !named() {
                    return;
                }
                let Some(text) = self.unicode(glyph) else { return };
                let mut chars = text.chars();
                if let (Some(c), None) = (chars.next(), chars.next()) {
                    let all = codes.entry(c).or_default();
                    if all.len() < 4 {
                        all.push(bytes.to_vec());
                    }
                }
            };
            (0..=255u8).for_each(|b| add(&[b]));
            if matches!(self.encoder, Encoder::Composite { .. }) {
                (0..=0xFFFFu16).for_each(|v| add(&v.to_be_bytes()));
            }
            codes
        });
        codes.get(&c)?.iter().find(|bytes| self.can_draw(bytes, c)).cloned()
    }

    fn can_draw(&self, bytes: &[u8], c: char) -> bool {
        let glyphs = self.glyphs(bytes);
        let [glyph] = &glyphs[..] else { return false };
        if let Some(type3) = &self.type3 {
            return glyph.advance > 0.0 && type3.procs.get(glyph.id as usize).is_some_and(Option::is_some);
        }
        if glyph.advance <= 0.0 || glyph.advance > 3000.0 {
            return false;
        }
        if let Encoder::Composite { cmap, widths, .. } = &self.encoder {
            // Subset fonts leave out widths, and the default one would be wrong.
            let stated = cmap.lookup_cid_code(glyph.code, glyph.count).is_some_and(|cid| widths.contains_key(&cid));
            let natural = self.program.as_ref().and_then(|p| p.advance(glyph.id));
            if !stated && !self.substituted && natural.is_none_or(|n| (n - glyph.advance).abs() > 20.0) {
                return false;
            }
        }
        c.is_whitespace() || glyph.id != 0 && self.outline(glyph).is_some()
    }

    /// The name of a letter of a simple font.
    pub(crate) fn name(&self, glyph: &Glyph) -> Option<&str> {
        self.names.get(glyph.code as usize)?.as_deref()
    }

    pub fn outline(&self, glyph: &Glyph) -> Option<Arc<Path>> {
        // A substitute's .notdef box would only be noise.
        if self.substituted && glyph.id == 0 {
            return None;
        }
        self.program.as_ref()?.outline(glyph.id)
    }

    pub fn unicode(&self, glyph: &Glyph) -> Option<String> {
        let text = |s| match s {
            BfString::Char(c) => c.to_string(),
            BfString::String(s) => s,
        };
        if let Some(s) = self.to_unicode.as_ref().and_then(|m| m.lookup_bf_string(glyph.code)) {
            return Some(text(s)).filter(|s| s != "\0");
        }
        match &self.encoder {
            Encoder::Simple { .. } => match self.names.get(glyph.code as usize)?.as_deref() {
                Some(name) => {
                    unicode_of_name(name).or_else(|| zapf_dings::glyph_name_to_unicode(name).map(String::from))
                }
                None => win_ansi::get(glyph.code as u8).and_then(unicode_of_name),
            },
            Encoder::Composite { cmap, collection, .. } => {
                let len = if glyph.code > 0xFF { 2 } else { cmap.codespace_ranges().first().map_or(2, |r| r.byte_len()) };
                collection.as_ref()?.lookup_bf_string(cmap.lookup_cid_code(glyph.code, len)?).map(text)
            }
        }
    }
}

/// The code of a character in the encoding of the standard fonts.
pub(crate) fn win_ansi_byte(c: char) -> Option<u8> {
    static CODES: OnceLock<HashMap<char, u8>> = OnceLock::new();
    let codes = CODES.get_or_init(|| {
        let char_of = |b: u8| unicode_of_name(win_ansi::get(b)?)?.chars().next();
        (32..=255).rev().filter_map(|b| Some((char_of(b)?, b))).collect()
    });
    codes.get(&c).copied()
}

/// The font of the system for a character, which is only loaded once.
fn program_with(c: char) -> Option<Arc<Program>> {
    static KNOWN: Mutex<BTreeMap<(usize, u32), Arc<Program>>> = Mutex::new(BTreeMap::new());
    let (data, index) = SYSTEM_FONTS.get()?(Wanted { script: Script::Character(c), serif: false, bold: false })?;
    let key = (Arc::as_ptr(&data) as *const u8 as usize, index);
    if let Some(program) = KNOWN.lock().unwrap().get(&key) {
        return Some(program.clone());
    }
    let program = Arc::new(Program::load(data, index)?);
    KNOWN.lock().unwrap().insert(key, program.clone());
    Some(program)
}

/// The width of a character in a font of the system, in thousandths of the text size.
pub(crate) fn text_width(c: char) -> Option<f32> {
    let program = program_with(c)?;
    program.advance(program.by_char(c)?)
}

/// A letter, or several that join, drawn from its place on the line. All in thousandths of the text size.
pub(crate) type Drawn = (Option<Arc<Path>>, f32);

/// Text in one direction as it looks from left to right, with letters joined and marks placed where the font says so.
/// `None` for characters that no font has.
pub(crate) fn shaped(text: &str, right_to_left: bool) -> Vec<Option<Drawn>> {
    let mut parts: Vec<(Option<Arc<Program>>, String)> = vec![];
    for c in text.chars() {
        // It stays in the font of what is before it if it can, since marks and joined letters need that.
        if let Some((Some(program), part)) = parts.last_mut()
            && program.by_char(c).is_some()
        {
            part.push(c);
            continue;
        }
        parts.push((program_with(c).filter(|p| p.by_char(c).is_some()), c.into()));
    }
    if right_to_left {
        parts.reverse();
    }
    let mut out = vec![];
    for (program, part) in parts {
        let Some(program) = program else {
            out.push(None);
            continue;
        };
        // Finer than a thousandth, as these are whole numbers.
        const FINE: f32 = 16.0;
        let font = harfrust::ShaperFont::new(&program.font).with_scale(1000 * FINE as i32);
        let mut buffer = harfrust::Buffer::new();
        buffer.push_str(&part);
        buffer.guess_segment_properties();
        buffer.set_direction(if right_to_left { harfrust::Direction::RightToLeft } else { harfrust::Direction::LeftToRight });
        if harfrust::shape(&font, &mut buffer, harfrust::ShapeOptions::new()).is_err() {
            out.push(None);
            continue;
        }
        for (glyph, place) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
            let (x, y) = (place.x_offset as f32 / FINE, place.y_offset as f32 / FINE);
            let path = program.outline(glyph.glyph_id);
            let path = if (x, y) == (0.0, 0.0) {
                path
            } else {
                path.and_then(|p| (*p).clone().transform(Transform::from_translate(x, y))).map(Arc::new)
            };
            out.push(Some((path, place.x_advance as f32 / FINE)));
        }
    }
    out
}

fn read_code(cmap: &CMap, bytes: &[u8]) -> (u32, usize) {
    let mut code = 0u32;
    let mut current = Some(cmap);
    let mut shortest = usize::MAX;
    while let Some(c) = current {
        for r in c.codespace_ranges() {
            shortest = shortest.min(r.byte_len() as usize);
        }
        current = c.base();
    }
    for len in 1..=bytes.len().min(4) {
        code = code << 8 | bytes[len - 1] as u32;
        let mut current = Some(cmap);
        while let Some(c) = current {
            let hit = c.codespace_ranges().iter().any(|r| {
                r.byte_len() as usize == len
                    && (0..len).all(|i| {
                        let b = code >> (8 * i) & 255;
                        b >= r.low() >> (8 * i) & 255 && b <= r.high() >> (8 * i) & 255
                    })
            });
            if hit {
                return (code, len);
            }
            current = c.base();
        }
    }
    let len = if shortest == usize::MAX { 2 } else { shortest.max(1) }.min(bytes.len());
    (bytes[..len].iter().fold(0, |v, b| v << 8 | *b as u32), len)
}
