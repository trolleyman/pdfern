//! File structure: cross references, object loading, repair, and the page tree.
use crate::Error;
use crate::crypt::{Crypt, PASSWORD};
use crate::filter;
use crate::object::{Data, Dict, Object, Stream};
use crate::parser::{Item, Parser, find, is_space};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, RwLock};

#[derive(Clone, Copy, Debug)]
enum Entry {
    Free,
    Offset(usize),
    /// Object stream number and index within it.
    Packed(u32, usize),
}

type Xref = HashMap<u32, Entry>;
/// The decoded bytes of an object stream, and the (number, offset) of each object in it.
type Unpacked = Arc<(Vec<u8>, Vec<(u32, usize)>)>;

#[derive(Clone)]
pub struct Page {
    /// Its object number, which links refer to.
    pub num: Option<u32>,
    pub dict: Arc<Dict>,
    pub resources: Object,
    /// The visible box, normalised: x0, y0, x1, y1.
    pub crop: [f64; 4],
    /// All of the page, also what is cut off.
    pub media: [f64; 4],
    /// 0, 90, 180 or 270 clockwise.
    pub rotate: u16,
}

/// How the file is to be locked when it is saved.
#[derive(Clone, Default)]
pub(crate) enum Lock {
    #[default]
    AsBefore,
    Open,
    /// With a new password, and the dictionary that describes it.
    New(Arc<(Crypt, Dict)>),
}

/// A file and the changes made to it. Changed versions share everything else, including the caches.
#[derive(Clone)]
pub struct File {
    pub(crate) data: Arc<Vec<u8>>,
    xref: Arc<RwLock<Xref>>,
    pub trailer: Dict,
    pub(crate) crypt: Option<Arc<Crypt>>,
    /// The encryption dictionary with everything in it, which is itself never encrypted.
    pub(crate) locks: Dict,
    pub(crate) lock: Lock,
    /// Something was redacted, so the old version must not stay in the file.
    pub(crate) anew: bool,
    /// The cross references were unusable, so the file can not be added to.
    pub(crate) rebuilt: bool,
    /// There was something in front of the file, which is left out.
    pub(crate) had_junk: bool,
    /// To open other versions of the same file.
    pub(crate) password: Arc<str>,
    /// New and changed objects by number, which replace those in the file.
    pub(crate) changes: BTreeMap<u32, Object>,
    /// Objects as they are in the file.
    cache: Arc<RwLock<HashMap<u32, Object>>>,
    unpacked: Arc<RwLock<HashMap<u32, Unpacked>>>,
    pub pages: Vec<Page>,
    /// The first number not given to a new object in any version.
    numbers: Arc<AtomicU32>,
    /// The layers that somebody chose to show or hide, for all versions.
    pub(crate) layers: crate::optional::Chosen,
    /// ICC profiles by object number, or `None` for those not worth applying.
    pub(crate) profiles: Arc<RwLock<HashMap<u32, Option<Arc<crate::color::Profile>>>>>,
}

const MAX_PAGES: usize = 200_000;

impl File {
    pub fn open(mut data: Vec<u8>, password: &str) -> Result<File, Error> {
        let mut had_junk = false;
        // Offsets count from the header, which some files put after junk.
        if let Some(start) = find(&data[..data.len().min(1024)], b"%PDF-", 0).filter(|s| *s > 0) {
            data.drain(..start);
            had_junk = true;
        }
        let mut file = File {
            data: data.into(),
            xref: Default::default(),
            trailer: Dict::default(),
            crypt: None,
            locks: Dict::default(),
            lock: Lock::AsBefore,
            anew: false,
            rebuilt: false,
            had_junk,
            password: password.into(),
            changes: BTreeMap::new(),
            cache: Default::default(),
            unpacked: Default::default(),
            pages: Vec::new(),
            numbers: Default::default(),
            layers: Default::default(),
            profiles: Default::default(),
        };
        let mut problem = None;
        if let Some((xref, trailer)) = file.read_xref() {
            *file.xref.write().unwrap() = xref;
            file.trailer = trailer;
            problem = file.load(password).err();
        }
        if file.pages.is_empty() && problem.is_none_or(|p| p != PASSWORD) {
            file.rebuilt = true;
            file.rebuild(password);
            file.load(password).map_err(|e| Error(e.into()))?;
        }
        if let Some(p) = problem
            && file.pages.is_empty()
        {
            return Err(Error(p.into()));
        }
        if file.pages.is_empty() {
            return Err(Error("no pages found".into()));
        }
        Ok(file)
    }

    fn load(&mut self, password: &str) -> Result<(), &'static str> {
        self.crypt = None;
        self.clear_caches();
        let encrypt = self.resolve(self.trailer.raw("Encrypt"));
        if let Some(dict) = encrypt.dict() {
            let resolved = Dict(dict.0.iter().map(|(k, v)| (k.clone(), self.resolve_deep(v, 4))).collect());
            let ids = self.resolve_deep(self.trailer.raw("ID"), 2);
            let id = ids.array().and_then(|a| a.first()).cloned().unwrap_or_default();
            // Elsewhere, its strings would be taken for encrypted ones.
            if ids.array().is_some() {
                self.trailer.0.insert("ID".into(), ids);
            }
            self.locks = resolved.clone();
            self.crypt = Some(Crypt::new(&resolved, id.str().unwrap_or_default(), password)?.into());
            self.clear_caches();
        }
        self.pages = self.read_pages();
        Ok(())
    }

    fn clear_caches(&self) {
        self.cache.write().unwrap().clear();
        self.unpacked.write().unwrap().clear();
    }

    fn resolve_deep(&self, o: &Object, depth: u32) -> Object {
        let o = self.resolve(o);
        match &o {
            Object::Dict(d) if depth > 0 => Object::Dict(
                Dict(d.0.iter().map(|(k, v)| (k.clone(), self.resolve_deep(v, depth - 1))).collect()).into(),
            ),
            Object::Array(a) if depth > 0 => {
                Object::Array(a.iter().map(|v| self.resolve_deep(v, depth - 1)).collect::<Vec<_>>().into())
            }
            _ => o,
        }
    }

    // Cross references

    /// Where the newest cross references are said to be.
    pub(crate) fn start(&self) -> Option<usize> {
        let tail = self.data.len().saturating_sub(2048);
        let at = self.data[tail..].windows(9).rposition(|w| w == b"startxref")? + tail + 9;
        Some(Parser::new(&self.data, at).uint()? as usize)
    }

    fn read_xref(&self) -> Option<(Xref, Dict)> {
        let mut next = self.start()?;
        let mut queue = Vec::new();
        let (mut xref, mut trailer, mut seen) = (Xref::new(), None, HashSet::new());
        loop {
            if seen.insert(next) {
                let mut section = Xref::new();
                let dict = self.read_section(next, &mut section)?;
                if let Some(offset) = dict.raw("XRefStm").int().and_then(|o| usize::try_from(o).ok())
                    && seen.insert(offset)
                {
                    // Objects that older readers should not see are free in the table and only used here.
                    let mut hidden = Xref::new();
                    self.read_section(offset, &mut hidden)?;
                    for (num, entry) in hidden {
                        if matches!(section.get(&num), None | Some(Entry::Free)) {
                            section.insert(num, entry);
                        }
                    }
                }
                for (num, entry) in section {
                    xref.entry(num).or_insert(entry);
                }
                queue.extend(dict.raw("Prev").int());
                trailer.get_or_insert(dict);
            }
            match queue.pop() {
                Some(offset) => next = usize::try_from(offset).ok()?,
                None => break,
            }
        }
        trailer.filter(|t| t.has("Root")).map(|t| (xref, t))
    }

    fn read_section(&self, offset: usize, xref: &mut Xref) -> Option<Dict> {
        let mut p = Parser::new(&self.data, offset);
        if !p.eat(b"xref") {
            return self.read_xref_stream(offset, xref);
        }
        loop {
            if p.eat(b"trailer") {
                return p.object().dict().cloned();
            }
            let mut first = p.uint()? as u32;
            let count = p.uint()?;
            for i in 0..count {
                let before = p.pos;
                let Some(offset) = p.uint() else { break };
                let generation = p.uint()?;
                let used = if p.eat(b"n") {
                    true
                } else if p.eat(b"f") {
                    false
                } else {
                    p.pos = before;
                    break;
                };
                // Some writers start the table at 1 although it holds object 0.
                if i == 0 && first == 1 && !used && generation == 65535 {
                    first = 0;
                }
                let entry = if used { Entry::Offset(offset as usize) } else { Entry::Free };
                xref.entry(first.checked_add(i as u32)?).or_insert(entry);
            }
        }
    }

    fn read_xref_stream(&self, offset: usize, xref: &mut Xref) -> Option<Dict> {
        let (_, _, object) = self.parse_at(offset, 0)?;
        let stream = object.stream()?;
        let dict = &stream.dict;
        let w: Vec<usize> = dict.raw("W").array()?.iter().map(|o| o.int().unwrap_or(0).clamp(0, 8) as usize).collect();
        let [w0, w1, w2] = w[..] else { return None };
        let index: Vec<i64> = match dict.raw("Index").array() {
            Some(a) => a.iter().filter_map(Object::int).collect(),
            None => vec![0, dict.raw("Size").int()?],
        };
        let data = self.decode_plain(stream);
        let mut rows = data.chunks_exact((w0 + w1 + w2).max(1));
        let read = |b: &[u8]| b.iter().fold(0u64, |v, b| v << 8 | *b as u64);
        for pair in index.chunks_exact(2) {
            for num in pair[0]..pair[0].checked_add(pair[1])? {
                let Some(row) = rows.next() else { break };
                let kind = if w0 == 0 { 1 } else { read(&row[..w0]) };
                let (a, b) = (read(&row[w0..w0 + w1]), read(&row[w0 + w1..]));
                let entry = match kind {
                    0 => Entry::Free,
                    1 => Entry::Offset(a as usize),
                    2 => Entry::Packed(a as u32, b as usize),
                    _ => continue,
                };
                xref.entry(u32::try_from(num).ok()?).or_insert(entry);
            }
        }
        Some(dict.clone())
    }

    /// Finds objects by scanning the whole file, for when the cross references are unusable.
    fn rebuild(&mut self, password: &str) {
        let data = &self.data.clone();
        let next_header = |pos: &mut usize| {
            while let Some(at) = find(data, b"obj", *pos) {
                *pos = at + 3;
                if !data[..at].ends_with(b"end")
                    && let Some(header) = header_before(data, at)
                {
                    return Some(header);
                }
            }
            None
        };
        // First everything that looks like an object, by which to find the lengths of streams.
        let mut pos = 0;
        while let Some((num, start)) = next_header(&mut pos) {
            self.xref.write().unwrap().insert(num, Entry::Offset(start));
        }
        self.crypt = None;
        self.clear_caches();

        // Then again without looking inside streams, as an attached document has objects of its own. The last one counts.
        let mut places: HashMap<u32, usize> = HashMap::new();
        let mut trailers: Vec<(usize, Dict)> = vec![];
        let mut packed = vec![];
        let mut catalog = None;
        let mut streams: Vec<std::ops::Range<usize>> = vec![];
        pos = 0;
        while let Some((num, start)) = next_header(&mut pos) {
            places.insert(num, start);
            let Some((_, _, object)) = self.parse_at(start, 0) else { continue };
            let Some(dict) = object.dict() else { continue };
            match dict.raw("Type").name() {
                Some("Catalog") => catalog = Some(num),
                Some("ObjStm") => packed.push((start, num)),
                Some("XRef") => trailers.push((start, dict.clone())),
                _ => {}
            }
            if let Object::Stream(stream) = &object
                && let Data::File(range) = &stream.data
                && self.get(dict, "Length").int() == Some(range.len() as i64)
            {
                streams.push(range.clone());
                pos = pos.max(range.end);
            }
        }
        *self.xref.write().unwrap() = places.iter().map(|(num, start)| (*num, Entry::Offset(*start))).collect();
        self.clear_caches();
        pos = 0;
        while let Some(at) = find(data, b"trailer", pos) {
            pos = at + 7;
            let after = streams.partition_point(|r| r.end <= at);
            if streams.get(after).is_none_or(|r| r.start > at)
                && let Some(d) = Parser::new(data, pos).object().dict()
            {
                trailers.push((at, d.clone()));
            }
        }
        trailers.sort_by_key(|t| t.0);
        let mut trailer = Dict::default();
        for (_, dict) in trailers {
            let wanted = |k: &str| matches!(k, "Root" | "Encrypt" | "ID" | "Info" | "Size");
            trailer.0.extend(dict.0.into_iter().filter(|(k, _)| wanted(k)));
        }
        // Object streams may be encrypted, so set that up before unpacking them.
        self.trailer = trailer;
        let _ = self.load(password);
        for (start, stream) in packed {
            // Replaced by a later object with the same number.
            if places.get(&stream) != Some(&start) {
                continue;
            }
            for (i, (num, _)) in self.unpack(stream).map(|u| u.1.clone()).unwrap_or_default().into_iter().enumerate() {
                if places.get(&num).is_none_or(|place| *place < start) {
                    places.insert(num, start);
                    self.xref.write().unwrap().insert(num, Entry::Packed(stream, i));
                }
            }
        }
        self.clear_caches();
        if self.get(&self.trailer, "Root").dict().is_none_or(|d| !d.has("Pages")) {
            if catalog.is_none() {
                let nums: Vec<u32> = self.xref.read().unwrap().keys().copied().collect();
                catalog = nums.into_iter().find(|n| {
                    self.object(*n).dict().is_some_and(|d| d.raw("Type").name() == Some("Catalog"))
                });
            }
            if let Some(num) = catalog {
                self.trailer.0.insert("Root".into(), Object::Ref(num, 0));
            }
        }
    }

    // Objects

    /// Parses `n g obj ...` at `offset`.
    fn parse_at(&self, offset: usize, depth: u32) -> Option<(u32, u16, Object)> {
        let mut p = Parser::new(&self.data, offset);
        let (num, generation) = p.object_header()?;
        let object = p.object();
        let Object::Dict(dict) = &object else { return Some((num, generation, object)) };
        if !p.eat(b"stream") {
            return Some((num, generation, object));
        }
        let mut start = p.pos;
        if self.data[start..].starts_with(b"\r\n") {
            start += 2;
        } else if matches!(self.data.get(start), Some(b'\n' | b'\r')) {
            start += 1;
        }
        let length = match dict.raw("Length") {
            Object::Ref(n, _) => self.object_at_depth(*n, depth + 1),
            o => o.clone(),
        };
        let stated = length.int().and_then(|l| start.checked_add(usize::try_from(l).ok()?)).filter(|end| {
            *end <= self.data.len() && Parser::new(&self.data, *end).eat(b"endstream")
        });
        let end = stated.unwrap_or_else(|| {
            let mut end = find(&self.data, b"endstream", start)
                .or_else(|| find(&self.data, b"endobj", start))
                .unwrap_or(self.data.len());
            if end > start && self.data[end - 1] == b'\n' {
                end -= 1;
            }
            if end > start && self.data[end - 1] == b'\r' {
                end -= 1;
            }
            end
        });
        let stream = Stream { dict: (**dict).clone(), data: Data::File(start..end) };
        Some((num, generation, Object::Stream(stream.into())))
    }

    pub fn object(&self, num: u32) -> Object {
        self.changes.get(&num).cloned().unwrap_or_else(|| self.object_at_depth(num, 0))
    }

    /// The generation that references to an object of the file use.
    pub(crate) fn generation(&self, num: u32) -> u16 {
        let entry = self.xref.read().unwrap().get(&num).copied();
        match entry {
            Some(Entry::Offset(offset)) => Parser::new(&self.data, offset).object_header().map_or(0, |(_, g)| g),
            _ => 0,
        }
    }

    /// Whether the file itself has this object, perhaps in an older state.
    pub(crate) fn is_in_file(&self, num: u32) -> bool {
        self.xref.read().unwrap().contains_key(&num)
    }

    /// Whether the cross references are right, so that every reader finds the same objects through them.
    pub(crate) fn is_sound(&self) -> bool {
        let exact = |offset: usize| self.data.get(offset).is_some_and(|b| !is_space(*b));
        let right = |num: u32, offset: usize| {
            exact(offset) && Parser::new(&self.data, offset).object_header().is_some_and(|(n, _)| n == num)
        };
        if self.rebuilt || !self.start().is_some_and(exact) {
            return false;
        }
        let entries = self.xref.read().unwrap().clone();
        let wrong = entries.iter().filter(|(num, entry)| matches!(entry, Entry::Offset(offset) if !right(**num, *offset)));
        let wrong: Vec<u32> = wrong.map(|(num, _)| *num).take(20).collect();
        // Entries of objects that are nowhere in the file do no harm.
        wrong.len() < 20 && wrong.iter().all(|num| self.search(*num, 0).is_none())
    }

    /// Whether adding to the file has to keep what is there, because it is signed.
    pub(crate) fn is_signed(&self) -> bool {
        let root = self.get(&self.trailer, "Root");
        let form = root.dict().map(|r| self.get(r, "AcroForm")).unwrap_or_default();
        form.dict().and_then(|f| self.get(f, "SigFlags").int()).is_some_and(|f| f & 1 != 0)
            || root.dict().is_some_and(|r| r.has("Perms"))
            || find(&self.data, b"/ByteRange", 0).is_some()
    }

    /// The first number that no object has.
    pub(crate) fn next_number(&self) -> u32 {
        let last = self.xref.read().unwrap().keys().copied().max().unwrap_or(0);
        let last = last.max(self.changes.keys().copied().max().unwrap_or(0));
        let size = self.trailer.raw("Size").int().and_then(|s| u32::try_from(s).ok()).unwrap_or(0);
        // A size far beyond the last object is wrong, and would leave no numbers.
        let next = last.saturating_add(1);
        if size > next.saturating_add(1 << 20) { next } else { next.max(size) }
    }

    /// A number for a new object, which no other version of the document has used either.
    pub(crate) fn fresh_number(&self) -> u32 {
        self.numbers.fetch_max(self.next_number(), Ordering::Relaxed);
        self.numbers.fetch_add(1, Ordering::Relaxed)
    }

    /// A version with some objects replaced. New objects must not reuse a number, and neither may changed fonts and
    /// images, because caches go by number.
    pub(crate) fn with(&self, changes: impl IntoIterator<Item = (u32, Object)>) -> File {
        let mut file = self.clone();
        file.changes.extend(changes);
        file.pages = file.read_pages();
        file
    }

    fn object_at_depth(&self, num: u32, depth: u32) -> Object {
        if let Some(o) = self.cache.read().unwrap().get(&num) {
            return o.clone();
        }
        if depth > 8 {
            return Object::Null;
        }
        let entry = self.xref.read().unwrap().get(&num).copied();
        let object = match entry {
            Some(Entry::Offset(offset)) => match self.parse_at(offset, depth).or_else(|| self.search(num, depth)) {
                Some((n, _, _)) if n != num => self.search(num, depth),
                found => found,
            }
            .map(|(_, generation, object)| self.decrypt(num, generation, object)),
            Some(Entry::Packed(stream, index)) => self.unpack(stream).and_then(|unpacked| {
                let (bytes, offsets) = &*unpacked;
                let offset = match offsets.get(index) {
                    Some((n, offset)) if *n == num => *offset,
                    _ => offsets.iter().find(|(n, _)| *n == num)?.1,
                };
                Some(Parser::new(bytes, offset).object())
            }),
            _ => None,
        }
        .unwrap_or_default();
        self.cache.write().unwrap().insert(num, object.clone());
        object
    }

    /// Finds the last definition of an object whose cross reference is wrong.
    fn search(&self, num: u32, depth: u32) -> Option<(u32, u16, Object)> {
        let needle = format!("{num} ");
        let (mut pos, mut found) = (0, None);
        while let Some(at) = find(&self.data, needle.as_bytes(), pos) {
            pos = at + 1;
            if (at == 0 || !self.data[at - 1].is_ascii_digit())
                && Parser::new(&self.data, at).object_header().is_some_and(|(n, _)| n == num)
            {
                found = Some(at);
            }
        }
        self.parse_at(found?, depth)
    }

    fn decrypt(&self, num: u32, generation: u16, object: Object) -> Object {
        let Some(crypt) = &self.crypt else { return object };
        if matches!(self.trailer.raw("Encrypt"), Object::Ref(n, _) if *n == num) {
            return object;
        }
        let original = object.clone();
        let mut object = crypt.strings(num, generation, object);
        keep_signatures(&original, &mut object);
        let Object::Stream(s) = &object else { return object };
        let Some(data) = crypt.stream(num, generation, &s.dict, self.bytes(s)) else { return object };
        Object::Stream(Stream { dict: s.dict.clone(), data: Data::Owned(data.into()) }.into())
    }

    fn unpack(&self, num: u32) -> Option<Unpacked> {
        if let Some(u) = self.unpacked.read().unwrap().get(&num) {
            return Some(u.clone());
        }
        // Object streams cannot be nested; refusing that also rules out cycles.
        if !matches!(self.xref.read().unwrap().get(&num), Some(Entry::Offset(_))) {
            return None;
        }
        let object = self.object(num);
        let stream = object.stream()?;
        let first = self.get(&stream.dict, "First").int()? as usize;
        let count = self.get(&stream.dict, "N").int()?;
        let bytes = self.decode(stream);
        let mut offsets = Vec::new();
        let mut p = Parser::new(&bytes, 0);
        for _ in 0..count {
            let (Some(n), Some(offset)) = (p.uint(), p.uint()) else { break };
            offsets.push((n as u32, first.saturating_add(offset as usize)));
        }
        let unpacked = Arc::new((bytes, offsets));
        self.unpacked.write().unwrap().insert(num, unpacked.clone());
        Some(unpacked)
    }

    /// Follows references until reaching a direct object.
    pub fn resolve(&self, object: &Object) -> Object {
        let mut object = object.clone();
        for _ in 0..16 {
            match object {
                Object::Ref(num, _) => object = self.object(num),
                other => return other,
            }
        }
        Object::Null
    }

    pub fn get(&self, dict: &Dict, key: &str) -> Object {
        self.resolve(dict.raw(key))
    }

    pub fn numbers(&self, object: &Object) -> Vec<f64> {
        self.resolve(object).array().unwrap_or_default().iter().map(|o| self.resolve(o).num().unwrap_or(0.0)).collect()
    }

    // Streams

    pub(crate) fn bytes<'a>(&'a self, stream: &'a Stream) -> &'a [u8] {
        match &stream.data {
            Data::File(range) => &self.data[range.clone()],
            Data::Owned(data) => data,
        }
    }

    pub fn decode(&self, stream: &Stream) -> Vec<u8> {
        self.decode_until_image(stream).0
    }

    /// Decodes using direct values only, for use before the cross references are known.
    fn decode_plain(&self, stream: &Stream) -> Vec<u8> {
        self.decode(stream)
    }

    /// The names of the filters of a stream, with their parameters.
    pub(crate) fn filters(&self, stream: &Stream) -> Vec<(String, Dict)> {
        let either = |long, short| {
            let o = self.get(&stream.dict, long);
            if o.is_null() { self.get(&stream.dict, short) } else { o }
        };
        let list = |o: Object| match o {
            Object::Array(a) => a.iter().map(|o| self.resolve(o)).collect(),
            Object::Null => vec![],
            o => vec![o],
        };
        let params = list(either("DecodeParms", "DP"));
        let of = |i: usize| {
            let params = params.get(i).and_then(Object::dict);
            params.map(|d| Dict(d.0.iter().map(|(k, v)| (k.clone(), self.resolve(v))).collect())).unwrap_or_default()
        };
        list(either("Filter", "F")).iter().enumerate().map(|(i, f)| (f.name().unwrap_or_default().to_string(), of(i))).collect()
    }

    /// Decodes until an image codec, which is returned with its parameters.
    pub fn decode_until_image(&self, stream: &Stream) -> (Vec<u8>, Option<(String, Dict)>) {
        self.undo_filters(stream, self.filters(stream))
    }

    fn undo_filters(&self, stream: &Stream, filters: Vec<(String, Dict)>) -> (Vec<u8>, Option<(String, Dict)>) {
        let mut data = self.bytes(stream).to_vec();
        for (filter, params) in filters {
            data = match filter.as_str() {
                "FlateDecode" | "Fl" => filter::unpredict(filter::flate(&data), &params),
                "BrotliDecode" => filter::unpredict(filter::brotli(&data), &params),
                "LZWDecode" | "LZW" => {
                    let early = params.raw("EarlyChange").int() != Some(0);
                    filter::unpredict(filter::lzw(&data, early), &params)
                }
                "ASCIIHexDecode" | "AHx" => filter::ascii_hex(&data),
                "ASCII85Decode" | "A85" => filter::ascii85(&data),
                "RunLengthDecode" | "RL" => filter::run_length(&data),
                "Crypt" => data,
                _ => return (data, Some((filter, params))),
            };
        }
        (data, None)
    }

    /// Decodes a part at a time, so that all of it never has to be in memory. Whether it can: that depends on the last filter.
    pub fn decode_to(&self, stream: &Stream, sink: filter::Sink) -> bool {
        let mut filters = self.filters(stream);
        let Some((last, params)) = filters.pop() else { return false };
        if !matches!(last.as_str(), "FlateDecode" | "Fl" | "BrotliDecode" | "RunLengthDecode" | "RL") {
            return false;
        }
        let (data, None) = self.undo_filters(stream, filters) else { return false };
        let unpack = |sink: filter::Sink| match last.as_str() {
            "FlateDecode" | "Fl" => filter::flate_to(&data, sink),
            "BrotliDecode" => {
                filter::brotli_to(&data, sink);
            }
            _ => filter::run_length_to(&data, sink),
        };
        match filter::Unpredict::new(&params).filter(|_| !last.starts_with('R')) {
            Some(mut rows) => {
                unpack(&mut |part| rows.push(part, sink));
                rows.flush(sink);
            }
            None => unpack(sink),
        }
        true
    }

    // Pages

    fn read_pages(&self) -> Vec<Page> {
        let root = self.get(&self.trailer, "Root");
        let Some(root) = root.dict() else { return vec![] };
        let mut pages = Vec::new();
        let mut seen = HashSet::new();
        self.walk(root.raw("Pages"), &Dict::default(), &mut pages, &mut seen, 0);
        if pages.is_empty() && self.rebuilt {
            // The list of them is gone, but they may still be there. Their numbers mostly follow their order.
            let mut all: Vec<u32> = self.xref.read().unwrap().keys().copied().collect();
            all.sort();
            for num in all {
                if self.object(num).dict().is_some_and(|d| self.get(d, "Type").name() == Some("Page")) {
                    self.walk(&Object::Ref(num, 0), &Dict::default(), &mut pages, &mut seen, 0);
                }
            }
        }
        pages
    }

    fn walk(&self, node: &Object, inherited: &Dict, pages: &mut Vec<Page>, seen: &mut HashSet<u32>, depth: u32) {
        if let Object::Ref(num, _) = node
            && !seen.insert(*num)
        {
            return;
        }
        let object = self.resolve(node);
        let Object::Dict(dict) = &object else { return };
        if depth > 100 || pages.len() >= MAX_PAGES {
            return;
        }
        let mut merged = inherited.clone();
        for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            if !self.get(dict, key).is_null() {
                merged.0.insert(key.into(), dict.raw(key).clone());
            }
        }
        if let Some(kids) = self.get(dict, "Kids").array()
            && self.get(dict, "Type").name() != Some("Page")
        {
            for kid in kids {
                self.walk(kid, &merged, pages, seen, depth + 1);
            }
            return;
        }
        let rect = |key: &str| {
            let v = self.numbers(merged.raw(key));
            let [a, b, c, d] = v[..] else { return None };
            let r = [a.min(c), b.min(d), a.max(c), b.max(d)];
            (r[2] - r[0] > 0.0 && r[3] - r[1] > 0.0).then_some(r)
        };
        let media = rect("MediaBox").unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let crop = rect("CropBox")
            .map(|c| [c[0].max(media[0]), c[1].max(media[1]), c[2].min(media[2]), c[3].min(media[3])])
            .filter(|c| c[2] > c[0] && c[3] > c[1])
            .unwrap_or(media);
        let rotate = self.get(&merged, "Rotate").int().unwrap_or(0).rem_euclid(360) as u16 / 90 * 90;
        let num = if let Object::Ref(num, _) = node { Some(*num) } else { None };
        pages.push(Page { num, dict: dict.clone(), resources: self.get(&merged, "Resources"), crop, media, rotate });
    }
}

/// Certificate signatures are never encrypted, so they stay as they are in the file.
fn keep_signatures(original: &Object, object: &mut Object) {
    if let (Object::Dict(original), Object::Dict(dict)) = (original, object) {
        let is_signature = original.has("ByteRange");
        for (key, value) in &original.0 {
            match value {
                Object::Str(_) if is_signature && &**key == "Contents" => {
                    Arc::make_mut(dict).0.insert(key.clone(), value.clone());
                }
                Object::Dict(_) => {
                    if let Some(new) = Arc::make_mut(dict).0.get_mut(key) {
                        keep_signatures(value, new);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Given the position of `obj`, finds the object number and where the header starts.
fn header_before(data: &[u8], at: usize) -> Option<(u32, usize)> {
    let spaces = |mut p: usize| {
        while p > 0 && is_space(data[p - 1]) {
            p -= 1;
        }
        p
    };
    let digits = |mut p: usize| {
        while p > 0 && data[p - 1].is_ascii_digit() {
            p -= 1;
        }
        p
    };
    let generation_end = spaces(at);
    let generation = digits(generation_end);
    let num_end = spaces(generation);
    let start = digits(num_end);
    if generation == generation_end || start == num_end || num_end == generation {
        return None;
    }
    std::str::from_utf8(&data[start..num_end]).ok()?.parse().ok().map(|n| (n, start))
}

/// Reads operators and their operands from a content stream.
pub fn next_operator<'a>(p: &mut Parser<'a>, operands: &mut Vec<Object>) -> Option<&'a [u8]> {
    operands.clear();
    loop {
        match p.next() {
            Item::Obj(o) => {
                // Real operators need few operands, so drop old ones from garbage.
                if operands.len() >= 64 {
                    operands.remove(0);
                }
                operands.push(o);
            }
            Item::Word(w) => return Some(w),
            Item::Close => {}
            Item::Eof => return None,
        }
    }
}
