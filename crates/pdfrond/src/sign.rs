//! Certificate signatures: finding those in a file, and adding one. Making and checking the signature itself is up to others.
use crate::annotate::{Run, compressed, dict, draw_outline, fraction, lay_out, name, numbers, string};
use crate::links::{decode_text, displayed};
use crate::object::{Dict, Object};
use crate::parser::Parser;
use crate::{Document, Error, page_transform};
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::Arc;

/// A signature in the file, as it was opened.
pub struct Signature {
    /// The page and place that show it, if any.
    pub place: Option<(usize, [f32; 4])>,
    /// The signature itself, in the format CMS.
    pub contents: Vec<u8>,
    /// It says which part of the file it is about, and that is all of it but the signature. Otherwise it says nothing.
    pub is_sound: bool,
    /// The parts of the file that were signed.
    ranges: Vec<std::ops::Range<usize>>,
    /// The file goes on after what was signed.
    pub is_followed: bool,
    /// When, if it says so, as the file has it: `D:20261228120000Z`.
    pub time: String,
}

/// What a new signature says, and where it goes.
pub struct NewSignature<'a> {
    pub page: usize,
    /// On the displayed page.
    pub rect: [f32; 4],
    pub name: &'a str,
    pub lines: &'a [String],
    /// Beside the text.
    pub mark: Option<SignatureMark<'a>>,
    /// As `D:20261228120000Z`.
    pub time: &'a str,
}

/// A signature by hand.
pub enum SignatureMark<'a> {
    /// Lines, and how wide they are.
    Strokes(&'a [Vec<(f32, f32)>], f32),
    Picture(&'a crate::Picture),
}

/// Room for the signature with its certificates. The file can not make more once it is signed.
const ROOM: usize = 24 * 1024;

impl Document {
    pub fn signatures(&self) -> Vec<Signature> {
        let root = self.file.get(&self.file.trailer, "Root");
        let form = root.dict().map(|r| self.file.get(r, "AcroForm")).unwrap_or_default();
        let fields = form.dict().map(|f| self.file.get(f, "Fields")).unwrap_or_default();
        let mut found = vec![];
        // With what they get from the fields they belong to.
        let fields = fields.array().unwrap_or_default().iter().rev();
        let mut queue: Vec<(Object, bool, Object, usize)> = fields.map(|f| (f.clone(), false, Object::Null, 0)).collect();
        let (mut seen, mut known) = (0, HashSet::new());
        while let Some((field, is_signature, value, depth)) = queue.pop() {
            seen += 1;
            if seen > 100_000 || found.len() >= MOST {
                break;
            }
            let object = self.file.resolve(&field);
            let Some(dict) = object.dict() else { continue };
            let is_signature = if dict.has("FT") { self.file.get(dict, "FT").name() == Some("Sig") } else { is_signature };
            let value = if dict.has("V") { dict.raw("V").clone() } else { value };
            let kids = self.file.get(dict, "Kids");
            let kids = kids.array().unwrap_or_default();
            if depth < 32 {
                queue.extend(kids.iter().rev().map(|k| (k.clone(), is_signature, value.clone(), depth + 1)));
            }
            // Several fields can show the same one.
            let is_new = !matches!(value, Object::Ref(num, _) if !known.insert(num) && kids.is_empty());
            if is_signature && kids.is_empty() && is_new
                && let Some(value) = self.file.resolve(&value).dict()
            {
                found.push(self.signature(&field, value));
            }
        }
        found
    }

    fn signature(&self, field: &Object, value: &Dict) -> Signature {
        let data = &self.file.data;
        let contents = self.file.get(value, "Contents").str().unwrap_or_default().to_vec();
        let numbers: Vec<usize> =
            self.file.numbers(value.raw("ByteRange")).iter().map(|v| if *v >= 0.0 { *v as usize } else { usize::MAX }).collect();
        let ranges: Vec<_> = numbers.chunks_exact(2).map(|r| r[0]..r[0].saturating_add(r[1])).collect();
        // The usual two parts, with nothing but the signature itself between them. Anything else could hide another document.
        let is_sound = numbers.len() == 4
            && !self.file.had_junk
            && ranges[0].start == 0
            && ranges[0].end < ranges[1].start
            && ranges[1].end <= data.len()
            && {
                let gap = &data[ranges[0].end..ranges[1].start];
                let digits = gap.strip_prefix(b"<").and_then(|g| g.strip_suffix(b">"));
                let only_digits = digits.is_some_and(|d| d.iter().all(|b| b.is_ascii_hexdigit() || b.is_ascii_whitespace()));
                only_digits && !contents.is_empty() && Parser::new(gap, 0).object().str() == Some(&contents)
            };
        let ranges = if is_sound { ranges } else { vec![] };
        let place = self.file.pages.iter().enumerate().find_map(|(i, page)| {
            let list = self.file.get(&page.dict, "Annots");
            let here = |a: &Object| matches!((a, field), (Object::Ref(a, _), Object::Ref(b, _)) if a == b);
            let widget = list.array()?.iter().find(|a| here(a))?;
            let rect = displayed(page, &self.file.numbers(self.file.resolve(widget).dict()?.raw("Rect")))?;
            (rect[2] - rect[0] > 1.0 && rect[3] - rect[1] > 1.0).then_some((i, rect))
        });
        let text = |key: &str| decode_text(self.file.get(value, key).str().unwrap_or_default());
        Signature {
            place,
            contents,
            is_sound,
            is_followed: ranges.last().is_none_or(|r| !data[r.end..].trim_ascii().is_empty()),
            ranges,
            time: text("M"),
        }
    }

    /// Whether saving writes the file anew, which no signature survives, because it is damaged.
    pub fn breaks_signatures(&self) -> bool {
        self.file.rebuilt && self.signatures().iter().any(|s| s.is_sound)
    }

    /// The parts of the file that a signature is about.
    pub fn signed_parts(&self, signature: &Signature) -> Vec<&[u8]> {
        signature.ranges.iter().map(|r| &self.file.data[r.clone()]).collect()
    }

    /// The contents of a file with this document and a new signature. `sign` gets the parts to sign, and gives a signature of them in the
    /// format CMS.
    pub fn sign_with(&self, new: &NewSignature, sign: impl FnOnce(&[&[u8]]) -> Result<Vec<u8>, String>) -> Result<Vec<u8>, Error> {
        if self.changes_password() && self.signatures().iter().any(|s| s.is_sound) {
            return Err(Error("its password was changed, which breaks the signature it has. Save it and open it again first".into()));
        }
        if self.breaks_signatures() {
            return Err(Error("the file is damaged, and repairing it would break the signature it has".into()));
        }
        let page = self.file.pages.get(new.page).ok_or_else(|| Error("no such page".into()))?;
        let num = page.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
        let Object::Ref(root, _) = *self.file.trailer.raw("Root") else { return Err(Error("the file is damaged".into())) };
        let mut catalog = self.file.object(root).dict().cloned().ok_or_else(|| Error("the file is damaged".into()))?;
        let mut changes = vec![];
        let mut add = |object: Object| {
            let num = self.file.fresh_number();
            changes.push((num, object));
            num
        };

        // Large numbers and zeros keep the places that are filled in later.
        let hole = Object::Int(HOLE);
        let value = dict([
            ("Type", name("Sig")),
            ("Filter", name("Adobe.PPKLite")),
            ("SubFilter", name("adbe.pkcs7.detached")),
            ("ByteRange", Object::Array(Arc::new(vec![Object::Int(0), hole.clone(), hole.clone(), hole]))),
            ("Contents", Object::Str(vec![0; ROOM].into())),
            ("Name", string(new.name)),
            ("M", string(new.time)),
        ]);
        let value = add(Object::Dict(value.into()));
        let font = add(Object::Dict(
            dict([
                ("Type", name("Font")),
                ("Subtype", name("Type1")),
                ("BaseFont", name("Helvetica")),
                ("Encoding", name("WinAnsiEncoding")),
            ])
            .into(),
        ));
        let (w, h) = (new.rect[2] - new.rect[0], new.rect[3] - new.rect[1]);
        let sound = new.rect.iter().all(|v| v.is_finite() && v.abs() < 1e6) && w > 1.0 && h > 1.0;
        if !sound {
            return Err(Error("the place for the signature is too small".into()));
        }
        let mut resources = dict([("Font", Object::Dict(Arc::new(dict([("F", Object::Ref(font, 0))]))))]);
        if let Some(SignatureMark::Picture(picture)) = &new.mark {
            let picture = crate::annotate::picture_object(picture, &mut |object| Object::Ref(add(object), 0));
            resources.0.insert("XObject".into(), Object::Dict(Arc::new(dict([("X", picture)]))));
        }
        // Upright on the displayed page, also if that is turned.
        let (sin, cos) = (page.rotate as f32).to_radians().sin_cos();
        let form = dict([
            ("Type", name("XObject")),
            ("Subtype", name("Form")),
            ("BBox", numbers([0.0, 0.0, w, h])),
            ("Matrix", numbers([cos, sin, -sin, cos, 0.0, 0.0])),
            ("Resources", Object::Dict(resources.into())),
        ]);
        let form = add(compressed(form, self.signature_look(new.lines, &new.mark, w, h).as_bytes()));
        let back = page_transform(page, 1.0).invert().ok_or_else(|| Error("the page has no size".into()))?;
        let corners = [(new.rect[0], new.rect[1]), (new.rect[2], new.rect[3])].map(|p| crate::annotate::apply(back, p));
        let [a, b] = corners;
        let rect = [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)];

        let form_dict = self.file.get(&catalog, "AcroForm").dict().cloned().unwrap_or_default();
        let mut fields = self.file.get(&form_dict, "Fields").array().unwrap_or_default().to_vec();
        let names: Vec<String> = fields
            .iter()
            .filter_map(|f| Some(decode_text(self.file.get(self.file.resolve(f).dict()?, "T").str()?)))
            .collect();
        let title = (1..).map(|i| format!("Signature{i}")).find(|t| !names.contains(t)).unwrap_or_default();
        let widget = dict([
            ("Type", name("Annot")),
            ("Subtype", name("Widget")),
            ("FT", name("Sig")),
            ("T", string(&title)),
            // Printed, and not to be moved.
            ("F", Object::Int(4 + 128)),
            ("Rect", numbers(rect)),
            ("P", Object::Ref(num, self.file.generation(num))),
            ("V", Object::Ref(value, 0)),
            ("AP", Object::Dict(Arc::new(dict([("N", Object::Ref(form, 0))])))),
        ]);
        let widget = Object::Ref(add(Object::Dict(widget.into())), 0);

        let mut list = self.file.get(&page.dict, "Annots").array().unwrap_or_default().to_vec();
        list.push(widget.clone());
        let mut new_page = (*page.dict).clone();
        new_page.0.insert("Annots".into(), Object::Array(list.into()));
        changes.push((num, Object::Dict(new_page.into())));
        fields.push(widget);
        let mut form_dict = form_dict;
        form_dict.0.insert("Fields".into(), Object::Array(fields.into()));
        // There are signatures, and the file may only be added to.
        form_dict.0.insert("SigFlags".into(), Object::Int(3));
        match catalog.raw("AcroForm") {
            Object::Ref(num, _) => changes.push((*num, Object::Dict(form_dict.into()))),
            _ => {
                catalog.0.insert("AcroForm".into(), Object::Dict(form_dict.into()));
                changes.push((root, Object::Dict(catalog.into())));
            }
        }

        let mut file = self.with(changes).save();
        let damaged = || Error("the signature found no place".into());
        // The last one, as earlier signatures are in the file too.
        let zeros = [&b"<"[..], &vec![b'0'; 2 * ROOM], b">"].concat();
        let start = file.windows(zeros.len()).rposition(|w| w == zeros).ok_or_else(damaged)?;
        let end = start + zeros.len();
        let hole = format!("[0 {HOLE} {HOLE} {HOLE}]");
        let range = file.windows(hole.len()).rposition(|w| w == hole.as_bytes()).ok_or_else(damaged)?;
        let filled = format!("[0 {start} {end} {}]", file.len() - end);
        file[range..range + hole.len()].copy_from_slice(format!("{filled:<width$}", width = hole.len()).as_bytes());
        let signature = sign(&[&file[..start], &file[end..]]).map_err(Error)?;
        if signature.len() > ROOM {
            return Err(Error("the certificates are too large".into()));
        }
        let hex = signature.iter().fold(String::with_capacity(2 * signature.len()), |mut hex, b| {
            let _ = write!(hex, "{b:02X}");
            hex
        });
        file[start + 1..start + 1 + hex.len()].copy_from_slice(hex.as_bytes());
        Ok(file)
    }

    /// The text of a signature, as large as fits, with a line around it.
    fn signature_look(&self, lines: &[String], mark: &Option<SignatureMark>, w: f32, h: f32) -> String {
        let font = dict([
            ("Type", name("Font")),
            ("Subtype", name("Type1")),
            ("BaseFont", name("Helvetica")),
            ("Encoding", name("WinAnsiEncoding")),
        ]);
        const EDGE: f32 = 5.0;
        let laid = |size: f32| -> Vec<Vec<Run>> {
            lines.iter().map(|l| lay_out(self, &font, l, size, f32::MAX).into_iter().next().unwrap_or_default()).collect()
        };
        let long = |lines: &[Vec<Run>]| lines.iter().map(|l| l.iter().map(Run::width).sum::<f32>()).fold(0.0, f32::max);
        let one = long(&laid(1.0)).max(0.01);
        // The mark gets the left part.
        let left = if mark.is_some() { w * 0.45 } else { 0.0 };
        let size = ((w - left - 2.0 * EDGE) / one).min((h - 2.0 * EDGE) / (lines.len().max(1) as f32 * 1.25)).clamp(1.0, 14.0);
        let [r, g, b] = fraction([90, 90, 90]);
        let mut out = format!("{r:.3} {g:.3} {b:.3} RG 0.75 w 0.375 0.375 {:.3} {:.3} re S\n0 g\n", w - 0.75, h - 0.75);
        if let Some(mark) = mark {
            let (area, high) = ((left - EDGE).max(1.0), (h - 2.0 * EDGE).max(1.0));
            // Scales to the area, and moves to its middle.
            let fit = |mw: f32, mh: f32| {
                let k = (area / mw.max(0.01)).min(high / mh.max(0.01));
                (k, EDGE + (area - mw * k) / 2.0, (h - mh * k) / 2.0)
            };
            match mark {
                SignatureMark::Picture(p) => {
                    let (pw, ph) = (p.width as f32, p.height as f32);
                    let (k, x, y) = fit(pw, ph);
                    let _ = writeln!(out, "q {:.3} 0 0 {:.3} {x:.3} {y:.3} cm /X Do Q", pw * k, ph * k);
                }
                SignatureMark::Strokes(strokes, width) => {
                    let points = || strokes.iter().flatten();
                    let edges = points().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |e, p| [e[0].min(p.0), e[1].min(p.1), e[2].max(p.0), e[3].max(p.1)]);
                    if edges[2] >= edges[0] {
                        let (k, x, y) = fit(edges[2] - edges[0] + width, edges[3] - edges[1] + width);
                        let _ = writeln!(out, "q 0.1 G {:.3} w 1 J 1 j", width * k);
                        for stroke in strokes.iter() {
                            for (i, p) in stroke.iter().chain(stroke.first().filter(|_| stroke.len() == 1)).enumerate() {
                                let (px, py) = (x + (p.0 - edges[0] + width / 2.0) * k, y + (edges[3] - p.1 + width / 2.0) * k);
                                // Not every program draws lines without length.
                                let nudge = if stroke.len() == 1 { i as f32 * 0.05 } else { 0.0 };
                                let _ = writeln!(out, "{:.3} {py:.3} {}", px + nudge, if i == 0 { "m" } else { "l" });
                            }
                            out.push_str("S\n");
                        }
                        out.push_str("Q\n");
                    }
                }
            }
        }
        let mut y = (h + lines.len() as f32 * size * 1.25) / 2.0 - size;
        for line in laid(size) {
            let mut x = left + EDGE;
            for run in line {
                match &run {
                    Run::Text(bytes, _, _) => {
                        let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
                        let _ = writeln!(out, "BT /F {size:.3} Tf {x:.3} {y:.3} Td <{hex}> Tj ET");
                    }
                    Run::Outline(path, _, _) => draw_outline(&mut out, path, size / 1000.0, x, y),
                }
                x += run.width();
            }
            y -= size * 1.25;
        }
        out
    }
}

/// More signatures than this are not looked at.
const MOST: usize = 50;

/// As many digits as a place in a file can have.
const HOLE: i64 = 9_999_999_999;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_all_but_the_signature() {
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Rotate 90>> endobj\ntrailer <</Root 1 0 R/Size 4>>";
        let page = Document::open(file.as_bytes().to_vec()).unwrap();
        let lines = ["Signed by Ada".to_string(), "28 December 2026".to_string()];
        let new = NewSignature { page: 0, rect: [20.0, 30.0, 140.0, 70.0], name: "Ada", lines: &lines, mark: None, time: "D:20261228120000Z" };
        let mut seen = vec![];
        let sign = |parts: &[&[u8]]| {
            seen = parts.concat();
            Ok(vec![0x30, 0xAB])
        };
        let signed = page.sign_with(&new, sign).unwrap();
        let signed = Document::open(signed).unwrap();
        let found = signed.signatures().remove(0);
        assert_eq!(signed.signed_parts(&found).concat(), seen);
        assert!(found.is_sound && found.contents.starts_with(&[0x30, 0xAB]) && !found.is_followed && found.time == new.time);
        let (page, rect) = found.place.unwrap();
        assert!(page == 0 && rect.iter().zip(new.rect).all(|(a, b)| (a - b).abs() < 0.1));
        // A second one leaves the first as it is.
        let twice = Document::open(signed.sign_with(&new, |_| Ok(vec![0x30, 0xCD])).unwrap()).unwrap();
        let all = twice.signatures();
        assert_eq!(all.len(), 2);
        assert_eq!(twice.signed_parts(&all[0]).concat(), seen);
        assert!(all[0].is_followed && !all[1].is_followed);
    }
}
