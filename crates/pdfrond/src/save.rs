//! Writing documents. Changes go after the original bytes, which stay as they are, so that nothing we do not understand is
//! lost and signatures stay valid. Damaged files and unlocked copies are written anew instead.
use crate::crypt::Crypt;
use crate::document::{File, Lock};
use crate::object::{Dict, Object, Stream};
use crate::parser::{Parser, is_delim};
use md5::{Digest, Md5};
use sha2::Sha256;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// Stands for the number of an object that the file did not have as such.
const LOCKS: u32 = u32::MAX;
const ABOUT: u32 = u32::MAX - 1;

/// What a file written anew consists of.
struct InUse {
    trailer: Dict,
    /// New numbers by old ones, from 1.
    numbers: HashMap<u32, u32>,
    /// With their old numbers, in the order of the new ones.
    order: Vec<(u32, Object)>,
}

/// How to write what is inside one object.
#[derive(Clone, Copy, Default)]
struct Style<'a> {
    /// Encrypts for the object with this number and generation.
    crypt: Option<(&'a Crypt, u32, u16)>,
    /// New object numbers. References to others become null.
    numbers: Option<&'a HashMap<u32, u32>>,
}

pub(crate) fn write_name(out: &mut Vec<u8>, name: &str) {
    out.push(b'/');
    for byte in name.chars().map(|c| c as u32 as u8) {
        if byte <= b' ' || byte > b'~' || byte == b'#' || is_delim(byte) {
            out.extend(format!("#{byte:02X}").bytes());
        } else {
            out.push(byte);
        }
    }
}

fn write_string(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'(');
    for byte in text {
        match byte {
            b'(' | b')' | b'\\' => out.extend([b'\\', *byte]),
            // Readers turn a plain carriage return into a line feed.
            b'\r' => out.extend(b"\\r"),
            _ => out.push(*byte),
        }
    }
    out.push(b')');
}

fn write_dict(out: &mut Vec<u8>, dict: &Dict, style: Style) {
    out.extend(b"<<");
    for (key, value) in &dict.0 {
        write_name(out, key);
        out.push(b' ');
        if let (Object::Str(signature), "Contents", true) = (value, &**key, dict.has("ByteRange")) {
            // Certificate signatures are never encrypted, and other programs expect them like this.
            out.push(b'<');
            signature.iter().for_each(|b| out.extend(format!("{b:02X}").bytes()));
            out.push(b'>');
            continue;
        }
        write_value(out, value, style);
    }
    out.extend(b">>");
}

fn write_value(out: &mut Vec<u8>, value: &Object, style: Style) {
    match value {
        Object::Bool(b) => out.extend(b.to_string().bytes()),
        Object::Int(i) => out.extend(i.to_string().bytes()),
        // Written without an exponent, which PDF does not have.
        Object::Real(r) if r.is_finite() => out.extend(r.to_string().bytes()),
        Object::Real(_) => out.push(b'0'),
        Object::Str(s) => match style.crypt {
            Some((crypt, num, generation)) => write_string(out, &crypt.encrypt_string(num, generation, s)),
            None => write_string(out, s),
        },
        Object::Name(n) => write_name(out, n),
        Object::Array(a) => {
            out.push(b'[');
            for (i, o) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                write_value(out, o, style);
            }
            out.push(b']');
        }
        Object::Dict(d) => write_dict(out, d, style),
        Object::Ref(num, generation) => match style.numbers.map(|n| n.get(num)) {
            None => out.extend(format!("{num} {generation} R").bytes()),
            Some(Some(num)) => out.extend(format!("{num} 0 R").bytes()),
            Some(None) => out.extend(b"null"),
        },
        // Streams are always objects of their own.
        Object::Null | Object::Stream(_) => out.extend(b"null"),
    }
}

/// A value as it is in the content of a page.
pub(crate) fn write_plain(out: &mut Vec<u8>, value: &Object) {
    write_value(out, value, Style::default());
}

/// Runs of consecutive numbers.
fn runs<T>(entries: &BTreeMap<u32, T>) -> Vec<Vec<(u32, &T)>> {
    let mut runs: Vec<Vec<(u32, &T)>> = vec![];
    for (num, entry) in entries {
        match runs.last_mut() {
            Some(run) if run.last().is_some_and(|(last, _)| last + 1 == *num) => run.push((*num, entry)),
            _ => runs.push(vec![(*num, entry)]),
        }
    }
    runs
}

/// Object numbers with their offset and generation.
type Offsets = BTreeMap<u32, (usize, u16)>;

fn write_table(out: &mut Vec<u8>, offsets: &Offsets) {
    out.extend(b"xref\n");
    for run in runs(offsets) {
        out.extend(format!("{} {}\n", run[0].0, run.len()).bytes());
        for (num, (offset, generation)) in run {
            let kind = if num == 0 { 'f' } else { 'n' };
            out.extend(format!("{offset:010} {generation:05} {kind} \n").bytes());
        }
    }
}

/// The filters of a stream without `Crypt`, which means nothing in a file that is not encrypted.
pub(crate) fn without_crypt(file: &File, dict: &mut Dict) {
    let filters = file.get(dict, "Filter");
    let is_crypt = |o: &Object| file.resolve(o).name() == Some("Crypt");
    let Some(list) = filters.array() else {
        if is_crypt(&filters) {
            dict.0.remove("Filter");
            dict.0.remove("DecodeParms");
        }
        return;
    };
    let keep: Vec<bool> = list.iter().map(|o| !is_crypt(o)).collect();
    if keep.iter().all(|k| *k) {
        return;
    }
    let kept = |list: &[Object]| -> Object {
        let kept = list.iter().enumerate().filter(|(i, _)| keep.get(*i).copied().unwrap_or(true));
        Object::Array(kept.map(|(_, o)| o.clone()).collect::<Vec<_>>().into())
    };
    let params = file.get(dict, "DecodeParms").array().map(kept);
    dict.0.insert("Filter".into(), kept(list));
    if let Some(params) = params {
        dict.0.insert("DecodeParms".into(), params);
    }
}

impl File {
    fn write_object(&self, out: &mut Vec<u8>, num: u32, generation: u16, object: &Object, style: Style) {
        out.extend(format!("{num} {generation} obj\n").bytes());
        if let Object::Stream(stream) = object {
            let mut dict = stream.dict.clone();
            let bytes = self.bytes(stream);
            // Otherwise it would name a way to encrypt that is gone, or none.
            if matches!(self.lock, Lock::New(_)) || self.crypt.is_some() && style.crypt.is_none() {
                without_crypt(self, &mut dict);
            }
            let encrypted = match style.crypt {
                Some((crypt, num, generation)) => crypt.encrypt_stream(num, generation, &dict, bytes),
                None => None,
            };
            let bytes = encrypted.as_deref().unwrap_or(bytes);
            dict.0.insert("Length".into(), Object::Int(bytes.len() as i64));
            write_dict(out, &dict, style);
            out.extend(b"\nstream\n");
            out.extend(bytes);
            out.extend(b"\nendstream");
        } else {
            write_value(out, object, style);
        }
        out.extend(b"\nendobj\n");
    }

    /// The document with its changes, locked with the same password as before, or the new one if there is one.
    pub fn save(&self) -> Vec<u8> {
        if self.anew || !matches!(self.lock, Lock::AsBefore) {
            // Nothing may stay of the file as it was: what was redacted, or what the old password opens.
            return self.save_anew();
        }
        if self.changes.is_empty() {
            return self.data.to_vec();
        }
        match self.start().filter(|_| self.is_sound() || self.is_signed() && !self.rebuilt) {
            Some(start) => self.append(start),
            None => self.save_anew(),
        }
    }

    /// The same without anything that is no longer in use, which otherwise stays in the file where it was.
    pub fn save_anew(&self) -> Vec<u8> {
        self.write_anew(self.locked())
    }

    /// What encrypts the file when it is written anew, and the dictionary that describes it.
    fn locked(&self) -> Option<(&Crypt, &Dict)> {
        match &self.lock {
            Lock::AsBefore => self.crypt.as_deref().map(|c| (c, &self.locks)),
            Lock::Open => None,
            Lock::New(new) => Some((&new.0, &new.1)),
        }
    }

    /// The document with its changes, without a password.
    pub fn unlocked(&self) -> Vec<u8> {
        if self.crypt.is_none() && !matches!(self.lock, Lock::New(_)) { self.save() } else { self.write_anew(None) }
    }

    /// The trailer for a new version of the file: without what belongs to the cross references, and with a new identifier.
    fn new_trailer(&self, written: &[u8]) -> Dict {
        const KEEP_OUT: [&str; 12] =
            ["Prev", "XRefStm", "Size", "W", "Index", "Type", "Filter", "DecodeParms", "Length", "DL", "F", "FFilter"];
        let mut trailer = self.trailer.clone();
        trailer.0.retain(|k, _| !KEEP_OUT.contains(&&**k));
        let new = Object::Str(Md5::digest(written).to_vec().into());
        let first = match trailer.raw("ID") {
            Object::Array(a) => a.first().filter(|o| o.str().is_some()).cloned(),
            // The key depends on it, even on there being none.
            _ if self.crypt.is_some() && matches!(self.lock, Lock::AsBefore) => None,
            Object::Null => Some(new.clone()),
            _ => None,
        };
        if let Some(first) = first {
            trailer.0.insert("ID".into(), Object::Array(vec![first, new].into()));
        }
        trailer
    }

    fn append(&self, start: usize) -> Vec<u8> {
        let mut out = self.data.to_vec();
        if !out.ends_with(b"\n") {
            out.push(b'\n');
        }
        let mut offsets = Offsets::new();
        let used = self.used_changes();
        for (num, object) in self.changes.iter().filter(|(num, _)| used.contains(num)) {
            let generation = self.generation(*num);
            offsets.insert(*num, (out.len(), generation));
            let crypt = self.crypt.as_deref().map(|c| (c, *num, generation));
            self.write_object(&mut out, *num, generation, object, Style { crypt, numbers: None });
        }
        let mut trailer = self.new_trailer(&out);
        trailer.0.insert("Prev".into(), Object::Int(start as i64));
        let size = self.next_number();
        let at = out.len();
        // The new section has to be of the same kind as the old one.
        if Parser::new(&self.data, start).eat(b"xref") {
            trailer.0.insert("Size".into(), Object::Int(size as i64));
            write_table(&mut out, &offsets);
            out.extend(b"trailer\n");
            write_dict(&mut out, &trailer, Style::default());
        } else {
            offsets.insert(size, (at, 0));
            let (mut index, mut rows) = (vec![], vec![]);
            for run in runs(&offsets) {
                index.extend([Object::Int(run[0].0 as i64), Object::Int(run.len() as i64)]);
                for (_, (offset, generation)) in run {
                    rows.push(1);
                    rows.extend((*offset as u64).to_be_bytes());
                    rows.extend(generation.to_be_bytes());
                }
            }
            let entries = [
                ("Type", Object::Name("XRef".into())),
                ("Size", Object::Int(size as i64 + 1)),
                ("Index", Object::Array(index.into())),
                ("W", Object::Array(vec![Object::Int(1), Object::Int(8), Object::Int(2)].into())),
            ];
            trailer.0.extend(entries.map(|(k, v)| (k.into(), v)));
            let stream = Stream { dict: trailer, data: crate::object::Data::Owned(rows.into()) };
            self.write_plain(&mut out, size, stream);
        }
        out.extend(format!("\nstartxref\n{at}\n%%EOF\n").bytes());
        out
    }

    /// The changed objects without the new ones that nothing refers to any more, such as a picture that was removed again.
    fn used_changes(&self) -> HashSet<u32> {
        let old = |num: &u32| self.is_in_file(*num);
        let mut found: HashMap<u32, u32> = HashMap::new();
        let mut queue = VecDeque::new();
        self.collect_dict(&self.trailer, &mut found, &mut queue);
        let mut queue: Vec<u32> = queue.into_iter().map(|(num, _)| num).filter(|num| self.changes.contains_key(num)).collect();
        queue.extend(self.changes.keys().filter(|num| old(num)));
        let mut used: HashSet<u32> = queue.iter().copied().collect();
        while let Some(num) = queue.pop() {
            let (mut found, mut more) = (HashMap::new(), VecDeque::new());
            match &self.changes[&num] {
                Object::Stream(s) => self.collect_dict(&s.dict, &mut found, &mut more),
                object => self.collect(object, &mut found, &mut more),
            }
            for num in found.into_keys() {
                if self.changes.contains_key(&num) && used.insert(num) {
                    queue.push(num);
                }
            }
        }
        used
    }

    /// Writes a stream that is never encrypted.
    fn write_plain(&self, out: &mut Vec<u8>, num: u32, stream: Stream) {
        self.write_object(out, num, 0, &Object::Stream(stream.into()), Style::default());
    }

    /// Every object that is still in use.
    fn in_use(&self, lock: Option<(&Crypt, &Dict)>) -> InUse {
        let mut trailer = self.trailer.clone();
        trailer.0.retain(|k, _| matches!(&**k, "Root" | "Info" | "ID"));
        let mut numbers = HashMap::new();
        let mut queue = VecDeque::new();
        let mut order = vec![];
        if let Some((_, locks)) = lock {
            // Readers need what is in it before they can decrypt anything, so it refers to nothing.
            numbers.insert(LOCKS, 1);
            order.push((LOCKS, Object::Dict(locks.clone().into())));
            trailer.0.insert("Encrypt".into(), Object::Ref(LOCKS, 0));
            // What is in the trailer itself is never encrypted.
            if let about @ Object::Dict(_) = trailer.raw("Info").clone() {
                numbers.insert(ABOUT, 2);
                queue.push_back((ABOUT, about));
                trailer.0.insert("Info".into(), Object::Ref(ABOUT, 0));
            }
        }
        self.collect_dict(&trailer, &mut numbers, &mut queue);
        while let Some((num, object)) = queue.pop_front() {
            match &object {
                Object::Stream(s) => {
                    let mut dict = s.dict.clone();
                    dict.0.remove("Length");
                    self.collect_dict(&dict, &mut numbers, &mut queue);
                }
                o => self.collect(o, &mut numbers, &mut queue),
            }
            order.push((num, object));
        }
        InUse { trailer, numbers, order }
    }

    /// The first two lines, for a version of the format that is at least this one.
    fn header(&self, least: &[u8], crypt: Option<&Crypt>) -> Vec<u8> {
        // The second line tells other programs that the file is not text.
        let version = self.data.get(5..8).filter(|v| v[0].is_ascii_digit() && v[1] == b'.' && v[2].is_ascii_digit());
        let mut version = version.unwrap_or(b"1.7").max(least);
        if matches!(self.lock, Lock::New(_)) && crypt.is_some() {
            // The way it is encrypted now is part of version 2.
            version = version.max(b"2.0");
        }
        [b"%PDF-", version, b"\n%\xE2\xE3\xCF\xD3\n"].concat()
    }

    /// Writes every object that is still in use, numbered from 1.
    fn write_anew(&self, lock: Option<(&Crypt, &Dict)>) -> Vec<u8> {
        let crypt = lock.map(|l| l.0);
        let InUse { mut trailer, numbers, order } = self.in_use(lock);
        let mut out = self.header(b"1.0", crypt);
        let mut offsets = Offsets::from([(0, (0, 65535))]);
        for (old, object) in &order {
            let num = numbers[old];
            offsets.insert(num, (out.len(), 0));
            let crypt = crypt.filter(|_| *old != LOCKS).map(|c| (c, num, 0));
            self.write_object(&mut out, num, 0, object, Style { crypt, numbers: Some(&numbers) });
        }
        let id = self.new_trailer(&out).raw("ID").clone();
        if !id.is_null() {
            trailer.0.insert("ID".into(), id);
        }
        trailer.0.insert("Size".into(), Object::Int(order.len() as i64 + 1));
        let at = out.len();
        write_table(&mut out, &offsets);
        out.extend(b"trailer\n");
        write_dict(&mut out, &trailer, Style { crypt: None, numbers: Some(&numbers) });
        out.extend(format!("\nstartxref\n{at}\n%%EOF\n").bytes());
        out
    }

    /// The objects that are in use, with their numbers.
    pub(crate) fn objects(&self) -> Vec<(u32, Object)> {
        self.in_use(None).order
    }

    /// The same as `save_anew` in fewer bytes: equal pictures and fonts are there once, and small objects are packed together.
    pub(crate) fn save_small(&self) -> Vec<u8> {
        /// How many objects are packed together, as a reader has to unpack all of them for one.
        const TOGETHER: usize = 200;
        let lock = self.locked();
        let crypt = lock.map(|l| l.0);
        let InUse { mut trailer, order, .. } = self.in_use(lock);
        let same = self.equal_parts(&order);
        let mut numbers: HashMap<u32, u32> = HashMap::new();
        for (num, _) in order.iter().filter(|(num, _)| !same.contains_key(num)) {
            numbers.insert(*num, numbers.len() as u32 + 1);
        }
        for (num, first) in &same {
            numbers.insert(*num, numbers[first]);
        }
        let mut next = numbers.len() as u32 - same.len() as u32 + 1;

        let mut out = self.header(b"1.5", crypt);
        // The kind of each entry, and two numbers that depend on it.
        let mut entries: BTreeMap<u32, [u64; 3]> = BTreeMap::from([(0, [0, 0, 65535])]);
        let root = if let Object::Ref(num, _) = trailer.raw("Root") { Some(*num) } else { None };
        let (mut loose, mut packed) = (vec![], vec![]);
        for (num, object) in order.iter().filter(|(num, _)| !same.contains_key(num)) {
            // Streams can not be packed, and these two are what readers look for first.
            let alone = matches!(object, Object::Stream(_)) || *num == LOCKS || Some(*num) == root;
            if alone { loose.push((*num, object)) } else { packed.push((*num, object)) }
        }
        for (old, object) in loose {
            let num = numbers[&old];
            entries.insert(num, [1, out.len() as u64, 0]);
            let crypt = crypt.filter(|_| old != LOCKS).map(|c| (c, num, 0));
            self.write_object(&mut out, num, 0, object, Style { crypt, numbers: Some(&numbers) });
        }
        for some in packed.chunks(TOGETHER) {
            let (mut places, mut body) = (vec![], vec![]);
            for (i, (old, object)) in some.iter().enumerate() {
                entries.insert(numbers[old], [2, next as u64, i as u64]);
                places.extend(format!("{} {} ", numbers[old], body.len()).bytes());
                // They are encrypted together.
                write_value(&mut body, object, Style { crypt: None, numbers: Some(&numbers) });
                body.push(b'\n');
            }
            let entry = |key: &str, value| (key.into(), value);
            let dict = Dict([
                entry("Type", Object::Name("ObjStm".into())),
                entry("N", Object::Int(some.len() as i64)),
                entry("First", Object::Int(places.len() as i64)),
            ].into());
            places.extend(body);
            entries.insert(next, [1, out.len() as u64, 0]);
            let crypt = crypt.map(|c| (c, next, 0));
            let stream = crate::annotate::compressed(dict, &places);
            self.write_object(&mut out, next, 0, &stream, Style { crypt, numbers: None });
            next += 1;
        }

        let id = self.new_trailer(&out).raw("ID").clone();
        if !id.is_null() {
            trailer.0.insert("ID".into(), id);
        }
        let at = out.len();
        entries.insert(next, [1, at as u64, 0]);
        // As few bytes as the numbers need. Most differ little from those in the row above.
        let bytes = |i: usize| (8 - entries.values().map(|e| e[i]).max().unwrap_or(0).leading_zeros() as usize / 8).max(1);
        let widths = [1, bytes(1), bytes(2)];
        let width: usize = widths.iter().sum();
        let mut before = vec![0; width];
        let mut rows = vec![];
        for entry in entries.values() {
            let row: Vec<u8> = entry.iter().zip(widths).flat_map(|(v, w)| v.to_be_bytes()[8 - w..].to_vec()).collect();
            rows.push(2);
            rows.extend(row.iter().zip(&before).map(|(a, b)| a.wrapping_sub(*b)));
            before = row;
        }
        let params = Dict([("Predictor".into(), Object::Int(12)), ("Columns".into(), Object::Int(width as i64))].into());
        trailer.0.extend([
            ("Type".into(), Object::Name("XRef".into())),
            ("Size".into(), Object::Int(next as i64 + 1)),
            ("W".into(), Object::Array(widths.map(|w| Object::Int(w as i64)).to_vec().into())),
            ("DecodeParms".into(), Object::Dict(params.into())),
        ]);
        let stream = crate::annotate::compressed(trailer, &rows);
        self.write_object(&mut out, next, 0, &stream, Style { crypt: None, numbers: Some(&numbers) });
        out.extend(format!("startxref\n{at}\n%%EOF\n").bytes());
        out
    }

    /// Pictures, fonts and colour spaces that are the same as an earlier one, with the number of that. Other things can be
    /// equal by chance, such as two empty pages, and have to stay apart, as changing one of them must not change the other.
    pub(crate) fn equal_parts(&self, order: &[(u32, Object)]) -> HashMap<u32, u32> {
        const FONT: [&str; 13] = [
            "FontFile", "FontFile2", "FontFile3", "FontDescriptor", "DescendantFonts", "ToUnicode", "CIDToGIDMap", "CIDSet", "Encoding",
            "Widths", "W", "W2", "CharSet",
        ];
        const SPACES: [&str; 7] = ["ICCBased", "Indexed", "Separation", "DeviceN", "CalRGB", "CalGray", "Lab"];
        let mut parts: HashSet<u32> = HashSet::new();
        let add = |o: &Object, parts: &mut HashSet<u32>| {
            if let Object::Ref(num, _) = o {
                parts.insert(*num);
            }
        };
        for (num, object) in order {
            match object {
                Object::Stream(s) if s.dict.raw("Subtype").name() == Some("Image") => {
                    parts.insert(*num);
                    let space = s.dict.raw("ColorSpace");
                    add(space, &mut parts);
                    space.array().unwrap_or_default().iter().for_each(|o| add(o, &mut parts));
                }
                Object::Dict(d) if matches!(d.raw("Type").name(), Some("Font" | "FontDescriptor")) => {
                    parts.insert(*num);
                    FONT.iter().for_each(|key| add(d.raw(key), &mut parts));
                }
                Object::Array(a) if a.first().and_then(Object::name).is_some_and(|n| SPACES.contains(&n)) => {
                    parts.insert(*num);
                    a.iter().for_each(|o| add(o, &mut parts));
                }
                _ => {}
            }
        }
        // By what they contain, with references to what they refer to in the end. Finding some equal can make others equal.
        let mut same: HashMap<u32, u32> = HashMap::new();
        let mut numbers: HashMap<u32, u32> = order.iter().map(|(num, _)| (*num, *num)).collect();
        let mut contents: HashMap<u32, [u8; 32]> = HashMap::new();
        loop {
            let mut seen: HashMap<[u8; 32], u32> = HashMap::new();
            let before = same.len();
            for (num, object) in order.iter().filter(|(num, _)| parts.contains(num)) {
                if same.contains_key(num) {
                    continue;
                }
                let mut text = vec![];
                let style = Style { crypt: None, numbers: Some(&numbers) };
                if let Object::Stream(s) = object {
                    let mut dict = s.dict.clone();
                    dict.0.remove("Length");
                    write_dict(&mut text, &dict, style);
                    text.extend(&*contents.entry(*num).or_insert_with(|| Sha256::digest(self.bytes(s)).into()));
                } else {
                    write_value(&mut text, object, style);
                }
                match seen.entry(Sha256::digest(&text).into()) {
                    Entry::Occupied(first) => {
                        same.insert(*num, *first.get());
                    }
                    Entry::Vacant(place) => {
                        place.insert(*num);
                    }
                }
            }
            // The first of some equal ones can turn out to be equal to an even earlier one.
            let firsts: Vec<(u32, u32)> = same.iter().map(|(num, first)| (*num, same.get(first).copied().unwrap_or(*first))).collect();
            same.extend(firsts.iter().copied());
            numbers.extend(firsts);
            if same.len() == before {
                return same;
            }
        }
    }

    /// Numbers the objects that a value refers to, and queues those not seen before.
    fn collect(&self, value: &Object, numbers: &mut HashMap<u32, u32>, queue: &mut VecDeque<(u32, Object)>) {
        match value {
            Object::Ref(num, _) if !numbers.contains_key(num) => {
                let object = self.object(*num);
                if !object.is_null() {
                    numbers.insert(*num, numbers.len() as u32 + 1);
                    queue.push_back((*num, object));
                }
            }
            Object::Array(a) => a.iter().for_each(|o| self.collect(o, numbers, queue)),
            Object::Dict(d) => self.collect_dict(d, numbers, queue),
            _ => {}
        }
    }

    fn collect_dict(&self, dict: &Dict, numbers: &mut HashMap<u32, u32>, queue: &mut VecDeque<(u32, Object)>) {
        dict.0.values().for_each(|o| self.collect(o, numbers, queue));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_survive_writing() {
        let source = b"<</A#20#28b (a\\(\\)\\\\\\r\\n\\000z)/N [1 -2.5 0.00001 true null 7 0 R]/D <</E <00ff>>>>>";
        let object = Parser::new(source, 0).object();
        let mut out = vec![];
        write_value(&mut out, &object, Style::default());
        let again = Parser::new(&out, 0).object();
        assert_eq!(format!("{object:?}"), format!("{again:?}"));
        assert!(format!("{again:?}").contains("Ref(7, 0)"));
    }

    /// A file of one page without usable cross references.
    fn damaged(middle: &str) -> File {
        let page = |name: &str| format!("3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 9 9]/{name} true>> endobj\n");
        let start = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Kids[3 0 R]/Count 1>> endobj\n";
        let text = format!("{start}{}{middle}trailer <</Root 1 0 R>>\n", page("Outer"));
        File::open(text.into_bytes(), crate::crypt::Secret::Password("".into())).unwrap()
    }

    #[test]
    fn repairs_keep_the_newest_objects() {
        // A newer version of the page inside an object stream.
        let page = "3 0 <</Type/Page/Parent 2 0 R/MediaBox[0 0 9 9]/New true>>";
        let stream = format!("5 0 obj <</Type/ObjStm/N 1/First 4/Length {}>> stream\n{page}\nendstream endobj\n", page.len());
        assert!(damaged(&stream).pages[0].dict.has("New"));
        // An attached document with objects and a trailer of its own.
        let inner = "3 0 obj <</Type/Page/Inner true>> endobj trailer <</Root 9 0 R>>";
        let stream = format!("5 0 obj <</Length {}>> stream\n{inner}\nendstream endobj\n", inner.len());
        assert!(damaged(&stream).pages[0].dict.has("Outer"));
    }

    #[test]
    fn deep_nesting_does_not_spill() {
        let source = format!("[{}(]){} /Next]", "[".repeat(900), "]".repeat(900));
        let object = Parser::new(source.as_bytes(), 0).object();
        let list = object.array().unwrap();
        assert_eq!((list.len(), list[1].name()), (2, Some("Next")));
    }
}
