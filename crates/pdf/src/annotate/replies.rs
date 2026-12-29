//! What several people say about a document: comments with their answers, and whether they are done.
//!
//! An answer is an annotation of its own that refers to what it answers (/IRT). So is a state, such as "Completed", and so are
//! the other parts of a group (/RT /Group), such as the line through a word that a comment wants to replace.
use super::*;
use std::collections::HashMap;

/// Hidden, as they show with their comment instead. Printed, and neither scaled nor turned. Acrobat writes the same.
const FLAGS: i64 = 0b1_1110;
/// How many answers can follow on each other. A broken file could have a circle of them.
const DEEPEST: usize = 1000;

/// Something on a page that somebody wrote or marked, with all that belongs to it.
#[derive(Clone, PartialEq, Debug)]
pub struct Comment {
    /// The number of the annotation, as in `Annotation`.
    pub id: usize,
    pub kind: Kind,
    pub rect: [f32; 4],
    /// The lines of text that it marks, if it does.
    pub parts: Vec<[f32; 4]>,
    pub color: Rgb,
    pub text: String,
    pub author: String,
    /// When it was written, in seconds since 1970.
    pub date: Option<i64>,
    /// In the order they were written.
    pub answers: Vec<Answer>,
    /// The newest one, if anybody set one.
    pub state: Option<State>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Answer {
    /// Its place among the annotations of the page.
    pub id: usize,
    pub text: String,
    pub author: String,
    pub date: Option<i64>,
    /// The file asks not to change it.
    pub fixed: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct State {
    /// Its place among the annotations of the page.
    pub id: usize,
    pub status: Status,
    pub author: String,
    pub date: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// Set back to nothing.
    Open,
    Accepted,
    Rejected,
    Cancelled,
    Completed,
    /// The tick that Acrobat has beside a comment.
    Marked,
    Unmarked,
}

impl Status {
    const ALL: [(Status, &str); 7] = [
        (Status::Open, "None"),
        (Status::Accepted, "Accepted"),
        (Status::Rejected, "Rejected"),
        (Status::Cancelled, "Cancelled"),
        (Status::Completed, "Completed"),
        (Status::Marked, "Marked"),
        (Status::Unmarked, "Unmarked"),
    ];

    /// The name in the file.
    fn name(self) -> &'static str {
        Status::ALL.iter().find(|s| s.0 == self).map_or("None", |s| s.1)
    }

    fn is_tick(self) -> bool {
        matches!(self, Status::Marked | Status::Unmarked)
    }

    /// Whether nothing is left to do. What was accepted may still have to be changed.
    pub fn is_done(self) -> bool {
        matches!(self, Status::Completed | Status::Marked | Status::Rejected | Status::Cancelled)
    }
}

impl Comment {
    pub fn is_done(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.status.is_done())
    }
}

/// Who writes something, and when, as `D:20261229120000+01'00'`.
#[derive(Clone, Copy)]
pub struct Byline<'a> {
    pub author: &'a str,
    pub date: &'a str,
}

/// A date in a file as seconds since 1970. All that is missing at its end is the first there is.
pub fn read_date(text: &str) -> Option<i64> {
    let text = text.trim();
    let text = text.strip_prefix("D:").unwrap_or(text);
    let digits = text.bytes().take_while(u8::is_ascii_digit).count().min(14);
    let part = |at: usize, long: usize, least: i64| match text.get(at..at + long).filter(|_| at + long <= digits) {
        Some(part) => part.parse().ok(),
        None => Some(least),
    };
    if digits < 4 {
        return None;
    }
    let (year, month, day) = (part(0, 4, 0)?, part(4, 2, 1)?, part(6, 2, 1)?);
    let (hour, minute, second) = (part(8, 2, 0)?, part(10, 2, 0)?, part(12, 2, 0)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 24 || minute > 60 || second > 60 {
        return None;
    }
    // The zone, such as +01'00', in which some leave out the marks.
    let zone = &text[digits..];
    let sign = match zone.chars().next() {
        Some('+') => 1,
        Some('-') => -1,
        _ => 0,
    };
    let zone: Vec<i64> = zone.bytes().filter(u8::is_ascii_digit).map(|b| (b - b'0') as i64).collect();
    let zone = match zone[..] {
        [a, b, c, d, ..] => (a * 10 + b) * 60 + c * 10 + d,
        [a, b, ..] => (a * 10 + b) * 60,
        _ => 0,
    };
    // Days since 1970, counting years from March so that the odd day is at their end.
    let from_march = (month + 9) % 12;
    let years = year - (month <= 2) as i64;
    let days = 365 * years + years.div_euclid(4) - years.div_euclid(100) + years.div_euclid(400) + (153 * from_march + 2) / 5 + day - 1 - 719_468;
    Some(((days * 24 + hour) * 60 + minute - sign * zone) * 60 + second)
}

/// The text of formatted text, which is a kind of HTML.
fn plain(rich: &str) -> String {
    let mut out = String::new();
    let mut rest = rich;
    while let Some(c) = rest.chars().next() {
        if c == '<' {
            let Some(end) = rest.find('>') else { break };
            let tag = &rest[1..end];
            let name: String = tag.chars().take_while(|c| *c == '/' || c.is_ascii_alphanumeric()).collect();
            if matches!(&*name.to_ascii_lowercase(), "/p" | "/div" | "/li" | "br" | "br/") {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push('\n');
            }
            rest = &rest[end + 1..];
            continue;
        }
        if c == '&'
            && let Some(end) = rest.find(';').filter(|e| *e < 12)
        {
            let name = &rest[1..end];
            let code = name.strip_prefix('#').and_then(|n| match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => n.parse().ok(),
            });
            let known = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => code.and_then(char::from_u32),
            };
            if let Some(known) = known {
                out.push(if known == '\r' { '\n' } else { known });
                rest = &rest[end + 1..];
                continue;
            }
        }
        // Line breaks between the tags mean nothing.
        if !matches!(c, ' ' | '\n' | '\r' | '\t') {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with([' ', '\n']) {
            out.push(' ');
        }
        rest = &rest[c.len_utf8()..];
    }
    out.trim().to_string()
}

/// The one that something belongs to in the end, given what each refers to.
fn owner(above: &[Option<usize>], id: usize) -> Option<usize> {
    let mut now = above[id]?;
    for _ in 0..DEEPEST {
        match above[now] {
            Some(next) => now = next,
            None => return Some(now),
        }
    }
    None
}

fn is_state(a: &Dict) -> bool {
    a.has("State") || a.has("StateModel")
}

fn number(object: &Object) -> Option<u32> {
    if let Object::Ref(num, _) = object { Some(*num) } else { None }
}

impl Document {
    fn words(&self, object: &Object) -> String {
        let text = match self.file.resolve(object) {
            Object::Str(text) => decode_text(&text),
            Object::Stream(s) => decode_text(&self.file.decode(&s)),
            _ => String::new(),
        };
        text.replace("\r\n", "\n").replace('\r', "\n")
    }

    /// What an annotation says. Some programs only write it with its formatting, or in the pop-up.
    pub(super) fn said(&self, a: &Dict) -> String {
        let text = self.words(a.raw("Contents"));
        if !text.trim().is_empty() {
            return text;
        }
        let rich = plain(&self.words(a.raw("RC")));
        if !rich.is_empty() || a.has("Contents") {
            return rich;
        }
        self.file.get(a, "Popup").dict().map(|p| self.words(p.raw("Contents"))).unwrap_or_default()
    }

    /// Whether an annotation belongs to another one, which is still there.
    pub(super) fn is_answer(&self, a: &Dict) -> bool {
        a.has("IRT") && self.file.get(a, "IRT").dict().is_some()
    }

    fn is_grouped(&self, a: &Dict) -> bool {
        self.file.get(a, "RT").name() == Some("Group")
    }

    /// For each annotation of a page, the one that it refers to, if that is on the page as well.
    fn above(&self, list: &[Object]) -> Vec<Option<usize>> {
        let answers: Vec<Option<u32>> = list.iter().map(|a| number(self.file.resolve(a).dict()?.raw("IRT"))).collect();
        if answers.iter().all(Option::is_none) {
            return vec![None; list.len()];
        }
        let places: HashMap<u32, usize> = list.iter().enumerate().filter_map(|(i, a)| Some((number(a)?, i))).collect();
        answers.into_iter().map(|num| places.get(&num?).copied()).collect()
    }

    /// The comments on a page from top to bottom, with their answers: also marks that say nothing, but other things that were
    /// added only if there are words to them.
    pub fn comments(&self, page: usize) -> Vec<Comment> {
        let Ok(at) = self.page(page) else { return vec![] };
        let list = self.file.get(&at.dict, "Annots");
        let list = list.array().unwrap_or_default();
        let mut all: Vec<Comment> = vec![];
        let shown = self.annotations(page);
        if shown.is_empty() {
            return all;
        }
        let above = self.above(list);
        let mut others: HashMap<usize, Vec<usize>> = HashMap::new();
        for id in 0..list.len() {
            if let Some(owner) = owner(&above, id) {
                others.entry(owner).or_default().push(id);
            }
        }
        // A state can also be that of an answer, or follow on the one before.
        let is_of = |mut id: usize, comment: usize| loop {
            match above[id] {
                Some(next) if next == comment => return true,
                Some(next) if self.file.resolve(&list[next]).dict().is_some_and(is_state) => id = next,
                _ => return false,
            }
        };
        for a in shown {
            let object = self.file.resolve(&list[a.id]);
            let Some(own) = object.dict() else { continue };
            let read = |key: &str, d: &Dict| read_date(&self.words(d.raw(key)));
            let written = |d: &Dict| read("CreationDate", d).or_else(|| read("M", d));
            let mut parts = a.parts.clone();
            let (mut answers, mut states): (Vec<Answer>, Vec<State>) = (vec![], vec![]);
            for id in others.remove(&a.id).unwrap_or_default() {
                let object = self.file.resolve(&list[id]);
                let Some(d) = object.dict() else { continue };
                let author = self.words(d.raw("T"));
                if self.is_grouped(d) {
                    // The words that a comment is about can be marked by another part of its group.
                    let quads = self.file.numbers(d.raw("QuadPoints"));
                    parts.extend(quads.chunks_exact(8).filter_map(|q| {
                        let points = q.chunks_exact(2).map(|p| (p[0] as f32, p[1] as f32));
                        displayed(at, &bounds(points).map(|v| v as f64))
                    }));
                } else if is_state(d) {
                    if !is_of(id, a.id) {
                        continue;
                    }
                    let status = self.words(d.raw("State"));
                    let Some(status) = Status::ALL.iter().find(|s| s.1 == status).map(|s| s.0) else { continue };
                    states.push(State { id, status, author, date: read("M", d).or_else(|| read("CreationDate", d)) });
                } else {
                    let text = self.said(d).trim_end().to_string();
                    let fixed = self.file.get(d, "F").int().unwrap_or(0) & 0b10_1100_0000 != 0;
                    if !text.trim().is_empty() {
                        answers.push(Answer { id, text, author, date: written(d), fixed });
                    }
                }
            }
            let has_words = !answers.is_empty() || a.kind != Kind::Text && !a.text.trim().is_empty();
            if !has_words && !matches!(a.kind, Kind::Comment | Kind::Mark(_)) && parts.is_empty() {
                continue;
            }
            // Those from the same second stay as they are in the file.
            answers.sort_by_key(|a| a.date);
            let state = states.into_iter().max_by_key(|s| (s.date, s.id));
            let date = written(own);
            all.push(Comment { id: a.id, kind: a.kind, rect: a.rect, parts, color: a.color, text: a.text, author: a.author, date, answers, state });
        }
        all.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]).then(a.rect[0].total_cmp(&b.rect[0])));
        all
    }

    /// A version in which something says when it changed, and if its words are new, also who wrote them.
    pub fn sign_annotation(&self, page: usize, id: usize, by: Byline, is_new: bool) -> Result<Document, Error> {
        let mut edit = Edit::new(self, page)?;
        let mut a = edit.existing(id)?;
        if is_new && self.words(a.raw("T")).trim().is_empty() && !by.author.is_empty() {
            a.0.insert("T".into(), string(by.author));
        }
        if is_new && !a.has("CreationDate") {
            a.0.insert("CreationDate".into(), string(by.date));
        }
        a.0.insert("M".into(), string(by.date));
        edit.put(Some(id), a);
        Ok(edit.done())
    }

    /// A version with one more answer to something on a page, and its place among the annotations there.
    pub fn answer(&self, page: usize, id: usize, text: &str, by: Byline) -> Result<(Document, usize), Error> {
        let mut edit = Edit::new(self, page)?;
        let mut new = edit.reply(id, by)?;
        new.0.insert("Contents".into(), string(text));
        let id = edit.put(None, new);
        Ok((edit.done(), id))
    }

    /// A version in which an answer says something else.
    pub fn change_answer(&self, page: usize, id: usize, text: &str, by: Byline) -> Result<Document, Error> {
        let mut edit = Edit::new(self, page)?;
        let mut a = edit.existing(id)?;
        if self.file.get(&a, "F").int().unwrap_or(0) & 0b10_1100_0000 != 0 {
            return Err(Error("the file does not allow it".into()));
        }
        a.0.insert("Contents".into(), string(text));
        // The same with formatting, which would win over the new text.
        a.0.remove("RC");
        a.0.insert("M".into(), string(by.date));
        edit.put(Some(id), a);
        Ok(edit.done())
    }

    /// A version without an answer to a comment, and the place that the comment has then. What was answered to the answer stays,
    /// as answers to what it answered itself.
    pub fn remove_answer(&self, page: usize, id: usize, comment: usize) -> Result<(Document, usize), Error> {
        let mut edit = Edit::new(self, page)?;
        let gone = edit.existing(id)?;
        let missing = || Error("it is not there any more".into());
        let own = edit.annotations.get(comment).and_then(number).ok_or_else(missing)?;
        let num = number(&edit.annotations[id]);
        for i in 0..edit.annotations.len() {
            let Ok(mut other) = edit.existing(i) else { continue };
            if i != id && num.is_some() && number(other.raw("IRT")) == num && !is_state(&other) {
                other.0.insert("IRT".into(), gone.raw("IRT").clone());
                edit.put(Some(i), other);
            }
        }
        let new = edit.done().remove_annotation(page, id)?;
        let place = Edit::new(&new, page)?.annotations.iter().position(|a| number(a) == Some(own)).ok_or_else(missing)?;
        Ok((new, place))
    }

    /// A version in which a comment is done, or is not any more.
    pub fn set_done(&self, page: usize, id: usize, done: bool, by: Byline) -> Result<Document, Error> {
        let now = self.comments(page).into_iter().find(|c| c.id == id).and_then(|c| c.state);
        let mut edit = Edit::new(self, page)?;
        // In the way that was used for it before.
        let status = match (now.as_ref().is_some_and(|s| s.status.is_tick()), done) {
            (true, true) => Status::Marked,
            (true, false) => Status::Unmarked,
            (false, true) => Status::Completed,
            (false, false) => Status::Open,
        };
        // Changing one's mind does not need a second one.
        let own = now.filter(|s| s.author == by.author).map(|s| s.id);
        let mut state = match own {
            Some(own) => edit.existing(own)?,
            None => edit.reply(id, by)?,
        };
        let says = if by.author.is_empty() { status.name().to_string() } else { format!("{} set by {}", status.name(), by.author) };
        for (key, value) in [
            ("StateModel", if status.is_tick() { "Marked" } else { "Review" }),
            ("State", status.name()),
            ("Contents", &says),
            ("M", by.date),
        ] {
            state.0.insert(key.into(), string(value));
        }
        state.0.remove("RC");
        edit.put(own, state);
        Ok(edit.done())
    }
}

impl Edit<'_> {
    fn existing(&self, id: usize) -> Result<Dict, Error> {
        let object = self.annotations.get(id).map(|a| self.document.file.resolve(a)).unwrap_or_default();
        object.dict().cloned().ok_or(Error("it is not there any more".into()))
    }

    /// The start of an annotation that belongs to another one.
    fn reply(&mut self, to: usize, by: Byline) -> Result<Dict, Error> {
        let own = self.existing(to)?;
        if number(&self.annotations[to]).is_none() {
            // It is written right into the page, where nothing can refer to it.
            self.annotations[to] = self.add(Object::Dict(own.clone().into()));
        }
        let mut new = self.base("Text", [0; 3]);
        new.0.extend([
            ("F".into(), Object::Int(FLAGS)),
            ("Name".into(), name("Comment")),
            ("Rect".into(), own.raw("Rect").clone()),
            ("IRT".into(), self.annotations[to].clone()),
            ("RT".into(), name("R")),
            ("CreationDate".into(), string(by.date)),
            ("M".into(), string(by.date)),
        ]);
        match own.raw("C") {
            Object::Null => new.0.remove("C"),
            color => new.0.insert("C".into(), color.clone()),
        };
        if !by.author.is_empty() {
            new.0.insert("T".into(), string(by.author));
        }
        Ok(new)
    }

    /// Moves an annotation, by a distance on the page.
    pub(super) fn shift(&self, a: &mut Dict, by: [f32; 2]) {
        let file = &self.document.file;
        let shift = |v: &Object| numbers(file.numbers(v).iter().enumerate().map(|(i, v)| *v as f32 + by[i % 2]));
        for key in ["Rect", "QuadPoints", "L", "Vertices", "CL"] {
            if a.has(key) {
                let moved = shift(a.raw(key));
                a.0.insert(key.into(), moved);
            }
        }
        if let Some(strokes) = file.get(a, "InkList").array() {
            a.0.insert("InkList".into(), Object::Array(Arc::new(strokes.iter().map(shift).collect())));
        }
    }

    /// Moves the other parts of its group along with it.
    pub(super) fn shift_group(&mut self, id: usize, by: [f32; 2]) {
        let above = self.document.above(&self.annotations);
        for i in 0..above.len() {
            if owner(&above, i) == Some(id)
                && let Ok(mut a) = self.existing(i)
                && self.document.is_grouped(&a)
            {
                self.shift(&mut a, by);
                self.put(Some(i), a);
            }
        }
    }

    /// Everything that belongs to an annotation, to go to another page with it.
    pub(super) fn followers(&self, id: usize) -> Vec<(Option<u32>, Dict)> {
        let above = self.document.above(&self.annotations);
        let own = (0..above.len()).filter(|i| owner(&above, *i) == Some(id));
        own.filter_map(|i| Some((number(&self.annotations[i]), self.existing(i).ok()?))).collect()
    }

    /// Puts them on this page. `old` is the number that what they belong to had, and `id` is where it is now.
    pub(super) fn put_followers(&mut self, followers: Vec<(Option<u32>, Dict)>, old: Option<u32>, id: usize) {
        let main = self.annotations[id].clone();
        let new: Vec<u32> = followers.iter().map(|_| self.document.file.fresh_number()).collect();
        let mut numbers: HashMap<u32, Object> = old.map(|old| (old, main.clone())).into_iter().collect();
        numbers.extend(followers.iter().zip(&new).filter_map(|((old, _), new)| Some(((*old)?, Object::Ref(*new, 0)))));
        for ((_, mut a), num) in followers.into_iter().zip(new) {
            let to = number(a.raw("IRT")).and_then(|n| numbers.get(&n)).unwrap_or(&main).clone();
            a.0.insert("IRT".into(), to);
            a.0.insert("P".into(), Object::Ref(self.num, self.document.file.generation(self.num)));
            // It was for the other page.
            a.0.remove("Popup");
            self.annotations.push(Object::Ref(num, 0));
            self.changes.push((num, Object::Dict(a.into())));
        }
    }
}

#[cfg(test)]
mod tests;
