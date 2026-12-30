//! Making forms: adding fields, changing what they are, moving and deleting them. Filling them in is in `forms.rs`.
use crate::annotate::{apply, dict, name, numbers, string};
use crate::document::Page;
use crate::forms::{COMB, COMBO, DEEPEST, MULTILINE, NEVER_OFF, PUSH, RADIO, READ_ONLY, field_type};
use crate::links::displayed;
use crate::object::{Dict, Object};
use crate::{Document, Error, Input, page_transform};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldKind {
    Text,
    /// A box to tick.
    Tick,
    /// A list to choose from.
    List,
    /// One of several buttons, of which one is on.
    Radio,
    /// A place for a signature, which other programs can fill.
    Signature,
    /// A button that does something. These can not be made here.
    Button,
}

/// A place on a page to fill something in, as whoever makes the form sees it.
#[derive(Clone, PartialEq, Debug)]
pub struct FieldSetup {
    /// Its place among the annotations of the page.
    pub id: usize,
    /// On the displayed page.
    pub rect: [f32; 4],
    pub kind: FieldKind,
    /// For a radio button, that of its group. Empty for a new one that should get a name by itself.
    pub name: String,
    pub required: bool,
    pub read_only: bool,
    /// Several lines of text.
    pub multiline: bool,
    /// The most characters of text.
    pub longest: Option<usize>,
    /// What can be chosen from a list.
    pub options: Vec<String>,
    /// 0 if the text is as large as fits.
    pub text_size: f32,
    /// Whether there is a line around it.
    pub outline: bool,
    /// It is signed, and has to stay as it is.
    pub signed: bool,
}

impl FieldSetup {
    pub fn new(kind: FieldKind, rect: [f32; 4]) -> FieldSetup {
        FieldSetup {
            id: 0,
            rect,
            kind,
            name: String::new(),
            required: false,
            read_only: false,
            multiline: false,
            longest: None,
            options: vec![],
            text_size: 0.0,
            outline: true,
            signed: false,
        }
    }
}

/// A change to a field, or to one of its places.
pub enum FieldChange<'a> {
    /// On the displayed page.
    Rect([f32; 4]),
    /// No other field may have it.
    Name(&'a str),
    /// Takes a radio button to the group with this name, which is made if there is none.
    Group(&'a str),
    Required(bool),
    ReadOnly(bool),
    Multiline(bool),
    Longest(Option<usize>),
    Options(&'a [String]),
    TextSize(f32),
    Outline(bool),
}

const REQUIRED: i64 = 1 << 1;
/// Lines around fields, as grey and as thick as this.
const LINE_GREY: f32 = 0.45;
const LINE_WIDTH: f32 = 0.75;
/// Fields beyond these are not looked at.
const MOST: usize = 100_000;

fn missing() -> Error {
    Error("the field is not there any more".into())
}

fn number(object: &Object) -> Option<u32> {
    if let Object::Ref(num, _) = object { Some(*num) } else { None }
}

/// A name can not have full stops, which are between the names of fields and those they are in.
fn tidy(name: &str) -> String {
    name.trim().replace('.', "_")
}

/// The first name of this kind that is still free, such as `Name 2`.
fn free_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = if base.is_empty() { "Field" } else { base };
    if !taken(base) {
        return base.into();
    }
    // One that ends in a number goes on from there.
    let stem = base.trim_end_matches(|c: char| c.is_ascii_digit());
    let (stem, from) = match base[stem.len()..].parse::<usize>() {
        Ok(n) if stem.ends_with(' ') && n < 1_000_000 => (stem.trim_end(), n + 1),
        _ => (base, 2),
    };
    (from..).map(|i| format!("{stem} {i}")).find(|n| !taken(n)).unwrap_or_default()
}

/// Another size for the text in an appearance string.
fn with_size(text: &[u8], size: f32) -> Object {
    let text = String::from_utf8_lossy(text);
    let mut words: Vec<String> = text.split_whitespace().map(str::to_string).collect();
    let size = format!("{}", (size * 100.0).round() / 100.0);
    match words.iter().rposition(|w| w == "Tf").filter(|at| *at >= 2) {
        Some(at) => words[at - 1] = size,
        None => words.splice(0..0, ["/Helv".into(), size, "Tf".into()]).for_each(drop),
    }
    Object::Str(words.join(" ").into_bytes().into())
}

/// Collects the objects of a new version.
struct Draft<'a> {
    document: &'a Document,
    changes: BTreeMap<u32, Object>,
    form: Dict,
}

impl<'a> Draft<'a> {
    fn new(document: &'a Document) -> Result<Draft<'a>, Error> {
        // Other programs read them as signed numbers.
        if document.file.next_number() > i32::MAX as u32 - 1000 {
            return Err(Error("the file has no numbers left for new objects".into()));
        }
        let mut form = document.form_dict();
        // Readers that know the older kind of form would show that instead.
        form.0.remove("XFA");
        Ok(Draft { document, changes: BTreeMap::new(), form })
    }

    fn dict(&self, num: u32) -> Option<Dict> {
        match self.changes.get(&num) {
            Some(changed) => changed.dict().cloned(),
            None => self.document.file.object(num).dict().cloned(),
        }
    }

    fn set(&mut self, num: u32, dict: Dict) {
        self.changes.insert(num, Object::Dict(dict.into()));
    }

    fn change(&mut self, num: u32, change: impl FnOnce(&mut Dict)) {
        if let Some(mut dict) = self.dict(num) {
            change(&mut dict);
            self.set(num, dict);
        }
    }

    fn add(&mut self, dict: Dict) -> u32 {
        let num = self.document.file.fresh_number();
        self.set(num, dict);
        num
    }

    /// A list, wherever it is stored.
    fn list(&self, dict: &Dict, key: &str) -> Vec<Object> {
        self.document.file.get(dict, key).array().unwrap_or_default().to_vec()
    }

    fn put_list(dict: &mut Dict, key: &str, list: Vec<Object>) {
        dict.0.insert(key.into(), Object::Array(list.into()));
    }

    /// Gives the form the fonts that new fields use, and lists a field.
    fn enrol(&mut self, field: u32) {
        let file = &self.document.file;
        let mut resources = file.get(&self.form, "DR").dict().cloned().unwrap_or_default();
        let mut fonts = file.get(&resources, "Font").dict().cloned().unwrap_or_default();
        for (key, base) in [("Helv", "Helvetica"), ("ZaDb", "ZapfDingbats")] {
            if fonts.has(key) {
                continue;
            }
            let mut font = dict([("Type", name("Font")), ("Subtype", name("Type1")), ("BaseFont", name(base)), ("Name", name(key))]);
            if key == "Helv" {
                // The other one has signs of its own instead of letters.
                font.0.insert("Encoding".into(), name("WinAnsiEncoding"));
            }
            let font = self.add(font);
            fonts.0.insert(key.into(), Object::Ref(font, 0));
        }
        resources.0.insert("Font".into(), Object::Dict(fonts.into()));
        self.form.0.insert("DR".into(), Object::Dict(resources.into()));
        if !self.form.has("DA") {
            self.form.0.insert("DA".into(), Object::Str(b"/Helv 0 Tf 0 g"[..].into()));
        }
        let mut fields = self.list(&self.form, "Fields");
        fields.push(Object::Ref(field, 0));
        Self::put_list(&mut self.form, "Fields", fields);
    }

    /// Takes a field off the form, and those it was in if they have nothing left.
    fn strike(&mut self, field: u32) {
        let mut now = field;
        for _ in 0..DEEPEST {
            let parent = self.dict(now).and_then(|d| number(d.raw("Parent")));
            for key in ["Fields", "CO"] {
                if self.form.has(key) {
                    let mut list = self.list(&self.form, key);
                    list.retain(|f| number(f) != Some(now));
                    // An order of sums without any may not be there at all.
                    if list.is_empty() && key == "CO" {
                        self.form.0.remove(key);
                    } else {
                        Self::put_list(&mut self.form, key, list);
                    }
                }
            }
            let Some((parent, mut above)) = parent.and_then(|p| Some((p, self.dict(p)?))) else { return };
            let mut kids = self.list(&above, "Kids");
            kids.retain(|k| number(k) != Some(now));
            let is_empty = kids.is_empty();
            Self::put_list(&mut above, "Kids", kids);
            self.set(parent, above);
            if !is_empty {
                return;
            }
            now = parent;
        }
    }

    /// Takes a field apart from its only place, which it is one object with, so that it can have more. Returns the field.
    fn split(&mut self, widget: u32) -> Option<u32> {
        const OF_FIELD: [&str; 16] =
            ["FT", "T", "TU", "TM", "Ff", "V", "DV", "RV", "DS", "MaxLen", "Opt", "I", "TI", "Lock", "SV", "Parent"];
        let mut place = self.dict(widget)?;
        let mut field = Dict::default();
        for key in OF_FIELD {
            field.0.extend(place.0.remove(key).map(|v| (key.into(), v)));
        }
        // Of what happens by itself, these are about the value.
        if let Some(mut acts) = self.document.file.get(&place, "AA").dict().cloned() {
            let (of_field, others) = std::mem::take(&mut acts.0).into_iter().partition(|(k, _)| matches!(&**k, "K" | "F" | "V" | "C"));
            for (dict, acts) in [(&mut field, Dict(of_field)), (&mut place, Dict(others))] {
                dict.0.remove("AA");
                if !acts.0.is_empty() {
                    dict.0.insert("AA".into(), Object::Dict(acts.into()));
                }
            }
        }
        let parent = number(field.raw("Parent"));
        Self::put_list(&mut field, "Kids", vec![Object::Ref(widget, self.document.file.generation(widget))]);
        let new = self.add(field);
        place.0.insert("Parent".into(), Object::Ref(new, 0));
        self.set(widget, place);
        // It takes the place of the old one in every list.
        let swap = |list: Vec<Object>| list.into_iter().map(|o| if number(&o) == Some(widget) { Object::Ref(new, 0) } else { o }).collect();
        for key in ["Fields", "CO"] {
            if self.form.has(key) {
                let list = swap(self.list(&self.form, key));
                Self::put_list(&mut self.form, key, list);
            }
        }
        if let Some((parent, mut above)) = parent.and_then(|p| Some((p, self.dict(p)?))) {
            let kids = swap(self.list(&above, "Kids"));
            Self::put_list(&mut above, "Kids", kids);
            self.set(parent, above);
        }
        Some(new)
    }

    /// Adds a place to a field that has a list of them.
    fn adopt(&mut self, field: u32, widget: u32) {
        let Some(mut above) = self.dict(field) else { return };
        let mut kids = self.list(&above, "Kids");
        kids.push(Object::Ref(widget, 0));
        Self::put_list(&mut above, "Kids", kids);
        self.set(field, above);
        let parent = Object::Ref(field, self.document.file.generation(field));
        self.change(widget, |w| drop(w.0.insert("Parent".into(), parent)));
    }

    /// The page as it is so far.
    fn page(&self, page: &Page) -> Result<(u32, Dict), Error> {
        let num = page.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
        Ok((num, self.changes.get(&num).and_then(Object::dict).unwrap_or(&page.dict).clone()))
    }

    fn change_places(&mut self, page: &Page, change: impl FnOnce(&mut Vec<Object>)) -> Result<(), Error> {
        let (num, mut dict) = self.page(page)?;
        let mut list = self.list(&dict, "Annots");
        change(&mut list);
        if list.is_empty() {
            dict.0.remove("Annots");
        } else {
            Self::put_list(&mut dict, "Annots", list);
        }
        self.set(num, dict);
        Ok(())
    }

    /// The version with these changes. Pages that show any of the widgets are replaced, which is how others notice.
    fn done(mut self, widgets: &[u32]) -> Result<Document, Error> {
        for (num, page) in self.document.pages_showing(widgets) {
            self.changes.entry(num).or_insert(Object::Dict(page.into()));
        }
        let damaged = || Error("the file is damaged".into());
        let form = std::mem::take(&mut self.form);
        let (num, form) = self.document.form_change(form).ok_or_else(damaged)?;
        self.changes.insert(num, form);
        Ok(self.document.with(self.changes))
    }
}

/// A field of the form, with its full name.
struct Known {
    name: String,
    num: u32,
    radio: bool,
    signature: bool,
}

impl Document {
    /// The name of a field with those that it is in.
    fn full_name(&self, field: &Dict) -> String {
        let mut names = vec![];
        let mut now = field.clone();
        for _ in 0..DEEPEST {
            if now.has("T") {
                names.push(self.form_text(&self.file.get(&now, "T")));
            }
            let Some(parent) = self.file.get(&now, "Parent").dict().cloned() else { break };
            now = parent;
        }
        names.reverse();
        names.join(".")
    }

    /// Every field that has a name, also those that are only on a page and not in the list of the form.
    fn known_fields(&self) -> Vec<Known> {
        let mut found = vec![];
        let mut seen = HashSet::new();
        let mut queue = self.file.get(&self.form_dict(), "Fields").array().unwrap_or_default().to_vec();
        queue.reverse();
        for page in &self.file.pages {
            let list = self.file.get(&page.dict, "Annots");
            for a in list.array().unwrap_or_default() {
                let above = number(a).filter(|n| self.file.object(*n).dict().is_some_and(|d| self.is_widget(d)));
                queue.extend(above.and_then(|n| self.field_above(n)).map(|(top, _)| Object::Ref(top, 0)));
            }
        }
        while let Some(field) = queue.pop() {
            let Some(num) = number(&field).filter(|n| seen.len() < MOST && seen.insert(*n)) else { continue };
            let object = self.file.object(num);
            let Some(field) = object.dict() else { continue };
            queue.extend(self.file.get(field, "Kids").array().unwrap_or_default().iter().rev().cloned());
            if field.has("T") {
                let (kind, flags) = (field_type(self, field), self.inherited(field, "Ff").int().unwrap_or(0));
                let radio = kind.as_deref() == Some("Btn") && flags & RADIO != 0 && flags & PUSH == 0;
                found.push(Known { name: self.full_name(field), num, radio, signature: kind.as_deref() == Some("Sig") });
            }
        }
        found
    }

    fn is_widget(&self, dict: &Dict) -> bool {
        self.file.get(dict, "Subtype").name() == Some("Widget")
    }

    /// The fields on a page with what they are, in the order of the page.
    pub fn field_setups(&self, index: usize) -> Vec<FieldSetup> {
        let Some(page) = self.file.pages.get(index) else { return vec![] };
        let list = self.file.get(&page.dict, "Annots");
        let list = list.array().unwrap_or_default();
        list.iter().enumerate().filter_map(|(id, a)| self.field_setup(page, id, a)).collect()
    }

    fn field_setup(&self, page: &Page, id: usize, entry: &Object) -> Option<FieldSetup> {
        let object = self.file.resolve(entry);
        let widget = object.dict().filter(|d| self.is_widget(d))?;
        if self.file.get(widget, "F").int().unwrap_or(0) & 0b10_0010 != 0 {
            return None;
        }
        let flags = self.inherited(widget, "Ff").int().unwrap_or(0);
        let kind = match field_type(self, widget)?.as_str() {
            "Tx" => FieldKind::Text,
            "Ch" => FieldKind::List,
            "Sig" => FieldKind::Signature,
            "Btn" if flags & PUSH != 0 => FieldKind::Button,
            "Btn" if flags & RADIO != 0 => FieldKind::Radio,
            "Btn" => FieldKind::Tick,
            _ => return None,
        };
        let above = number(entry).and_then(|n| self.field_above(n)).map(|f| f.1);
        let name = self.file.get(above.as_ref().unwrap_or(widget), "T");
        let is_text = kind == FieldKind::Text;
        Some(FieldSetup {
            id,
            rect: displayed(page, &self.file.numbers(widget.raw("Rect")))?,
            kind,
            name: self.form_text(&name),
            required: flags & REQUIRED != 0,
            read_only: flags & READ_ONLY != 0,
            multiline: is_text && flags & MULTILINE != 0,
            longest: self.inherited(widget, "MaxLen").int().and_then(|m| usize::try_from(m).ok()).filter(|m| is_text && *m > 0),
            options: if kind == FieldKind::List { self.choices(widget).into_iter().map(|c| c.1).collect() } else { vec![] },
            text_size: if matches!(kind, FieldKind::Text | FieldKind::List) { self.form_style(widget).size } else { 0.0 },
            outline: self.border_width(widget) > 0.0,
            signed: kind == FieldKind::Signature && !self.inherited(widget, "V").is_null(),
        })
    }

    /// Whether this is the name of a group of radio buttons.
    pub fn has_radio_group(&self, name: &str) -> bool {
        self.known_fields().iter().any(|f| f.radio && f.name == tidy(name))
    }

    /// A rectangle of the displayed page as the page itself has it.
    fn undisplayed(&self, page: &Page, rect: [f32; 4]) -> Result<[f32; 4], Error> {
        let invalid = || Error("it has no size".into());
        let [l, t, r, b] = rect;
        if !rect.iter().all(|v| v.abs() < 1e6) || r - l < 1.0 || b - t < 1.0 {
            return Err(invalid());
        }
        let back = page_transform(page, 1.0).invert().ok_or_else(invalid)?;
        let (a, b) = (apply(back, (l, t)), apply(back, (r, b)));
        Ok([a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)])
    }

    /// The number of a widget, or a version in which it has one.
    fn widget_apart(&self, page: usize, id: usize) -> Result<Result<u32, Document>, Error> {
        let shown = self.page(page)?;
        let mut list = self.file.get(&shown.dict, "Annots").array().unwrap_or_default().to_vec();
        let entry = list.get(id).ok_or_else(missing)?.clone();
        if !self.file.resolve(&entry).dict().is_some_and(|d| self.is_widget(d)) {
            return Err(missing());
        }
        if let Some(num) = number(&entry) {
            return Ok(Ok(num));
        }
        // Written right in the list of the page.
        let num = shown.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
        let new = self.file.fresh_number();
        list[id] = Object::Ref(new, 0);
        let mut dict = (*shown.dict).clone();
        dict.0.insert("Annots".into(), Object::Array(list.into()));
        Ok(Err(self.with([(new, entry), (num, Object::Dict(dict.into()))])))
    }

    /// Whether a widget is on another page too, which must not change.
    fn is_elsewhere(&self, widget: u32, page: &Page) -> bool {
        self.pages_showing(&[widget]).iter().any(|p| Some(p.0) != page.num)
    }

    /// A version with one more field on a page, and its id. A radio button joins the group that has its name.
    pub fn add_field(&self, index: usize, new: &FieldSetup) -> Result<(Document, usize), Error> {
        let page = self.page(index)?;
        let num = page.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
        let rect = self.undisplayed(page, new.rect)?;
        let known = self.known_fields();
        let mut draft = Draft::new(self)?;

        let mut widget = dict([
            ("Type", name("Annot")),
            ("Subtype", name("Widget")),
            // Printed too.
            ("F", Object::Int(4)),
            ("Rect", numbers(rect)),
            ("P", Object::Ref(num, self.file.generation(num))),
        ]);
        let mut about = Dict::default();
        if page.rotate != 0 {
            about.0.insert("R".into(), Object::Int(page.rotate as i64));
        }
        // Signs of the font below, for programs that draw these themselves: a tick and a dot.
        match new.kind {
            FieldKind::Tick => drop(about.0.insert("CA".into(), string("4"))),
            FieldKind::Radio => drop(about.0.insert("CA".into(), string("l"))),
            _ => {}
        }
        if !about.0.is_empty() {
            widget.0.insert("MK".into(), Object::Dict(about.into()));
        }
        set_outline(self, &mut widget, new.outline);
        let look = match new.kind {
            FieldKind::Tick | FieldKind::Radio => Some(Object::Str(b"/ZaDb 0 Tf 0 g"[..].into())),
            FieldKind::Text | FieldKind::List => Some(with_size(b"/Helv 0 Tf 0 g", new.text_size.clamp(0.0, 1000.0))),
            _ => None,
        };
        widget.0.extend(look.map(|l| ("DA".into(), l)));

        let mut flags = if new.required { REQUIRED } else { 0 } | if new.read_only { READ_ONLY } else { 0 };
        let mut field = Dict::default();
        field.0.insert("FT".into(), name(match new.kind {
            FieldKind::Text => "Tx",
            FieldKind::List => "Ch",
            FieldKind::Tick | FieldKind::Radio => "Btn",
            FieldKind::Signature => "Sig",
            FieldKind::Button => return Err(Error("this kind of field can not be made here".into())),
        }));
        match new.kind {
            FieldKind::Text => {
                flags |= if new.multiline { MULTILINE } else { 0 };
                field.0.extend(new.longest.map(|m| ("MaxLen".into(), Object::Int(m as i64))));
            }
            FieldKind::List => {
                flags |= COMBO;
                field.0.insert("Opt".into(), Object::Array(new.options.iter().map(|o| string(o)).collect::<Vec<_>>().into()));
            }
            FieldKind::Tick => {
                field.0.insert("V".into(), name("Off"));
                widget.0.insert("AS".into(), name("Off"));
            }
            FieldKind::Radio => {
                flags |= RADIO | NEVER_OFF;
                field.0.insert("V".into(), name("Off"));
                widget.0.insert("AS".into(), name("Off"));
            }
            _ => {}
        }
        if flags != 0 {
            field.0.insert("Ff".into(), Object::Int(flags));
        }

        let label = self.label_beside(index, new.rect, new.kind);
        let wanted = tidy(&new.name);
        let group = known.iter().find(|f| new.kind == FieldKind::Radio && f.radio && f.name == wanted).map(|f| f.num);
        let base = match (new.kind, wanted.is_empty()) {
            (_, false) => wanted,
            // The words beside a radio button are about that button, not its group.
            (FieldKind::Radio, _) => "Choice 1".into(),
            (kind, _) => label.clone().map(|l| tidy(&l)).filter(|l| !l.is_empty()).unwrap_or_else(|| {
                match kind {
                    FieldKind::Tick => "Checkbox 1",
                    FieldKind::List => "Dropdown 1",
                    FieldKind::Signature => "Signature 1",
                    _ => "Text 1",
                }
                .into()
            }),
        };
        let title = free_name(&base, |n| known.iter().any(|f| f.name == n));
        field.0.insert("T".into(), string(&title));

        let state;
        let widget = if new.kind == FieldKind::Radio {
            let widget = draft.add(widget);
            let group = match group {
                // One that is a single object with its only button becomes a list first.
                Some(num) if self.file.object(num).dict().is_some_and(|d| self.is_widget(d)) => draft.split(num).ok_or_else(missing)?,
                Some(num) => num,
                None => {
                    let num = draft.add(field);
                    draft.enrol(num);
                    num
                }
            };
            state = self.free_state(&draft, group, label.as_deref());
            draft.adopt(group, widget);
            widget
        } else {
            state = "Yes".into();
            widget.0.extend(field.0);
            let widget = draft.add(widget);
            draft.enrol(widget);
            widget
        };
        if new.kind == FieldKind::Signature {
            // There are fields for signatures.
            let flags = self.file.get(&draft.form, "SigFlags").int().unwrap_or(0);
            draft.form.0.insert("SigFlags".into(), Object::Int(flags | 1));
        }
        let id = self.file.get(&page.dict, "Annots").array().map_or(0, <[Object]>::len);
        draft.change_places(page, |list| list.push(Object::Ref(widget, 0)))?;
        let made = draft.done(&[])?.with_looks(&[widget], Some(&state));
        let (sorted, id) = made.field_in_order(index, id)?;
        Ok((sorted.unwrap_or(made), id))
    }

    /// What a new button of a group is called when it is on: the words beside it, or else a number.
    fn free_state(&self, draft: &Draft, group: u32, label: Option<&str>) -> String {
        let kids = draft.dict(group).map(|g| draft.list(&g, "Kids")).unwrap_or_default();
        let taken: Vec<Arc<str>> = kids.iter().filter_map(|k| self.on_state(&draft.dict(number(k)?)?)).collect();
        let is_free = |n: &str| n != "Off" && !taken.iter().any(|t| **t == *n);
        let label = label.filter(|l| l.is_ascii() && is_free(l)).map(str::to_string);
        label.or_else(|| (1..).map(|i| i.to_string()).find(|n| is_free(n))).unwrap_or_default()
    }

    /// A version in which these widgets are drawn as they are now. `state` is for boxes that do not have any look yet.
    fn with_looks(&self, widgets: &[u32], state: Option<&str>) -> Document {
        let mut changes = BTreeMap::new();
        for num in widgets {
            let Some(mut widget) = self.file.object(*num).dict().cloned() else { continue };
            let push = self.inherited(&widget, "Ff").int().unwrap_or(0) & PUSH != 0;
            match field_type(self, &widget).as_deref() {
                Some("Tx" | "Ch") => {
                    // Which page it is on makes no difference for what it says.
                    let shown = self.file.pages.first().and_then(|p| self.form_field(p, 0, &widget));
                    let Some(shown) = shown else { continue };
                    let picked = if let Input::Choice { chosen, .. } = shown.input { chosen } else { vec![] };
                    self.text_appearance(&mut widget, &shown.text, &picked, &mut changes);
                }
                Some("Btn") if !push => {
                    let state = self.on_state(&widget).or(state.map(Into::into)).unwrap_or_else(|| "Yes".into());
                    self.tick_appearance(&mut widget, &state, &mut changes);
                    // Such a look may be drawn again when the size changes, unlike one of another program.
                    widget.0.insert("PdfrondLook".into(), Object::Bool(true));
                }
                Some("Sig") if self.inherited(&widget, "V").is_null() => {
                    let (w, h, _) = self.widget_box(&widget);
                    let frame = self.widget_frame(&widget, w, h);
                    self.put_appearance(&mut widget, frame, Dict::default(), &mut changes);
                }
                _ => continue,
            }
            changes.insert(*num, Object::Dict(widget.into()));
        }
        self.with(changes)
    }

    /// Takes a field to its place in the order of the page, line by line, which the Tab key follows. Others stay in the order
    /// that they have. Returns nothing new if it is in its place, and its id.
    pub fn field_in_order(&self, index: usize, id: usize) -> Result<(Option<Document>, usize), Error> {
        let page = self.page(index)?;
        let list = self.file.get(&page.dict, "Annots").array().unwrap_or_default().to_vec();
        let rect = |entry: &Object| {
            let object = self.file.resolve(entry);
            displayed(page, &self.file.numbers(object.dict().filter(|d| self.is_widget(d))?.raw("Rect")))
        };
        let slots: Vec<(usize, [f32; 4])> = list.iter().enumerate().filter_map(|(i, a)| Some((i, rect(a)?))).collect();
        let own = slots.iter().position(|s| s.0 == id).ok_or_else(missing)?;
        let before = |a: [f32; 4], b: [f32; 4]| {
            let middle = |r: [f32; 4]| (r[1] + r[3]) / 2.0;
            let apart = middle(a) - middle(b);
            // On the same line, from left to right.
            if apart.abs() < (a[3] - a[1]).min(b[3] - b[1]) / 2.0 { a[0] < b[0] } else { apart < 0.0 }
        };
        let mut order = slots.clone();
        let moved = order.remove(own);
        let place = order.iter().position(|s| before(moved.1, s.1)).unwrap_or(order.len());
        order.insert(place, moved);
        let has_order = page.dict.has("Tabs");
        if place == own && has_order {
            return Ok((None, id));
        }
        let mut new = list.clone();
        for (slot, from) in slots.iter().zip(&order) {
            new[slot.0] = list[from.0].clone();
        }
        let mut draft = Draft::new(self)?;
        draft.change_places(page, |l| *l = new)?;
        if !has_order {
            let (num, mut dict) = draft.page(page)?;
            dict.0.insert("Tabs".into(), name("R"));
            draft.set(num, dict);
        }
        Ok((Some(draft.done(&[])?), slots[place].0))
    }

    /// A version in which a field is different, on every page that shows it. Only its rectangle and line are for one place alone.
    pub fn change_field(&self, index: usize, id: usize, change: &FieldChange) -> Result<Document, Error> {
        let own = match self.widget_apart(index, id)? {
            Ok(own) => own,
            Err(apart) => return apart.change_field(index, id, change),
        };
        let widget = self.file.object(own).dict().cloned().ok_or_else(missing)?;
        let page = self.page(index)?;
        let (top, above) = self.field_above(own).ok_or_else(missing)?;
        let kind = field_type(self, &widget);
        if kind.as_deref() == Some("Sig") && !self.inherited(&widget, "V").is_null() {
            return Err(Error("it is signed".into()));
        }
        let mut places = self.places_of(top, &above);
        if !places.contains(&own) {
            places.push(own);
        }
        let flags = self.inherited(&widget, "Ff").int().unwrap_or(0);
        let mut draft = Draft::new(self)?;
        // For the field, and for those of its places that say something else themselves.
        let set = |draft: &mut Draft, key: &str, value: Object| {
            for num in places.iter().copied().filter(|n| *n != top).chain([top]) {
                draft.change(num, |d| {
                    if value.is_null() {
                        d.0.remove(key);
                    } else if num == top || d.has(key) {
                        d.0.insert(key.into(), value.clone());
                    }
                });
            }
        };
        let flag = |bit: i64, on: bool| Object::Int(if on { flags | bit } else { flags & !bit });
        match change {
            FieldChange::Rect(rect) => {
                let rect = self.undisplayed(page, *rect)?;
                let new = self.place_for(&mut draft, own, index, id)?;
                let old = self.widget_box(&widget);
                draft.change(new, |w| drop(w.0.insert("Rect".into(), numbers(rect))));
                let moved = draft.done(&[own])?;
                let now = moved.file.object(new).dict().map(|w| moved.widget_box(w)).ok_or_else(missing)?;
                let same = (old.0 - now.0).abs() < 0.01 && (old.1 - now.1).abs() < 0.01;
                // Looks of other programs for boxes to tick are stretched instead.
                let is_box = kind.as_deref() == Some("Btn") && !widget.has("PdfrondLook") && widget.has("AP");
                return Ok(if same || is_box { moved } else { moved.with_looks(&[new], None) });
            }
            FieldChange::Name(new) => {
                let new = tidy(new);
                if new.is_empty() {
                    return Err(Error("a field needs a name".into()));
                }
                let mut renamed = above.clone();
                renamed.0.insert("T".into(), string(&new));
                let full = self.full_name(&renamed);
                if full != self.full_name(&above) && self.known_fields().iter().any(|f| f.num != top && f.name == full) {
                    return Err(Error("another field has this name".into()));
                }
                draft.change(top, |d| drop(d.0.insert("T".into(), string(&new))));
            }
            FieldChange::Group(new) => return self.with_group(draft, own, (top, &above), &tidy(new)),
            FieldChange::Required(on) => set(&mut draft, "Ff", flag(REQUIRED, *on)),
            FieldChange::ReadOnly(on) => set(&mut draft, "Ff", flag(READ_ONLY, *on)),
            FieldChange::Multiline(on) => {
                // Cells for single characters only go with one line.
                let flags = if *on { flags & !COMB | MULTILINE } else { flags & !MULTILINE };
                set(&mut draft, "Ff", Object::Int(flags));
            }
            FieldChange::Longest(longest) => {
                set(&mut draft, "MaxLen", longest.map_or(Object::Null, |m| Object::Int(m.max(1) as i64)));
                if longest.is_none() && flags & COMB != 0 {
                    set(&mut draft, "Ff", flag(COMB, false));
                }
            }
            FieldChange::Options(options) => {
                // Those that stay go on storing what they did.
                let old = self.choices(&widget);
                let raw = self.inherited(&widget, "Opt").array().unwrap_or_default().to_vec();
                let mut left: Vec<Option<Object>> = raw.into_iter().map(Some).collect();
                let new = options.iter().map(|o| {
                    let at = (0..left.len()).find(|i| left[*i].is_some() && old[*i].1 == *o);
                    at.and_then(|i| left[i].take()).unwrap_or_else(|| string(o))
                });
                let new: Vec<Object> = new.collect();
                set(&mut draft, "Opt", Object::Array(new.into()));
                // The places of what is chosen are other ones now.
                set(&mut draft, "I", Object::Null);
                set(&mut draft, "TI", Object::Null);
                let chosen = self.file.pages.first().and_then(|p| self.form_field(p, id, &widget));
                let gone = chosen.is_some_and(|f| match f.input {
                    Input::Choice { chosen, options: old, editable, .. } => {
                        !editable && !f.text.is_empty() && chosen.iter().all(|i| !options.contains(&old[*i]))
                    }
                    _ => false,
                });
                if gone {
                    set(&mut draft, "V", Object::Null);
                }
            }
            FieldChange::TextSize(size) => {
                let size = if size.is_finite() { size.clamp(0.0, 1000.0) } else { 0.0 };
                let old = self.inherited(&widget, "DA");
                set(&mut draft, "DA", with_size(old.str().unwrap_or(b"0 g"), size));
            }
            FieldChange::Outline(on) => {
                draft.change(own, |w| set_outline(self, w, *on));
                return Ok(draft.done(&[own])?.with_looks(&[own], None));
            }
        }
        let new = draft.done(&places)?;
        let redraw = matches!(change, FieldChange::Multiline(_) | FieldChange::Longest(_) | FieldChange::Options(_) | FieldChange::TextSize(_));
        Ok(if redraw { new.with_looks(&places, None) } else { new })
    }

    /// The widget to change on a page. If it is on another page too, that keeps the old one, and this one gets its own.
    fn place_for(&self, draft: &mut Draft, own: u32, index: usize, id: usize) -> Result<u32, Error> {
        let page = self.page(index)?;
        if !self.is_elsewhere(own, page) {
            return Ok(own);
        }
        let above = draft.dict(own).ok_or_else(missing)?;
        let field = match number(above.raw("Parent")) {
            Some(parent) if !above.has("T") => parent,
            _ => draft.split(own).ok_or_else(missing)?,
        };
        let copy = draft.dict(own).ok_or_else(missing)?;
        let new = draft.add(copy);
        draft.adopt(field, new);
        draft.change_places(page, |list| list[id] = Object::Ref(new, 0))?;
        let parent = page.num.map(|n| Object::Ref(n, self.file.generation(n)));
        draft.change(new, |w| w.0.extend(parent.map(|p| ("P".into(), p))));
        Ok(new)
    }

    /// A version with a radio button in another group.
    fn with_group(&self, mut draft: Draft, own: u32, (top, above): (u32, &Dict), group: &str) -> Result<Document, Error> {
        if group.is_empty() {
            return Err(Error("a group needs a name".into()));
        }
        let known = self.known_fields();
        let there = known.iter().find(|f| f.name == group);
        let flags = self.inherited(above, "Ff").int().unwrap_or(0);
        if field_type(self, above).as_deref() != Some("Btn") || flags & RADIO == 0 || there.is_some_and(|f| !f.radio) {
            return Err(Error("another field has this name".into()));
        }
        if there.is_some_and(|f| f.num == top) {
            return draft.done(&[own]);
        }
        let was_on = self.is_on(&self.file.object(own).dict().cloned().unwrap_or_default());
        let old = if top == own { draft.split(own).ok_or_else(missing)? } else { top };
        if was_on {
            draft.change(old, |f| drop(f.0.insert("V".into(), name("Off"))));
        }
        let target = match there {
            Some(f) if self.file.object(f.num).dict().is_some_and(|d| self.is_widget(d)) => draft.split(f.num).ok_or_else(missing)?,
            Some(f) => f.num,
            None => {
                let field = dict([("FT", name("Btn")), ("Ff", Object::Int(flags)), ("V", name("Off")), ("T", string(group))]);
                let num = draft.add(field);
                draft.enrol(num);
                num
            }
        };
        // Two buttons of a group with the same name for being on would go on together.
        let widget = draft.dict(own).ok_or_else(missing)?;
        let state = self.on_state(&widget).unwrap_or_else(|| "Yes".into());
        let new = self.free_state(&draft, target, Some(&state));
        let mut looks = self.file.get(&widget, "AP").dict().cloned().unwrap_or_default();
        for key in ["N", "D", "R"] {
            if let Object::Dict(mut states) = self.file.get(&looks, key)
                && states.has(&state)
            {
                let all = Arc::make_mut(&mut states);
                let look = all.0.remove(&state).unwrap_or_default();
                all.0.insert(new.as_str().into(), look);
                looks.0.insert(key.into(), Object::Dict(states));
            }
        }
        draft.strike(own);
        draft.change(own, |w| {
            w.0.insert("AS".into(), name("Off"));
            if !looks.0.is_empty() {
                w.0.insert("AP".into(), Object::Dict(looks.into()));
            }
        });
        draft.adopt(target, own);
        draft.done(&[own])
    }

    /// A version in which a field is at another place, also on another page, and its id there.
    pub fn move_field(&self, index: usize, id: usize, to: usize, rect: [f32; 4]) -> Result<(Document, usize), Error> {
        if index == to {
            return Ok((self.change_field(index, id, &FieldChange::Rect(rect))?, id));
        }
        let own = match self.widget_apart(index, id)? {
            Ok(own) => own,
            Err(apart) => return apart.move_field(index, id, to, rect),
        };
        let (from, page) = (self.page(index)?, self.page(to)?);
        let rect = self.undisplayed(page, rect)?;
        let widget = self.file.object(own).dict().cloned().ok_or_else(missing)?;
        if field_type(self, &widget).as_deref() == Some("Sig") && !self.inherited(&widget, "V").is_null() {
            return Err(Error("it is signed".into()));
        }
        let mut draft = Draft::new(self)?;
        let own = self.place_for(&mut draft, own, index, id)?;
        draft.change_places(from, |list| list.retain(|a| number(a) != Some(own)))?;
        let turn = (self.widget_turn(&widget) + page.rotate as i64 - from.rotate as i64).rem_euclid(360);
        let mut about = self.file.get(&widget, "MK").dict().cloned().unwrap_or_default();
        about.0.insert("R".into(), Object::Int(turn));
        let parent = page.num.map(|n| Object::Ref(n, self.file.generation(n)));
        draft.change(own, |w| {
            w.0.insert("Rect".into(), numbers(rect));
            w.0.insert("MK".into(), Object::Dict(about.into()));
            w.0.extend(parent.map(|p| ("P".into(), p)));
        });
        let id = self.file.get(&page.dict, "Annots").array().map_or(0, <[Object]>::len);
        draft.change_places(page, |list| list.push(Object::Ref(own, self.file.generation(own))))?;
        let moved = draft.done(&[own])?;
        let turned = turn != self.widget_turn(&widget);
        let is_box = field_type(self, &widget).as_deref() == Some("Btn") && !widget.has("PdfrondLook") && widget.has("AP");
        let redraw = !is_box || turned;
        Ok((if redraw { moved.with_looks(&[own], None) } else { moved }, id))
    }

    /// A version without a field on a page. If other places show it too, those stay.
    pub fn remove_field(&self, index: usize, id: usize) -> Result<Document, Error> {
        let own = match self.widget_apart(index, id)? {
            Ok(own) => own,
            Err(apart) => return apart.remove_field(index, id),
        };
        let page = self.page(index)?;
        let widget = self.file.object(own).dict().cloned().ok_or_else(missing)?;
        let is_signature = field_type(self, &widget).as_deref() == Some("Sig");
        if is_signature && !self.inherited(&widget, "V").is_null() {
            return Err(Error("it is signed".into()));
        }
        let mut draft = Draft::new(self)?;
        draft.change_places(page, |list| list.retain(|a| number(a) != Some(own)))?;
        if !self.is_elsewhere(own, page) {
            let (top, above) = self.field_above(own).ok_or_else(missing)?;
            if top != own && field_type(self, &above).as_deref() == Some("Btn") && self.is_on(&widget) && self.places_of(top, &above).len() > 1 {
                // The button that was on is gone. A box to tick can have other places that are still on.
                if self.inherited(&above, "Ff").int().unwrap_or(0) & RADIO != 0 {
                    draft.change(top, |f| drop(f.0.insert("V".into(), name("Off"))));
                }
            }
            draft.strike(own);
            if is_signature && !self.known_fields().iter().any(|f| f.signature && f.num != own && f.num != top) {
                draft.form.0.remove("SigFlags");
            }
        }
        draft.done(&[])
    }
}

/// Puts a line around a widget, or takes it away.
fn set_outline(document: &Document, widget: &mut Dict, on: bool) {
    let mut about = document.file.get(widget, "MK").dict().cloned().unwrap_or_default();
    about.0.remove("BC");
    if on {
        about.0.insert("BC".into(), numbers([LINE_GREY]));
        widget.0.insert("BS".into(), Object::Dict(Arc::new(dict([("W", Object::Real(LINE_WIDTH as f64)), ("S", name("S"))]))));
    } else {
        // Without this, a line of the usual width would be meant.
        widget.0.insert("BS".into(), Object::Dict(Arc::new(dict([("W", Object::Int(0))]))));
    }
    widget.0.remove("Border");
    if about.0.is_empty() {
        widget.0.remove("MK");
    } else {
        widget.0.insert("MK".into(), Object::Dict(about.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Fill;

    fn page(more: &str, rest: &str, catalog: &str) -> Document {
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R{catalog}>> endobj\n\
             2 0 obj <</Type/Pages/Count 2/Kids[3 0 R 4 0 R]/MediaBox[0 0 300 200]/Resources<</Font<</F 9 0 R>>>>>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R{more}>> endobj\n\
             4 0 obj <</Type/Page/Parent 2 0 R/Rotate 90{more}>> endobj\n\
             9 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica>> endobj\n{rest}\n\
             trailer <</Root 1 0 R/Size 30>>"
        );
        Document::open(file.into_bytes()).unwrap()
    }

    fn blank() -> Document {
        page("", "", "")
    }

    fn again(document: &Document) -> Document {
        document.reopen(document.save()).unwrap()
    }

    fn near(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
    }

    fn new(kind: FieldKind, rect: [f32; 4]) -> FieldSetup {
        FieldSetup::new(kind, rect)
    }

    /// Checks that the form and the pages agree with each other, as ISO 32000-1, 12.7 has it.
    fn check(document: &Document) {
        let file = &document.file;
        let form = document.form_dict();
        let mut listed = vec![];
        let mut queue: Vec<(Object, Option<u32>)> = file.get(&form, "Fields").array().unwrap().iter().map(|f| (f.clone(), None)).collect();
        while let Some((field, parent)) = queue.pop() {
            let num = number(&field).expect("fields are objects of their own");
            assert!(!listed.contains(&num), "listed twice");
            listed.push(num);
            let object = file.object(num);
            let dict = object.dict().expect("the field is there");
            assert_eq!(number(dict.raw("Parent")), parent);
            let kids = file.get(dict, "Kids");
            assert!(!kids.array().is_some_and(<[Object]>::is_empty), "a field without places");
            queue.extend(kids.array().unwrap_or_default().iter().map(|k| (k.clone(), Some(num))));
            if document.is_widget(dict) {
                assert!(["Tx", "Btn", "Ch", "Sig"].contains(&field_type(document, dict).unwrap().as_str()));
                assert!(kids.is_null());
                let looks = file.get(file.get(dict, "AP").dict().expect("it has a look"), "N");
                match looks {
                    Object::Dict(states) => {
                        assert!(states.has(file.get(dict, "AS").name().unwrap()) && states.has("Off") && states.0.len() == 2);
                    }
                    look => assert!(look.stream().is_some_and(|s| s.dict.has("BBox"))),
                }
            } else {
                assert!(parent.is_some() || dict.has("T"));
            }
        }
        for page in &file.pages {
            for a in file.get(&page.dict, "Annots").array().unwrap_or_default() {
                let num = number(a).unwrap();
                let object = file.object(num);
                let dict = object.dict().unwrap();
                assert!(listed.contains(&num), "a widget that no field has");
                assert_eq!(number(dict.raw("P")), page.num);
            }
        }
    }

    #[test]
    fn makes_every_kind_on_any_page() {
        for on in 0..2 {
            let mut document = blank();
            let kinds = [FieldKind::Text, FieldKind::Tick, FieldKind::List, FieldKind::Signature];
            for (i, kind) in kinds.into_iter().enumerate() {
                let rect = [20.0, 20.0 + 30.0 * i as f32, 120.0, 40.0 + 30.0 * i as f32];
                let options = if kind == FieldKind::List { vec!["Red".into(), "Bl\u{e5}".into()] } else { vec![] };
                let (next, id) = document.add_field(on, &FieldSetup { options, required: true, ..new(kind, rect) }).unwrap();
                document = next;
                let made = document.field_setups(on).remove(id);
                assert!(near(made.rect, rect) && made.kind == kind && made.required && made.outline && !made.read_only, "{made:?}");
            }
            let document = again(&document);
            check(&document);
            let setups = document.field_setups(on);
            assert_eq!(setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Text 1", "Checkbox 1", "Dropdown 1", "Signature 1"]);
            assert_eq!(setups[2].options, ["Red", "Bl\u{e5}"]);
            // And they can be filled in.
            let filled = document.fill(on, 0, Fill::Text("Zo\u{eb}")).unwrap();
            let filled = filled.fill(on, 1, Fill::On(true)).unwrap().fill(on, 2, Fill::Choose(&[1])).unwrap();
            let fields = again(&filled).form_fields(on);
            assert_eq!((fields[0].text.as_str(), fields[2].text.as_str(), fields[0].on_side), ("Zo\u{eb}", "Bl\u{e5}", false));
            assert!(matches!(fields[1].input, Input::Check { on: true, radio: false }));
            let text = filled.page_text(on);
            assert_eq!(text.turn(), 0);
            check(&filled);
        }
    }

    #[test]
    fn radio_buttons_share_a_group() {
        let mut document = blank();
        for i in 0..3 {
            let name = if i == 0 { "" } else { "Choice 1" };
            let y = 20.0 + 30.0 * i as f32;
            document = document.add_field(1, &FieldSetup { name: name.into(), ..new(FieldKind::Radio, [20.0, y, 34.0, y + 14.0]) }).unwrap().0;
        }
        check(&document);
        assert!(document.has_radio_group("Choice 1") && !document.has_radio_group("Other"));
        let on = |d: &Document| d.form_fields(1).iter().map(|f| matches!(f.input, Input::Check { on: true, radio: true })).collect::<Vec<_>>();
        let document = document.fill(1, 1, Fill::On(true)).unwrap();
        assert_eq!(on(&document), [false, true, false]);
        let document = again(&document.fill(1, 2, Fill::On(true)).unwrap());
        assert_eq!(on(&document), [false, false, true]);
        // One goes to a group of its own, and comes back.
        let apart = document.change_field(1, 2, &FieldChange::Group("Choice 2")).unwrap();
        check(&apart);
        assert_eq!(apart.field_setups(1).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Choice 1", "Choice 1", "Choice 2"]);
        assert_eq!(on(&apart.fill(1, 0, Fill::On(true)).unwrap().fill(1, 2, Fill::On(true)).unwrap()), [true, false, true]);
        let back = apart.change_field(1, 2, &FieldChange::Group("Choice 1")).unwrap();
        check(&back);
        assert_eq!(on(&back.fill(1, 0, Fill::On(true)).unwrap().fill(1, 2, Fill::On(true)).unwrap()), [false, false, true]);
        // The group goes with its last button.
        let gone = (0..3).try_fold(back, |d, _| d.remove_field(1, 0)).unwrap();
        check(&gone);
        assert!(!gone.has_radio_group("Choice 1") && gone.field_setups(1).is_empty());
    }

    #[test]
    fn settings_change() {
        let (document, id) = blank().add_field(0, &new(FieldKind::Text, [20.0, 20.0, 120.0, 40.0])).unwrap();
        let (document, other) = document.add_field(0, &new(FieldKind::Text, [20.0, 60.0, 120.0, 80.0])).unwrap();
        assert_eq!(document.field_setups(0)[other].name, "Text 2");
        assert!(document.change_field(0, other, &FieldChange::Name("Text 1")).is_err() && document.change_field(0, other, &FieldChange::Name(" ")).is_err());
        let changes = [
            FieldChange::Name("Na.me"),
            FieldChange::ReadOnly(true),
            FieldChange::Required(true),
            FieldChange::Multiline(true),
            FieldChange::Longest(Some(5)),
            FieldChange::TextSize(9.0),
            FieldChange::Outline(false),
            FieldChange::Rect([30.0, 20.0, 180.0, 90.0]),
        ];
        let filled = document.fill(0, id, Fill::Text("Hello")).unwrap();
        let new = changes.iter().try_fold(filled, |d, c| d.change_field(0, id, c)).unwrap();
        let new = again(&new);
        check(&new);
        let s = new.field_setups(0).remove(id);
        assert!(s.name == "Na_me" && s.read_only && s.required && s.multiline && s.longest == Some(5) && !s.outline);
        assert!(s.text_size == 9.0 && near(s.rect, [30.0, 20.0, 180.0, 90.0]));
        assert_eq!(new.form_fields(0)[id].text, "Hello");
        assert_eq!(new.page_text(0).len(), 5);
        let back = new.change_field(0, id, &FieldChange::Longest(None)).unwrap();
        assert_eq!(back.field_setups(0)[id].longest, None);
    }

    #[test]
    fn choices_that_go_are_not_chosen() {
        let options = ["a".to_string(), "b".into(), "c".into()];
        let (document, id) = blank().add_field(0, &FieldSetup { options: options.to_vec(), ..new(FieldKind::List, [20.0, 20.0, 120.0, 40.0]) }).unwrap();
        let chosen = document.fill(0, id, Fill::Choose(&[2])).unwrap();
        let fewer = chosen.change_field(0, id, &FieldChange::Options(&["c".into(), "d".into()])).unwrap();
        assert!(matches!(&fewer.form_fields(0)[id].input, Input::Choice { chosen, .. } if chosen == &[0]));
        let none = chosen.change_field(0, id, &FieldChange::Options(&options[..2])).unwrap();
        assert_eq!(none.form_fields(0)[id].text, "");
        check(&none);
    }

    #[test]
    fn the_order_follows_the_page() {
        let mut document = blank();
        for rect in [[20.0, 100.0, 60.0, 120.0], [80.0, 22.0, 120.0, 40.0], [20.0, 20.0, 60.0, 40.0], [20.0, 60.0, 60.0, 80.0]] {
            document = document.add_field(1, &new(FieldKind::Text, rect)).unwrap().0;
        }
        let names = |d: &Document| d.field_setups(1).into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(&document), ["Text 3", "Text 2", "Text 4", "Text 1"]);
        let moved = document.change_field(1, 0, &FieldChange::Rect([20.0, 85.0, 60.0, 95.0])).unwrap();
        let (sorted, id) = moved.field_in_order(1, 0).unwrap();
        assert_eq!((names(&sorted.unwrap()), id), (["Text 2", "Text 4", "Text 3", "Text 1"].map(String::from).to_vec(), 2));
        assert!(document.field_in_order(1, 0).unwrap().0.is_none());
    }

    #[test]
    fn fields_go_to_other_pages() {
        let (document, id) = blank().add_field(0, &new(FieldKind::Text, [20.0, 20.0, 120.0, 40.0])).unwrap();
        let (moved, id) = document.fill(0, id, Fill::Text("Along")).unwrap().move_field(0, id, 1, [30.0, 50.0, 130.0, 70.0]).unwrap();
        check(&moved);
        assert!(moved.field_setups(0).is_empty() && near(moved.field_setups(1)[id].rect, [30.0, 50.0, 130.0, 70.0]));
        let field = moved.form_fields(1).remove(id);
        assert_eq!((field.text.as_str(), field.on_side), ("Along", false));
        let gone = moved.remove_field(1, id).unwrap();
        check(&gone);
        assert!(!gone.file.pages[1].dict.has("Annots"));
    }

    /// A form of another program: fields in a field, one with a place on both pages, a widget on two pages, and a radio button alone.
    fn foreign() -> Document {
        page(
            "/Annots[10 0 R 12 0 R 14 0 R 15 0 R]",
            "10 0 obj <</Type/Annot/Subtype/Widget/FT/Tx/T(both)/V(Here)/Rect[10 150 110 170]/AA<</K 20 0 R/E 20 0 R>>/MaxLen 9>> endobj\n\
             11 0 obj <</T(person)/Kids[13 0 R]>> endobj\n\
             12 0 obj <</Type/Annot/Subtype/Widget/Parent 13 0 R/Rect[10 100 110 120]>> endobj\n\
             13 0 obj <</FT/Tx/T(name)/Parent 11 0 R/Kids[12 0 R]>> endobj\n\
             14 0 obj <</Type/Annot/Subtype/Widget/FT/Btn/Ff 32768/T(pick)/V/A/AS/A/Rect[10 50 30 70]/AP<</N<</A 21 0 R/Off 21 0 R>>>>>> endobj\n\
             15 0 obj <</Type/Annot/Subtype/Widget/FT/Btn/Ff 65536/T(push)/Rect[60 50 90 70]/AP<</N 21 0 R>>>> endobj\n\
             20 0 obj <</S/JavaScript/JS(x)>> endobj\n\
             21 0 obj <</Type/XObject/Subtype/Form/BBox[0 0 20 20]/Length 0>> stream\n\nendstream endobj\n\
             22 0 obj <</Fields[10 0 R 11 0 R 14 0 R 15 0 R]/CO[10 0 R]/XFA(old)/DR 23 0 R>> endobj\n\
             23 0 obj <</Font<</Helv 9 0 R>>>> endobj",
            "/AcroForm 22 0 R",
        )
    }

    #[test]
    fn forms_of_other_programs() {
        let form = foreign();
        let setups = form.field_setups(0);
        assert_eq!(setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["both", "name", "pick", "push"]);
        assert_eq!(setups[3].kind, FieldKind::Button);
        // On the other page, it stays where it was, and both are still the same field.
        let moved = form.change_field(0, 0, &FieldChange::Rect([50.0, 10.0, 150.0, 40.0])).unwrap();
        assert!(near(moved.field_setups(0)[0].rect, [50.0, 10.0, 150.0, 40.0]));
        assert!(near(moved.field_setups(1)[0].rect, form.field_setups(1)[0].rect));
        let filled = again(&moved.fill(0, 0, Fill::Text("Changed")).unwrap());
        assert_eq!((filled.form_fields(0)[0].text.as_str(), filled.form_fields(1)[0].text.as_str()), ("Changed", "Changed"));
        let form_dict = moved.form_dict();
        let field = number(&moved.file.get(&form_dict, "Fields").array().unwrap()[0]).unwrap();
        assert!(field != 10 && number(&moved.file.get(&form_dict, "CO").array().unwrap()[0]) == Some(field) && !form_dict.has("XFA"));
        // The sum goes with the field, and what happens on the way in with its place.
        let acts = |num: u32| moved.file.get(moved.file.object(num).dict().unwrap(), "AA").dict().unwrap().0.keys().map(|k| k.to_string()).collect::<Vec<_>>();
        assert_eq!((acts(field), acts(10)), (vec!["K".to_string()], vec!["E".to_string()]));

        // Removing it from one page keeps the other. Then the field goes too.
        let one = form.remove_field(0, 0).unwrap();
        assert_eq!((one.field_setups(0).len(), one.field_setups(1).len()), (3, 4));
        assert_eq!(one.form_dict().0["Fields"].array().unwrap().len(), 4);
        let none = one.remove_field(1, 0).unwrap();
        assert_eq!(none.form_dict().0["Fields"].array().unwrap().len(), 3);
        assert!(!none.form_dict().has("CO"));
        // The one around it has nothing left either.
        let none = none.remove_field(0, 0).unwrap().remove_field(1, 0).unwrap();
        assert_eq!(none.form_dict().0["Fields"].array().unwrap().len(), 2);

        // The same name elsewhere in the form is not the same field.
        let (more, id) = form.add_field(0, &FieldSetup { name: "name".into(), ..new(FieldKind::Text, [10.0, 5.0, 60.0, 20.0]) }).unwrap();
        assert_eq!((more.field_setups(0)[id].name.as_str(), id), ("name", 0));
        // A lone radio button gets company.
        let (more, id) = form.add_field(0, &FieldSetup { name: "pick".into(), ..new(FieldKind::Radio, [40.0, 130.0, 54.0, 144.0]) }).unwrap();
        let more = again(&more.fill(0, id, Fill::On(true)).unwrap());
        let on: Vec<bool> = more.form_fields(0).iter().filter(|f| matches!(f.input, Input::Check { .. })).map(|f| matches!(f.input, Input::Check { on: true, .. })).collect();
        assert_eq!(on.iter().filter(|o| **o).count(), 1);
    }

    #[test]
    fn unusual_places_for_the_form() {
        // The form is part of the catalog, and the widget part of the page.
        let form = page("/Annots[<</Type/Annot/Subtype/Widget/FT/Tx/T(own)/Rect[10 10 110 30]>>]", "", "/AcroForm<</Fields[]>>");
        let (more, _) = form.add_field(0, &new(FieldKind::Tick, [10.0, 10.0, 24.0, 24.0])).unwrap();
        let more = again(&more);
        assert_eq!(more.field_setups(0).len(), 2);
        assert_eq!(more.form_dict().0["Fields"].array().unwrap().len(), 1);
        let named = form.change_field(0, 0, &FieldChange::Name("new")).unwrap();
        assert_eq!((named.field_setups(0)[0].name.as_str(), named.field_setups(1)[0].name.as_str()), ("new", "own"));
        assert_eq!(form.remove_field(0, 0).unwrap().field_setups(0).len(), 0);
        // Signed ones stay as they are.
        let signed = page("/Annots[10 0 R]", "10 0 obj <</Type/Annot/Subtype/Widget/FT/Sig/T(s)/V 11 0 R/Rect[10 10 110 30]>> endobj 11 0 obj <</Type/Sig>> endobj", "/AcroForm<</Fields[10 0 R]>>");
        assert!(signed.field_setups(0)[0].signed && signed.remove_field(0, 0).is_err() && signed.change_field(0, 0, &FieldChange::Rect([0.0, 0.0, 20.0, 20.0])).is_err());
        assert!(blank().add_field(0, &new(FieldKind::Text, [10.0, 10.0, 10.0, 30.0])).is_err());
        assert!(blank().add_field(0, &new(FieldKind::Button, [10.0, 10.0, 40.0, 30.0])).is_err());
    }

    #[test]
    fn names_come_from_the_page() {
        let content = "BT /F 12 Tf 20 150 Td (Your name: ______) Tj 0 -30 Td (Date) Tj ET 20 80 10 10 re S BT /F 12 Tf 36 81 Td (I agree) Tj ET 60 118 100 14 re S";
        let form = page("/Contents 10 0 R", &format!("10 0 obj <</Length {}>> stream\n{content}\nendstream endobj", content.len()), "");
        let found = form.find_fields(0).unwrap();
        assert_eq!(found.iter().filter(|f| f.kind == FieldKind::Tick).count(), 1);
        let (made, count) = form.with_found_fields().unwrap();
        // On the turned page the lines run downwards, so only its small square counts.
        assert_eq!(count, 4);
        let names: Vec<String> = made.field_setups(0).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Your name", "Date", "I agree"]);
        check(&made);
        // Nothing more the second time.
        assert!(made.with_found_fields().is_err());
        assert!(blank().with_found_fields().is_err());
    }

    #[test]
    fn free_names_count_on() {
        let taken = ["Name", "Name 2", "Text 9"];
        let free = |base: &str| free_name(base, |n| taken.contains(&n));
        assert_eq!((free("Name"), free("Text 9"), free("Other"), free("")), ("Name 3".into(), "Text 10".into(), "Other".into(), "Field".into()));
        let sized = with_size(b"0 0 1 rg /Arial 12 Tf", 0.0);
        assert_eq!(sized.str().unwrap(), b"0 0 1 rg /Arial 0 Tf");
        assert_eq!(with_size(b"0 g", 10.5).str().unwrap(), b"/Helv 10.5 Tf 0 g");
    }
}
