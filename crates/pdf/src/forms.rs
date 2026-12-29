//! Filling in forms. A field has a value and one or more places on pages that show it, called widgets.
use crate::annotate::{
    LINE, Rgb, Run, Shape, TextRow, compressed, dict, draw_outline, fraction, is_right_to_left, lay_out, name, numbers, string,
};
use crate::document::Page;
use crate::links::{decode_text, displayed};
use crate::object::{Dict, Object};
use crate::{Document, Error};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Arc;

#[derive(Clone, PartialEq, Debug)]
pub enum Input {
    Text { multiline: bool, password: bool, max: Option<usize> },
    /// `on` is whether this place is ticked. Only a radio button stays on when it is pressed again.
    Check { radio: bool, on: bool },
    /// What can be chosen, as shown, and what is.
    Choice { options: Vec<String>, chosen: Vec<usize>, editable: bool, multiple: bool, list: bool },
}

/// A place on a page to fill something in.
#[derive(Clone, PartialEq, Debug)]
pub struct FormField {
    /// Its place among the annotations of the page.
    pub id: usize,
    pub rect: [f32; 4],
    pub input: Input,
    /// What it says now.
    pub text: String,
    /// What it is for, if the form says so.
    pub about: String,
    /// 0 if the text is as large as fits.
    pub text_size: f32,
    /// 0 for left, 0.5 for the middle, 1 for right.
    pub align: f32,
    /// It lies on its side.
    pub on_side: bool,
    pub read_only: bool,
}

pub enum Fill<'a> {
    Text(&'a str),
    /// Ticks or clears a box, or chooses a radio button.
    On(bool),
    /// By their places among the options.
    Choose(&'a [usize]),
}

/// A field of a form while something is typed in it.
pub struct Typed {
    /// A version of the document in which the field shows it. Its value there is still the old one.
    pub document: Document,
    pub shape: Shape,
    pub color: Rgb,
    pub rows: Vec<TypedRow>,
    /// How far the text is moved to the left and up, to have the cursor in sight.
    pub scroll: (f32, f32),
}

/// A row of text in a field, from the top left of the field before it is turned.
#[derive(Clone, Debug, PartialEq)]
pub struct TypedRow {
    pub top: f32,
    pub height: f32,
    /// Where characters start, as bytes of the text, and how far from the left. The last place is the end of the row.
    pub places: Vec<(usize, f32)>,
}

/// What only matters for text that is still being typed.
#[derive(Default)]
struct Typing {
    cursor: usize,
    scroll: (f32, f32),
    rows: Vec<TypedRow>,
}

impl Typing {
    /// Moves the text no further than needed to have the cursor in sight. `whole` is the size of all of it.
    fn follow(&mut self, whole: (f32, f32), room: (f32, f32)) {
        let row = self.rows.iter().rfind(|r| r.places.first().is_some_and(|p| p.0 <= self.cursor));
        let Some(row) = row.or(self.rows.first()) else { return };
        let x = row.places.iter().rfind(|p| p.0 <= self.cursor).map_or(0.0, |p| p.1);
        let fit = |now: f32, from: f32, to: f32, whole: f32, room: f32| now.min(from).max(to - room).min(whole - room).max(0.0);
        self.scroll.0 = fit(self.scroll.0, x, x, whole.0, room.0);
        self.scroll.1 = fit(self.scroll.1, row.top, row.top + row.height, whole.1, room.1);
    }
}

pub(crate) const READ_ONLY: i64 = 1;
pub(crate) const MULTILINE: i64 = 1 << 12;
const PASSWORD: i64 = 1 << 13;
pub(crate) const NEVER_OFF: i64 = 1 << 14;
pub(crate) const RADIO: i64 = 1 << 15;
pub(crate) const PUSH: i64 = 1 << 16;
pub(crate) const COMBO: i64 = 1 << 17;
const EDITABLE: i64 = 1 << 18;
const IN_UNISON: i64 = 1 << 25;
const MULTIPLE: i64 = 1 << 21;
pub(crate) const COMB: i64 = 1 << 24;
/// How deep fields can be nested.
pub(crate) const DEEPEST: usize = 32;

/// An option of a choice: what is stored, and what is shown.
pub(crate) type Choices = Vec<(Object, String)>;

/// How a widget shows text.
pub(crate) struct Style {
    font: Dict,
    pub(crate) size: f32,
    color: Rgb,
    align: f32,
}

/// What says how a widget's text looks, wherever it is.
fn widget_style(document: &Document, widget: &Dict) -> Dict {
    dict([("DA", document.inherited(widget, "DA"))])
}

pub(crate) fn field_type(document: &Document, widget: &Dict) -> Option<String> {
    document.inherited(widget, "FT").name().map(str::to_string)
}

impl Document {
    pub(crate) fn form(&self) -> Object {
        let root = self.file.get(&self.file.trailer, "Root");
        root.dict().map(|r| self.file.get(r, "AcroForm")).unwrap_or_default()
    }

    /// A value that fields get from those they belong to, or from the whole form.
    pub(crate) fn inherited(&self, widget: &Dict, key: &str) -> Object {
        let mut now = widget.clone();
        for _ in 0..DEEPEST {
            let value = self.file.get(&now, key);
            if !value.is_null() {
                return value;
            }
            let Some(parent) = self.file.get(&now, "Parent").dict().cloned() else { break };
            now = parent;
        }
        self.form().dict().map(|f| self.file.get(f, key)).unwrap_or_default()
    }

    pub(crate) fn form_text(&self, object: &Object) -> String {
        let text = match object {
            Object::Str(text) => decode_text(text),
            Object::Stream(s) => decode_text(&self.file.decode(s)),
            Object::Name(name) => name.to_string(),
            _ => String::new(),
        };
        text.replace("\r\n", "\n").replace('\r', "\n")
    }

    pub(crate) fn choices(&self, widget: &Dict) -> Choices {
        let options = self.inherited(widget, "Opt");
        let option = |o: &Object| match self.file.resolve(o) {
            Object::Array(pair) if pair.len() >= 2 => {
                (self.file.resolve(&pair[0]), self.form_text(&self.file.resolve(&pair[1])))
            }
            one => (one.clone(), self.form_text(&one)),
        };
        options.array().unwrap_or_default().iter().map(option).collect()
    }

    /// The name of the state in which a box is ticked.
    pub(crate) fn on_state(&self, widget: &Dict) -> Option<Arc<str>> {
        let appearance = self.file.get(widget, "AP");
        let states = ["N", "D"].into_iter().filter_map(|key| match self.file.get(appearance.dict()?, key) {
            Object::Dict(states) => Some((*states).clone()),
            _ => None,
        });
        states.flat_map(|s| s.0.into_keys().collect::<Vec<_>>()).find(|k| &**k != "Off")
    }

    /// Whether there is a picture of a box in this state.
    fn shows_state(&self, widget: &Dict, state: &str) -> bool {
        let appearance = self.file.get(widget, "AP");
        let normal = appearance.dict().map(|a| self.file.get(a, "N")).unwrap_or_default();
        matches!(&normal, Object::Dict(states) if self.file.get(states, state).stream().is_some())
    }

    pub(crate) fn is_on(&self, widget: &Dict) -> bool {
        let state = self.file.get(widget, "AS");
        let value = self.inherited(widget, "V");
        match (state.name(), value.name()) {
            (Some(state), _) => state != "Off",
            (None, Some(value)) => value != "Off" && self.on_state(widget).is_none_or(|on| &*on == value),
            _ => false,
        }
    }

    /// The places on a page where something can be filled in, in the order of the page.
    pub fn form_fields(&self, index: usize) -> Vec<FormField> {
        let Some(page) = self.file.pages.get(index) else { return vec![] };
        let list = self.file.get(&page.dict, "Annots");
        let list = list.array().unwrap_or_default();
        list.iter().enumerate().filter_map(|(id, a)| self.form_field(page, id, self.file.resolve(a).dict()?)).collect()
    }

    pub(crate) fn form_field(&self, page: &Page, id: usize, widget: &Dict) -> Option<FormField> {
        if self.file.get(widget, "Subtype").name() != Some("Widget") {
            return None;
        }
        let hidden = self.file.get(widget, "F").int().unwrap_or(0) & 0b10_0010 != 0;
        let flags = self.inherited(widget, "Ff").int().unwrap_or(0);
        let value = self.inherited(widget, "V");
        let mut text = self.form_text(&value);
        let input = match self.inherited(widget, "FT").name()? {
            _ if hidden => return None,
            "Tx" => Input::Text {
                multiline: flags & MULTILINE != 0,
                password: flags & PASSWORD != 0,
                max: self.inherited(widget, "MaxLen").int().and_then(|m| usize::try_from(m).ok()).filter(|m| *m > 0),
            },
            "Btn" if flags & PUSH == 0 => Input::Check { radio: flags & RADIO != 0, on: self.is_on(widget) },
            "Ch" => {
                let choices = self.choices(widget);
                let values: Vec<String> = match &value {
                    Object::Array(all) => all.iter().map(|v| self.form_text(&self.file.resolve(v))).collect(),
                    Object::Null => vec![],
                    _ => vec![text.clone()],
                };
                let stored: Vec<String> = choices.iter().map(|c| self.form_text(&c.0)).collect();
                // Several options can store the same, and then only the places tell them apart.
                let places = self.inherited(widget, "I");
                let places: Vec<usize> =
                    places.array().unwrap_or_default().iter().filter_map(|i| usize::try_from(self.file.resolve(i).int()?).ok()).collect();
                let agree = places.len() == values.len()
                    && places.iter().all(|i| stored.get(*i).is_some_and(|s| values.contains(s)))
                    && values.iter().all(|v| places.iter().any(|i| stored[*i] == *v));
                let find = |v: &String| stored.iter().position(|s| s == v).or_else(|| choices.iter().position(|c| c.1 == *v));
                let chosen: Vec<usize> = if agree { places } else { values.iter().filter_map(find).collect() };
                if !chosen.is_empty() {
                    text = chosen.iter().map(|i| choices[*i].1.as_str()).collect::<Vec<_>>().join(", ");
                }
                Input::Choice {
                    options: choices.into_iter().map(|c| c.1).collect(),
                    chosen,
                    editable: flags & COMBO != 0 && flags & EDITABLE != 0,
                    multiple: flags & COMBO == 0 && flags & MULTIPLE != 0,
                    list: flags & COMBO == 0,
                }
            }
            _ => return None,
        };
        let style = self.form_style(widget);
        Some(FormField {
            id,
            rect: displayed(page, &self.file.numbers(widget.raw("Rect")))?,
            input,
            text,
            about: self.form_text(&self.inherited(widget, "TU")),
            text_size: style.size,
            align: style.align,
            on_side: (page.rotate as i64 - self.widget_turn(widget)) % 180 != 0,
            read_only: flags & READ_ONLY != 0,
        })
    }

    /// A version with something else in a field, on every page that shows it, but not in what is calculated from it: see `fill`.
    /// What a script calculates also goes where nobody can type.
    pub(crate) fn fill_in(&self, page: usize, id: usize, fill: Fill, by_script: bool) -> Result<Document, Error> {
        let missing = || Error("the field is not there any more".into());
        let shown = self.file.pages.get(page).ok_or_else(missing)?;
        let field = self.form_fields(page).into_iter().find(|f| f.id == id).ok_or_else(missing)?;
        if field.read_only && !by_script {
            return Err(Error("the form does not allow it".into()));
        }
        let own = self.file.get(&shown.dict, "Annots").array().and_then(|a| a.get(id)).cloned().ok_or_else(missing)?;
        let Object::Ref(own, _) = own else {
            // Written right in the list of the page. It becomes an object of its own first.
            let num = shown.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
            let mut list = self.file.get(&shown.dict, "Annots").array().unwrap_or_default().to_vec();
            let new = self.file.fresh_number();
            list[id] = Object::Ref(new, 0);
            let mut page_dict = (*shown.dict).clone();
            page_dict.0.insert("Annots".into(), Object::Array(list.into()));
            return self.with([(new, own), (num, Object::Dict(page_dict.into()))]).fill_in(page, id, fill, by_script);
        };
        let widget = self.file.object(own).dict().cloned().ok_or_else(missing)?;

        let (top, above) = self.field_above(own).ok_or_else(missing)?;
        let mut widgets = self.places_of(top, &above);
        if !widgets.contains(&own) {
            widgets.push(own);
        }
        // Fields with the same name are the same field, even if the file has them apart.
        let mut twins: Vec<(u32, Dict)> = vec![];
        if !above.has("Parent") && above.has("T") {
            let called = self.form_text(&self.file.get(&above, "T"));
            let fields = self.form().dict().map(|f| self.file.get(f, "Fields")).unwrap_or_default();
            for field in fields.array().unwrap_or_default() {
                let Object::Ref(num, _) = *field else { continue };
                let Some(twin) = self.file.object(num).dict().cloned().filter(|_| num != top) else { continue };
                if self.form_text(&self.file.get(&twin, "T")) == called && field_type(self, &twin) == field_type(self, &widget) {
                    widgets.extend(self.places_of(num, &twin));
                    twins.push((num, twin));
                }
            }
        }

        let flags = self.inherited(&widget, "Ff").int().unwrap_or(0);
        let mut changes: BTreeMap<u32, Object> = BTreeMap::new();
        let mut shown_text = String::new();
        let mut picked: Vec<usize> = vec![];
        let value;
        let mut state: Option<Arc<str>> = None;
        match (fill, &field.input) {
            (Fill::Text(text), Input::Text { multiline, max, .. }) => {
                let mut text = if *multiline { text.to_string() } else { text.replace('\n', " ") };
                if let Some(max) = max {
                    text = text.chars().take(*max).collect();
                }
                value = string(&text);
                shown_text = text;
            }
            (Fill::Text(text), Input::Choice { editable: true, options, .. }) => match options.iter().position(|o| o == text) {
                Some(i) => {
                    value = self.choices(&widget)[i].0.clone();
                    shown_text = text.into();
                    picked = vec![i];
                }
                None => {
                    value = string(text);
                    shown_text = text.into();
                }
            },
            (Fill::Choose(chosen), Input::Choice { options, multiple, .. }) => {
                picked = chosen.iter().copied().filter(|i| *i < options.len()).collect();
                picked.sort_unstable();
                picked.dedup();
                if !multiple {
                    picked.truncate(1);
                }
                let choices = self.choices(&widget);
                let values: Vec<Object> = picked.iter().map(|i| choices[*i].0.clone()).collect();
                value = match values.len() {
                    0 => Object::Null,
                    1 => values[0].clone(),
                    _ => Object::Array(values.into()),
                };
                shown_text = picked.first().map(|i| options[*i].clone()).unwrap_or_default();
            }
            (Fill::On(on), Input::Check { radio, .. }) => {
                if !on && *radio && flags & NEVER_OFF != 0 {
                    return Err(Error("one of these has to be chosen".into()));
                }
                let name: Arc<str> = self.on_state(&widget).unwrap_or_else(|| "Yes".into());
                let name = if on { name } else { "Off".into() };
                value = Object::Name(name.clone());
                state = Some(name);
            }
            _ => return Err(Error("the field is of another kind".into())),
        }

        // The value goes with the field.
        let set_value = |field: &mut Dict| {
            field.0.insert("V".into(), value.clone());
            if value.is_null() {
                field.0.remove("V");
            }
            // Formatted text would win over it.
            field.0.remove("RV");
            field.0.remove("I");
            if matches!(field_type(self, &widget).as_deref(), Some("Ch")) && !picked.is_empty() {
                field.0.insert("I".into(), Object::Array(Arc::new(picked.iter().map(|i| Object::Int(*i as i64)).collect())));
            }
        };
        if top != own || !widgets.contains(&top) {
            let mut field = above.clone();
            set_value(&mut field);
            changes.insert(top, Object::Dict(field.into()));
        }
        for (num, twin) in &twins {
            let mut field = twin.clone();
            set_value(&mut field);
            changes.insert(*num, Object::Dict(field.into()));
        }
        for num in &widgets {
            let Some(mut widget) = self.file.object(*num).dict().cloned() else { continue };
            if *num == top || widget.has("V") || twins.iter().any(|t| t.0 == *num) {
                set_value(&mut widget);
            }
            if let Some(state) = &state {
                let on = self.on_state(&widget);
                // Radio buttons that store the same go on one at a time, unless the form says otherwise.
                let alone = flags & RADIO != 0 && flags & IN_UNISON == 0;
                let is_on = &**state != "Off" && on.as_deref().is_none_or(|on| on == &**state) && (on.is_some() && !alone || *num == own);
                widget.0.insert("AS".into(), Object::Name(if is_on { state.clone() } else { "Off".into() }));
                if !self.shows_state(&widget, on.as_deref().unwrap_or("Yes")) {
                    self.tick_appearance(&mut widget, on.as_deref().unwrap_or("Yes"), &mut changes);
                }
            } else {
                self.text_appearance(&mut widget, &shown_text, &picked, &mut changes);
            }
            changes.insert(*num, Object::Dict(widget.into()));
        }

        // Readers that know the older kind of form would show its old values.
        let root = self.file.trailer.raw("Root").clone();
        if let Object::Ref(root, _) = root
            && let Some(mut catalog) = self.file.object(root).dict().cloned()
            && let Some(mut form) = self.file.get(&catalog, "AcroForm").dict().cloned()
            && form.0.remove("XFA").is_some()
        {
            match catalog.raw("AcroForm") {
                Object::Ref(num, _) => drop(changes.insert(*num, Object::Dict(form.into()))),
                _ => {
                    catalog.0.insert("AcroForm".into(), Object::Dict(form.into()));
                    changes.insert(root, Object::Dict(catalog.into()));
                }
            }
        }
        // The pages are replaced too, which is how others notice that they changed.
        for (num, page) in self.pages_showing(&widgets) {
            changes.insert(num, Object::Dict(page.into()));
        }
        Ok(self.with(changes))
    }

    /// The field that a widget belongs to. The field itself has the name, and its widgets may be separate, below it.
    pub(crate) fn field_above(&self, widget: u32) -> Option<(u32, Dict)> {
        let mut top = widget;
        let mut above = self.file.object(widget).dict().cloned()?;
        for _ in 0..DEEPEST {
            let Object::Ref(parent, _) = above.raw("Parent") else { break };
            if above.has("T") {
                break;
            }
            top = *parent;
            above = self.file.object(top).dict().cloned()?;
        }
        Some((top, above))
    }

    /// The places of a field, without fields below it that have a name of their own.
    pub(crate) fn places_of(&self, field: u32, dict: &Dict) -> Vec<u32> {
        let kids = self.file.get(dict, "Kids");
        let kids = kids.array().unwrap_or_default().iter().filter_map(|k| if let Object::Ref(n, _) = k { Some(*n) } else { None });
        let all: Vec<u32> = kids.filter(|n| self.file.object(*n).dict().is_some_and(|k| !k.has("T"))).collect();
        if all.is_empty() { vec![field] } else { all }
    }

    /// The pages that show any of these widgets, by number.
    pub(crate) fn pages_showing(&self, widgets: &[u32]) -> Vec<(u32, Dict)> {
        let shows = |page: &&Page| {
            let list = self.file.get(&page.dict, "Annots");
            list.array().unwrap_or_default().iter().any(|a| matches!(a, Object::Ref(n, _) if widgets.contains(n)))
        };
        self.file.pages.iter().filter(shows).filter_map(|page| Some((page.num?, (*page.dict).clone()))).collect()
    }

    pub(crate) fn widget_turn(&self, widget: &Dict) -> i64 {
        let about = self.file.get(widget, "MK");
        about.dict().and_then(|m| self.file.get(m, "R").int()).unwrap_or(0).rem_euclid(360)
    }

    /// This document with what fields say drawn on a page, if the file leaves that to the viewer.
    pub(crate) fn completed(&self, index: usize) -> Option<Arc<Document>> {
        if let Some(known) = self.completed.read().unwrap().get(&index) {
            return known.clone();
        }
        let new = self.complete(index).map(Arc::new);
        self.completed.write().unwrap().insert(index, new.clone());
        new
    }

    fn complete(&self, index: usize) -> Option<Document> {
        let page = self.file.pages.get(index)?;
        let num = page.num?;
        let mut list = self.file.get(&page.dict, "Annots").array()?.to_vec();
        let mut changes = BTreeMap::new();
        for (id, entry) in list.iter_mut().enumerate() {
            let Some(mut widget) = self.file.resolve(entry).dict().cloned() else { continue };
            let Some(field) = self.form_field(page, id, &widget) else { continue };
            match &field.input {
                Input::Check { on, .. } => {
                    let state = self.on_state(&widget).unwrap_or_else(|| "Yes".into());
                    // One that is off can be blank on purpose, if the file says anything about its looks.
                    if self.shows_state(&widget, &state) || !on && widget.has("AP") {
                        continue;
                    }
                    widget.0.insert("AS".into(), Object::Name(if *on { state.clone() } else { "Off".into() }));
                    self.tick_appearance(&mut widget, &state, &mut changes);
                }
                input => {
                    let appearance = self.file.get(&widget, "AP");
                    if appearance.dict().is_some_and(|a| self.file.get(a, "N").stream().is_some()) {
                        continue;
                    }
                    let picked = if let Input::Choice { chosen, .. } = input { &chosen[..] } else { &[] };
                    self.text_appearance(&mut widget, &field.text, picked, &mut changes);
                }
            }
            let new = self.file.fresh_number();
            changes.insert(new, Object::Dict(widget.into()));
            *entry = Object::Ref(new, 0);
        }
        if changes.is_empty() {
            return None;
        }
        let mut dict = (*page.dict).clone();
        dict.0.insert("Annots".into(), Object::Array(list.into()));
        changes.insert(num, Object::Dict(dict.into()));
        let new = self.with(changes);
        // It is complete, so it does not look again.
        new.completed.write().unwrap().insert(index, None);
        Some(new)
    }

    /// The size of a widget before turning, and what turns it into place.
    pub(crate) fn widget_box(&self, widget: &Dict) -> (f32, f32, Object) {
        let rect: Vec<f32> = self.file.numbers(widget.raw("Rect")).iter().map(|v| *v as f32).collect();
        let [a, b, c, d] = rect[..] else { return (0.0, 0.0, Object::Null) };
        let (w, h) = ((c - a).abs(), (d - b).abs());
        match self.widget_turn(widget) {
            90 => (h, w, numbers([0.0, 1.0, -1.0, 0.0, w, 0.0])),
            180 => (w, h, numbers([-1.0, 0.0, 0.0, -1.0, w, h])),
            270 => (h, w, numbers([0.0, -1.0, 1.0, 0.0, 0.0, h])),
            _ => (w, h, numbers([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])),
        }
    }

    fn widget_color(&self, widget: &Dict, key: &str, stroke: bool) -> Option<String> {
        let about = self.file.get(widget, "MK");
        let color = self.file.numbers(about.dict()?.raw(key));
        let operator = match (color.len(), stroke) {
            (1, false) => "g",
            (3, false) => "rg",
            (4, false) => "k",
            (1, true) => "G",
            (3, true) => "RG",
            (4, true) => "K",
            _ => return None,
        };
        Some(color.iter().map(|v| format!("{v:.3} ")).collect::<String>() + operator)
    }

    pub(crate) fn border_width(&self, widget: &Dict) -> f32 {
        if self.widget_color(widget, "BC", true).is_none() {
            return 0.0;
        }
        let style = self.file.get(widget, "BS");
        let width = style.dict().and_then(|s| self.file.get(s, "W").num());
        let width = width.or(self.file.numbers(widget.raw("Border")).get(2).copied()).unwrap_or(1.0) as f32;
        width.clamp(0.0, 20.0)
    }

    /// The background and border of a widget.
    pub(crate) fn widget_frame(&self, widget: &Dict, w: f32, h: f32) -> String {
        let mut out = String::new();
        if let Some(color) = self.widget_color(widget, "BG", false) {
            let _ = writeln!(out, "q {color} 0 0 {w:.3} {h:.3} re f Q");
        }
        let width = self.border_width(widget);
        if let Some(color) = self.widget_color(widget, "BC", true).filter(|_| width > 0.0) {
            let style = self.file.get(widget, "BS");
            let line = style.dict().and_then(|s| self.file.get(s, "S").name().map(str::to_string));
            let half = width / 2.0;
            let shape = match line.as_deref() {
                Some("U") => format!("0 {half:.3} m {w:.3} {half:.3} l"),
                Some("D") => format!("[3] 0 d {half:.3} {half:.3} {:.3} {:.3} re", w - width, h - width),
                _ => format!("{half:.3} {half:.3} {:.3} {:.3} re", w - width, h - width),
            };
            let _ = writeln!(out, "q {color} {width:.3} w {shape} S Q");
        }
        out
    }

    /// The same around a radio button, as a circle, unless the form wants another sign than a dot.
    fn round_frame(&self, widget: &Dict, w: f32, h: f32) -> String {
        let about = self.file.get(widget, "MK");
        let sign = about.dict().and_then(|m| self.file.get(m, "CA").str().map(<[u8]>::to_vec));
        if sign.is_some_and(|s| s != b"l") {
            return self.widget_frame(widget, w, h);
        }
        let circle = |r: f32| {
            let (x, y, c) = (w / 2.0, h / 2.0, r * 0.5523);
            let mut out = format!("{:.3} {y:.3} m ", x + r);
            for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
                // From the side to the top or bottom, or from there to the side.
                let (side, top) = ((x + sx * r, y), (x, y + sy * r));
                let (a, b) = ((x + sx * r, y + sy * c), (x + sx * c, y + sy * r));
                let (a, b, end) = if sx * sy > 0.0 { (a, b, top) } else { (b, a, side) };
                let _ = write!(out, "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c ", a.0, a.1, b.0, b.1, end.0, end.1);
            }
            out
        };
        let (radius, width) = (w.min(h) / 2.0, self.border_width(widget));
        let mut out = String::new();
        if let Some(color) = self.widget_color(widget, "BG", false) {
            let _ = writeln!(out, "q {color} {}h f Q", circle(radius));
        }
        if let Some(color) = self.widget_color(widget, "BC", true).filter(|_| width > 0.0) {
            let _ = writeln!(out, "q {color} {width:.3} w {}h S Q", circle((radius - width / 2.0).max(0.0)));
        }
        out
    }

    pub(crate) fn put_appearance(&self, widget: &mut Dict, content: String, resources: Dict, changes: &mut BTreeMap<u32, Object>) {
        let new = self.appearance(widget, content, resources, changes);
        widget.0.insert("AP".into(), Object::Dict(Arc::new(dict([("N", new)]))));
    }

    fn appearance(&self, widget: &Dict, content: String, resources: Dict, changes: &mut BTreeMap<u32, Object>) -> Object {
        let (w, h, matrix) = self.widget_box(widget);
        let form = dict([
            ("Type", name("XObject")),
            ("Subtype", name("Form")),
            ("BBox", numbers([0.0, 0.0, w, h])),
            ("Matrix", matrix),
            ("Resources", Object::Dict(resources.into())),
        ]);
        let num = self.file.fresh_number();
        changes.insert(num, compressed(form, content.as_bytes()));
        Object::Ref(num, 0)
    }

    /// For boxes that come without a picture of being ticked.
    pub(crate) fn tick_appearance(&self, widget: &mut Dict, state: &str, changes: &mut BTreeMap<u32, Object>) {
        let (w, h, _) = self.widget_box(widget);
        let radio = self.inherited(widget, "Ff").int().unwrap_or(0) & RADIO != 0;
        let [r, g, b] = fraction(self.text_style(&widget_style(self, widget)).0);
        let side = w.min(h);
        let (x, y) = ((w - side) / 2.0, (h - side) / 2.0);
        let frame = if radio { self.round_frame(widget, w, h) } else { self.widget_frame(widget, w, h) };
        let at = |u: f32, v: f32| format!("{:.3} {:.3}", x + u * side, y + v * side);
        let mark = if radio {
            format!("q {r:.3} {g:.3} {b:.3} RG {:.3} w 1 J {} m {} l S Q", side * 0.5, at(0.5, 0.5), at(0.5, 0.5001))
        } else {
            format!("q {r:.3} {g:.3} {b:.3} RG {:.3} w 1 J 1 j {} m {} l {} l S Q", side * 0.12, at(0.22, 0.5), at(0.42, 0.28), at(0.78, 0.74))
        };
        let on = self.appearance(widget, frame.clone() + &mark, Dict::default(), changes);
        let off = self.appearance(widget, frame, Dict::default(), changes);
        let states = Object::Dict(Arc::new(dict([(state, on), ("Off", off)])));
        widget.0.insert("AP".into(), Object::Dict(Arc::new(dict([("N", states)]))));
    }

    /// How a field looks with this text, while it is being typed with the cursor before the byte `cursor`.
    /// It looks the same once it is filled in, unless the form wants it formatted. `scroll` is from the last time.
    pub fn typed(&self, index: usize, id: usize, text: &str, cursor: usize, scroll: (f32, f32)) -> Option<Typed> {
        let page = self.file.pages.get(index)?;
        let mut list = self.file.get(&page.dict, "Annots").array()?.to_vec();
        let mut widget = self.file.resolve(list.get(id)?).dict()?.clone();
        let rect = displayed(page, &self.file.numbers(widget.raw("Rect")))?;
        let (w, h, _) = self.widget_box(&widget);
        let angle = (page.rotate as i64 - self.widget_turn(&widget)).rem_euclid(360) as f32;
        let shape = Shape { size: (w, h), angle, ..Shape::new(rect) };

        let mut changes = BTreeMap::new();
        let mut typing = Typing { cursor, scroll, rows: vec![] };
        self.draw_text(&mut widget, text, &[], Some(&mut typing), &mut changes);
        let color = self.form_style(&widget).color;
        let new = self.file.fresh_number();
        changes.insert(new, Object::Dict(widget.into()));
        list[id] = Object::Ref(new, 0);
        let mut dict = (*page.dict).clone();
        dict.0.insert("Annots".into(), Object::Array(list.into()));
        changes.insert(page.num?, Object::Dict(dict.into()));
        Some(Typed { document: self.with(changes), shape, color, rows: typing.rows, scroll: typing.scroll })
    }

    pub(crate) fn text_appearance(&self, widget: &mut Dict, text: &str, picked: &[usize], changes: &mut BTreeMap<u32, Object>) {
        self.draw_text(widget, text, picked, None, changes);
    }

    fn draw_text(&self, widget: &mut Dict, text: &str, picked: &[usize], mut typing: Option<&mut Typing>, changes: &mut BTreeMap<u32, Object>) {
        let (w, h, _) = self.widget_box(widget);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let flags = self.inherited(widget, "Ff").int().unwrap_or(0);
        let kind = field_type(self, widget);
        let is_text = kind.as_deref() == Some("Tx");
        let formatted = if is_text && typing.is_none() { self.formatted(widget, text) } else { text.into() };
        let text = formatted.as_str();
        let list = kind.as_deref() == Some("Ch") && flags & COMBO == 0;
        let multiline = is_text && flags & MULTILINE != 0;
        let max = self.inherited(widget, "MaxLen").int().filter(|m| *m > 0 && *m < 1000);
        let comb = max.filter(|_| is_text && flags & COMB != 0 && flags & (MULTILINE | PASSWORD) == 0);
        let border = self.border_width(widget);
        let mut style = self.form_style(widget);
        if self.inherited(widget, "Q").is_null() && is_right_to_left(text) {
            style.align = 1.0;
        }
        let hidden = "*".repeat(text.chars().count());
        let typed = text;
        let text = if is_text && flags & PASSWORD != 0 { &hidden } else { text };

        let margin = border + 2.0;
        let room = (w - 2.0 * margin).max(1.0);
        let wrap = |size: f32, width: f32| lay_out(self, &style.font, text, size, width);
        let long = |line: &[Run]| line.iter().map(Run::width).sum::<f32>();
        if style.size <= 0.0 {
            // As large as fits.
            style.size = if multiline {
                let fits = |s: &f32| wrap(*s, room).len() as f32 * s * LINE <= h - 2.0 * margin;
                (8..=24).rev().map(|s| s as f32 / 2.0).find(fits).unwrap_or(4.0)
            } else if list {
                12.0
            } else {
                let size = ((h - 2.0 * border) * 0.7).clamp(4.0, 144.0);
                let used = wrap(size, f32::MAX).first().map_or(0.0, |l| long(l));
                // Digits are a little more than half as wide as high.
                let size = comb.map_or(size, |cells| size.min(w / cells as f32 * 1.6).max(4.0));
                if used > room && comb.is_none() { (size * room / used).max(4.0) } else { size }
            };
        }
        let size = style.size;

        let mut out = self.widget_frame(widget, w, h);
        let _ = writeln!(out, "/Tx BMC q {border:.3} {border:.3} {:.3} {:.3} re W n", (w - 2.0 * border).max(0.0), (h - 2.0 * border).max(0.0));
        let [r, g, b] = fraction(style.color);
        let mut lines: Vec<(Vec<Run>, f32, f32)> = vec![];
        if let Some(cells) = comb {
            let cell = w / cells as f32;
            let count = text.chars().count() as f32;
            let first = ((cells as f32 - count) * style.align).floor();
            if let Some(color) = self.widget_color(widget, "BC", true).filter(|_| border > 0.0) {
                let _ = write!(out, "q {color} {border:.3} w ");
                for i in 1..cells {
                    let _ = write!(out, "{0:.3} 0 m {0:.3} {h:.3} l ", i as f32 * cell);
                }
                out.push_str("S Q\n");
            }
            if let Some(typing) = &mut typing {
                let ends = typed.char_indices().map(|c| c.0).chain([typed.len()]);
                let places = ends.enumerate().map(|(i, at)| (at, (first + i as f32) * cell)).collect();
                // From the same line as below.
                typing.rows = vec![TypedRow { top: (h + size) / 2.0 - size * 1.15, height: size * LINE, places }];
                typing.scroll = (0.0, 0.0);
            }
            for (i, c) in text.chars().enumerate() {
                let line = lay_out(self, &style.font, &c.to_string(), size, f32::MAX).remove(0);
                let x = (first + i as f32 + 0.5) * cell - long(&line) / 2.0;
                lines.push((line, x, (h - size) / 2.0 + size * 0.22));
            }
        } else if list {
            let options = self.choices(widget);
            let visible = ((h - 2.0 * border) / (size * LINE)).floor().clamp(1.0, 1e4) as usize;
            let first = self.inherited(widget, "TI").int().unwrap_or(0).clamp(0, options.len() as i64) as usize;
            // What is chosen is in sight.
            let first = match picked.first() {
                Some(p) if *p < first || *p >= first + visible => p.saturating_sub(visible / 2),
                _ => first,
            };
            for (row, (i, (_, option))) in options.iter().enumerate().skip(first).take(visible + 1).enumerate() {
                let top = h - border - row as f32 * size * LINE;
                if picked.contains(&i) {
                    let _ = writeln!(out, "0.6 0.75 0.85 rg {border:.3} {:.3} {:.3} {:.3} re f", top - size * LINE, w - 2.0 * border, size * LINE);
                }
                let line = lay_out(self, &style.font, option, size, f32::MAX).remove(0);
                lines.push((line, margin, top - size * 0.95));
            }
            widget.0.insert("TI".into(), Object::Int(first as i64));
        } else if multiline {
            for (i, line) in wrap(size, room).into_iter().enumerate() {
                let x = margin + (room - long(&line)).max(0.0) * style.align;
                lines.push((line, x, h - margin - size * (LINE * i as f32 + 0.93)));
            }
        } else {
            let line = wrap(size, f32::MAX).into_iter().next().unwrap_or_default();
            let x = margin + (room - long(&line)).max(0.0) * style.align;
            // The middle of capital letters is in the middle of the box.
            lines.push((line, x, (h - size * 0.72) / 2.0));
        }
        if let Some(typing) = typing.filter(|_| comb.is_none() && !list) {
            let rows = self.plain_rows(&style.font, text, size, if multiline { room } else { f32::MAX }, room, style.align);
            let top = if multiline { margin } else { (h + size * 0.72) / 2.0 - size * 0.93 };
            // From the places among asterisks to those in what they stand for.
            let ends: Vec<usize> = typed.char_indices().map(|c| c.0).chain([typed.len()]).collect();
            let real = |at: usize| if text.len() == typed.len() { at } else { ends.get(at).copied().unwrap_or(typed.len()) };
            let row = |(i, r): (usize, TextRow)| TypedRow {
                top: i as f32 * size * LINE,
                height: size * LINE,
                places: r.places.into_iter().map(|(at, x)| (real(at), x)).collect(),
            };
            typing.rows = rows.into_iter().enumerate().map(row).collect();
            let widest = typing.rows.iter().flat_map(|r| &r.places).map(|p| p.1).fold(0.0, f32::max);
            let high = typing.rows.len() as f32 * size * LINE;
            typing.follow((widest, high), (room, if multiline { h - 2.0 * margin } else { high }));
            let (dx, dy) = typing.scroll;
            for row in &mut typing.rows {
                row.top += top - dy;
                row.places.iter_mut().for_each(|p| p.1 += margin - dx);
            }
            lines.iter_mut().for_each(|l| (l.1, l.2) = (l.1 - dx, l.2 + dy));
        }
        let _ = writeln!(out, "{r:.3} {g:.3} {b:.3} rg");
        for (line, mut x, base) in lines {
            for run in line {
                match &run {
                    Run::Text(bytes, _, _) => {
                        let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
                        let _ = writeln!(out, "BT /F {size:.3} Tf {x:.3} {base:.3} Td <{hex}> Tj ET");
                    }
                    Run::Outline(path, _, _) => draw_outline(&mut out, path, size / 1000.0, x, base),
                }
                x += run.width();
            }
        }
        out.push_str("Q EMC\n");
        let font = self.file.fresh_number();
        changes.insert(font, Object::Dict(style.font.into()));
        let fonts = Object::Dict(Arc::new(dict([("F", Object::Ref(font, 0))])));
        self.put_appearance(widget, out, dict([("Font", fonts)]), changes);
    }

    /// The font of a field is often cut down to what was there before, so a standard one like it is used.
    pub(crate) fn form_style(&self, widget: &Dict) -> Style {
        let look = widget_style(self, widget);
        let text = self.file.get(&look, "DA");
        let text = String::from_utf8_lossy(text.str().unwrap_or_default()).into_owned();
        let words: Vec<&str> = text.split_whitespace().collect();
        let at = words.iter().rposition(|w| *w == "Tf").filter(|at| *at >= 2);
        let size = at.and_then(|at| words[at - 1].parse::<f32>().ok()).filter(|s| s.is_finite()).unwrap_or(0.0);
        let key = at.map_or("Helv", |at| words[at - 2].trim_start_matches('/'));
        let font = self.form().dict().and_then(|form| {
            let resources = self.file.get(form, "DR");
            let fonts = self.file.get(resources.dict()?, "Font");
            let font = self.file.get(fonts.dict()?, key);
            Some(self.file.get(font.dict()?, "BaseFont").name()?.to_string())
        });
        let font = font.unwrap_or_else(|| key.to_string()).to_lowercase();
        // A name like ABCDEF+Arial is of a font that was cut down.
        let font = font.split_once('+').filter(|(tag, _)| tag.len() == 6).map_or(&*font, |(_, name)| name);
        let has = |all: &[&str]| all.iter().any(|w| font.contains(w));
        let bold = has(&["bold", "black", "heavy"]) || matches!(font, "hebo" | "hebi" | "tibo" | "tibi" | "cobo" | "cobi");
        let courier = has(&["courier", "mono", "consol"]) || matches!(font, "cour" | "coob" | "cobo" | "cobi");
        let times = has(&["times", "georgia", "garamond"]) || matches!(font, "tiro" | "tiit" | "tibo" | "tibi");
        let base = match (courier, times || has(&["serif"]) && !has(&["sans"])) {
            (true, _) => if bold { "Courier-Bold" } else { "Courier" },
            (_, true) => if bold { "Times-Bold" } else { "Times-Roman" },
            _ => if bold { "Helvetica-Bold" } else { "Helvetica" },
        };
        let align = match self.inherited(widget, "Q").int() {
            Some(1) => 0.5,
            Some(2) => 1.0,
            _ => 0.0,
        };
        let font = dict([
            ("Type", name("Font")),
            ("Subtype", name("Type1")),
            ("BaseFont", name(base)),
            ("Encoding", name("WinAnsiEncoding")),
        ]);
        Style { font, size: size.clamp(0.0, 1000.0), color: self.text_style(&look).0, align }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Document {
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[5 0 R 6 0 R 9 0 R 10 0 R 11 0 R]/DA(/Helv 0 Tf 0 0 1 rg)/XFA(old)>>>> endobj\n\
            2 0 obj <</Type/Pages/Count 2/Kids[3 0 R 4 0 R]>> endobj\n\
            3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[5 0 R 7 0 R 8 0 R 9 0 R 10 0 R 11 0 R]>> endobj\n\
            4 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[12 0 R]>> endobj\n\
            5 0 obj <</FT/Tx/T(name)/Kids[7 0 R 12 0 R]/V(old)/MaxLen 8>> endobj\n\
            6 0 obj <</FT/Btn/Ff 49152/T(pick)/Kids[8 0 R 9 0 R]/V/A>> endobj\n\
            7 0 obj <</Type/Annot/Subtype/Widget/Parent 5 0 R/Rect[10 150 110 170]>> endobj\n\
            8 0 obj <</Type/Annot/Subtype/Widget/Parent 6 0 R/Rect[10 100 30 120]/AS/A/AP<</N<</A 20 0 R/Off 20 0 R>>>>>> endobj\n\
            9 0 obj <</Type/Annot/Subtype/Widget/Parent 6 0 R/Rect[40 100 60 120]/AS/Off/AP<</N<</B 20 0 R>>>>>> endobj\n\
            10 0 obj <</Type/Annot/Subtype/Widget/FT/Ch/Ff 131072/T(land)/Rect[10 60 110 80]/Opt[[(nl)(Netherlands)][(be)(Belgium)]]/V(nl)>> endobj\n\
            11 0 obj <</Type/Annot/Subtype/Widget/FT/Btn/T(ok)/Rect[10 20 30 40]>> endobj\n\
            12 0 obj <</Type/Annot/Subtype/Widget/Parent 5 0 R/Rect[10 150 110 170]>> endobj\n\
            20 0 obj <</Type/XObject/Subtype/Form/BBox[0 0 20 20]/Length 0>> stream\n\nendstream endobj\n\
            trailer <</Root 1 0 R/Size 21>>";
        Document::open(file.as_bytes().to_vec()).unwrap()
    }

    fn find(document: &Document, page: usize, y: f32) -> Vec<FormField> {
        document.form_fields(page).into_iter().filter(|f| f.rect[1] == y).collect()
    }

    fn dark(document: &Document, page: usize, rect: [f32; 4]) -> usize {
        let image = document.render(page, 1.0).unwrap();
        let inside = |i: usize| {
            let (x, y) = ((i % image.width as usize) as f32, (i / image.width as usize) as f32);
            x >= rect[0] && x < rect[2] && y >= rect[1] && y < rect[3]
        };
        image.rgba.chunks_exact(4).enumerate().filter(|(i, p)| p[0] < 150 && inside(*i)).count()
    }

    #[test]
    fn fills_text_everywhere() {
        let form = form();
        let field = find(&form, 0, 30.0).remove(0);
        assert_eq!((field.text.as_str(), field.read_only), ("old", false));
        let filled = form.fill(0, field.id, Fill::Text("Hello Zo\u{eb} and more")).unwrap();
        for document in [&filled, &Document::open(filled.save()).unwrap()] {
            for page in 0..2 {
                assert_eq!(find(document, page, 30.0)[0].text, "Hello Zo");
                assert!(dark(document, page, field.rect) > 30);
            }
            assert!(!document.form().dict().unwrap().has("XFA"));
        }
        assert!(!filled.same_page(&form, 0) && !filled.same_page(&form, 1));
        assert_eq!(find(&form, 0, 30.0)[0].text, "old");
    }

    /// Fields of a fixed size: a plain one, one with a cell for each character, one of several lines, a password, and one
    /// that lies on its side and is written on the right.
    fn sized() -> Document {
        let field = |num: usize, rest: &str| format!("{num} 0 obj <</Type/Annot/Subtype/Widget/FT/Tx/T(f{num})/DA(/Cour 10 Tf 0 g){rest}>> endobj\n");
        let fields = [
            field(5, "/Rect[10 170 110 190]"),
            field(6, "/Rect[10 140 110 160]/Ff 16777216/MaxLen 8"),
            field(7, "/Rect[10 80 110 130]/Ff 4096"),
            field(8, "/Rect[10 50 110 70]/Ff 8192"),
            field(9, "/Rect[150 50 170 150]/MK<</R 90>>/Q 2"),
        ];
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[5 0 R 6 0 R 7 0 R 8 0 R 9 0 R]>>>> endobj\n\
            2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
            3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[5 0 R 6 0 R 7 0 R 8 0 R 9 0 R]>> endobj\n{}\
            trailer <</Root 1 0 R/Size 10>>",
            fields.concat()
        );
        Document::open(file.into_bytes()).unwrap()
    }

    /// What is typed looks the same as once it is filled in, and the cursor is where the text ends.
    #[test]
    fn typing_looks_like_filled_in() {
        let form = sized();
        let picture = |d: &Document| d.render(0, 2.0).unwrap().rgba;
        let empty = picture(&form);
        let fields = form.form_fields(0);
        assert_eq!(fields.len(), 5);
        for field in fields {
            for text in ["Ab 1", "\u{e9}\u{142}x", ""] {
                let filled = form.fill_in(0, field.id, Fill::Text(text), false).unwrap();
                let typed = form.typed(0, field.id, text, text.len(), (0.0, 0.0)).unwrap();
                assert!(picture(&typed.document) == picture(&filled), "{text:?} in field {}", field.id);
                assert_eq!(picture(&filled) == empty, text.is_empty());
                let places = &typed.rows.last().unwrap().places;
                assert_eq!(places.last().unwrap().0, text.len());
                assert!(places.windows(2).all(|p| p[0].1 < p[1].1 && text.is_char_boundary(p[0].0)));
                let (w, h) = typed.shape.size;
                assert!(typed.rows.iter().all(|r| r.top > -2.0 && r.top + r.height < h + 2.0) && places.iter().all(|p| p.1 >= 0.0 && p.1 <= w));
                assert_eq!((w, typed.shape.angle), (100.0, if field.id == 4 { 270.0 } else { 0.0 }));
            }
        }
    }

    #[test]
    fn long_text_follows_the_cursor() {
        let form = sized();
        let text = "word ".repeat(80);
        for (id, down) in [(0, false), (2, true)] {
            let end = form.typed(0, id, &text, text.len(), (0.0, 0.0)).unwrap();
            assert_eq!((end.scroll.0 > 0.0, end.scroll.1 > 0.0), (!down, down));
            let row = end.rows.last().unwrap();
            let last = row.places.last().unwrap().1;
            assert!(last > 0.0 && last <= end.shape.size.0 && row.top > 0.0 && row.top + row.height <= end.shape.size.1, "{row:?}");
            let start = form.typed(0, id, &text, 0, end.scroll).unwrap();
            assert_eq!(start.scroll, (0.0, 0.0));
        }
    }

    #[test]
    fn copes_with_unusual_fields() {
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[4 0 R 5 0 R 6 0 R]/DA(/Helv 12 Tf 0 g)>>>> endobj\n\
            2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
            3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[4 0 R 5 0 R 6 0 R 7 0 R\
            <</Type/Annot/Subtype/Widget/FT/Tx/T(own)/Rect[10 10 110 30]>>]>> endobj\n\
            4 0 obj <</Type/Annot/Subtype/Widget/FT/Tx/T(a)/V(There)/F 68/Rect[10 170 110 190]>> endobj\n\
            5 0 obj <</Type/Annot/Subtype/Widget/FT/Tx/T(a)/V(There)/Rect[10 140 110 160]>> endobj\n\
            6 0 obj <</Type/Annot/Subtype/Widget/FT/Ch/T(c)/Ff 131072/Rect[10 80 110 100]/Opt[[(1)(2)][(2)(1)][(2)(x)]]/V(2)>> endobj\n\
            7 0 obj <</Type/Annot/Subtype/Widget/FT/Btn/T(b)/AS/Yes/Rect[10 40 30 60]/AP<</N<</Yes null/Off null>>>>>> endobj\n\
            trailer <</Root 1 0 R/Size 8>>";
        let form = Document::open(file.as_bytes().to_vec()).unwrap();
        let fields = form.form_fields(0);
        // What has no picture of its own is drawn anyway.
        assert!(dark(&form, 0, fields[0].rect) > 30 && dark(&form, 0, fields[3].rect) > 10);
        assert_eq!((fields[2].text.as_str(), fields[0].read_only), ("1", false));
        let last = form.fill(0, 2, Fill::Choose(&[2])).unwrap();
        assert_eq!(last.form_fields(0)[2].text, "x");
        // Both with the same name change.
        let filled = form.fill(0, 0, Fill::Text("both")).unwrap();
        assert!(filled.form_fields(0)[..2].iter().all(|f| f.text == "both"));
        let filled = Document::open(form.fill(0, 4, Fill::Text("direct")).unwrap().save()).unwrap();
        assert_eq!(filled.form_fields(0)[4].text, "direct");
    }

    #[test]
    fn ticks_and_chooses() {
        let form = form();
        let on = |d: &Document| -> Vec<bool> {
            find(d, 0, 80.0).iter().map(|f| matches!(f.input, Input::Check { on: true, radio: true })).collect()
        };
        assert_eq!(on(&form), [true, false]);
        let radios = find(&form, 0, 80.0);
        let other = form.fill(0, radios[1].id, Fill::On(true)).unwrap();
        assert_eq!(on(&Document::open(other.save()).unwrap()), [false, true]);
        assert!(other.fill(0, radios[1].id, Fill::On(false)).is_err());

        // One without any picture of its own gets a tick.
        let check = find(&form, 0, 160.0).remove(0);
        let ticked = form.fill(0, check.id, Fill::On(true)).unwrap();
        assert!(dark(&form, 0, check.rect) == 0 && dark(&ticked, 0, check.rect) > 10);
        let cleared = ticked.fill(0, check.id, Fill::On(false)).unwrap();
        assert_eq!(dark(&cleared, 0, check.rect), 0);
        assert!(matches!(find(&cleared, 0, 160.0)[0].input, Input::Check { on: false, .. }));

        let land = find(&form, 0, 120.0).remove(0);
        assert_eq!(land.text, "Netherlands");
        let chosen = Document::open(form.fill(0, land.id, Fill::Choose(&[1])).unwrap().save()).unwrap();
        assert_eq!(find(&chosen, 0, 120.0)[0].text, "Belgium");
        assert!(dark(&chosen, 0, land.rect) > 30);
    }
}
