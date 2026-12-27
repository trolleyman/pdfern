//! PDF objects. Cloning is cheap: containers are reference counted.
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub enum Object {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Str(Arc<[u8]>),
    /// Name bytes, each mapped to the char with the same value, so nothing is lost.
    Name(Arc<str>),
    Array(Arc<Vec<Object>>),
    Dict(Arc<Dict>),
    Stream(Arc<Stream>),
    Ref(u32, u16),
}

#[derive(Clone, Debug, Default)]
pub struct Dict(pub BTreeMap<Arc<str>, Object>);

impl Dict {
    /// The raw value, which may be a reference. Use `Document::get` to resolve.
    pub fn raw(&self, key: &str) -> &Object {
        static NULL: Object = Object::Null;
        self.0.get(key).unwrap_or(&NULL)
    }
    pub fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
}

#[derive(Clone, Debug)]
pub enum Data {
    /// A range of the original file.
    File(Range<usize>),
    Owned(Arc<[u8]>),
}

#[derive(Clone, Debug)]
pub struct Stream {
    pub dict: Dict,
    pub data: Data,
}

impl Object {
    pub fn num(&self) -> Option<f64> {
        match self {
            Object::Int(i) => Some(*i as f64),
            Object::Real(r) => Some(*r),
            _ => None,
        }
    }
    pub fn int(&self) -> Option<i64> {
        match self {
            Object::Int(i) => Some(*i),
            Object::Real(r) => Some(*r as i64),
            _ => None,
        }
    }
    pub fn bool(&self) -> Option<bool> {
        if let Object::Bool(b) = self { Some(*b) } else { None }
    }
    pub fn name(&self) -> Option<&str> {
        if let Object::Name(n) = self { Some(n) } else { None }
    }
    pub fn str(&self) -> Option<&[u8]> {
        if let Object::Str(s) = self { Some(s) } else { None }
    }
    pub fn array(&self) -> Option<&[Object]> {
        if let Object::Array(a) = self { Some(a) } else { None }
    }
    /// The dictionary of a dictionary or a stream.
    pub fn dict(&self) -> Option<&Dict> {
        match self {
            Object::Dict(d) => Some(d),
            Object::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }
    pub fn stream(&self) -> Option<&Arc<Stream>> {
        if let Object::Stream(s) = self { Some(s) } else { None }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Object::Null)
    }
}
