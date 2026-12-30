//! Colour spaces and PDF functions.
use crate::document::File;
use crate::object::{Dict, Object};
use crate::parser::{Item, Parser};
use std::sync::Arc;

pub enum Function {
    Sampled { domain: Vec<f64>, range: Vec<f64>, size: Vec<usize>, encode: Vec<f64>, decode: Vec<f64>, samples: Vec<f32> },
    Power { domain: Vec<f64>, c0: Vec<f64>, c1: Vec<f64>, n: f64 },
    Stitch { domain: Vec<f64>, parts: Vec<Function>, bounds: Vec<f64>, encode: Vec<f64> },
    PostScript { domain: Vec<f64>, range: Vec<f64>, code: Vec<Op> },
    /// One function for each output.
    Each(Vec<Function>),
    Identity,
}

pub enum Op {
    Num(f64),
    Call(String),
    If(Vec<Op>),
    IfElse(Vec<Op>, Vec<Op>),
}

fn lerp(x: f64, a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    if a1 == a0 { b0 } else { b0 + (x - a0) * (b1 - b0) / (a1 - a0) }
}

fn clip(values: &mut [f64], limits: &[f64]) {
    for (v, l) in values.iter_mut().zip(limits.chunks_exact(2)) {
        *v = v.max(l[0]).min(l[1]);
    }
}

impl Function {
    pub fn new(file: &File, object: &Object, depth: u32) -> Option<Function> {
        let object = file.resolve(object);
        if depth > 8 {
            return None;
        }
        if let Some(a) = object.array() {
            return Some(Function::Each(a.iter().map(|o| Self::new(file, o, depth + 1)).collect::<Option<_>>()?));
        }
        if object.name() == Some("Identity") {
            return Some(Function::Identity);
        }
        let dict = object.dict()?;
        let list = |k: &str| file.numbers(dict.raw(k));
        let mut domain = list("Domain");
        if domain.len() < 2 {
            domain = vec![0.0, 1.0];
        }
        Some(match file.get(dict, "FunctionType").int()? {
            0 => {
                let data = file.decode(object.stream()?);
                let range = list("Range");
                let size: Vec<usize> = list("Size").iter().map(|s| (*s as usize).max(1)).collect();
                let bits = file.get(dict, "BitsPerSample").int()?.clamp(1, 32) as usize;
                let outputs = range.len() / 2;
                let count = size.iter().try_fold(outputs, |a, b| a.checked_mul(*b)).filter(|c| *c <= 1 << 24)?;
                if size.len() != domain.len() / 2 || outputs == 0 {
                    return None;
                }
                let max = ((1u64 << bits) - 1) as f32;
                let samples = (0..count).map(|i| bits_at(&data, i * bits, bits) as f32 / max).collect();
                let mut encode = list("Encode");
                if encode.len() < domain.len() {
                    encode = size.iter().flat_map(|s| [0.0, (*s - 1) as f64]).collect();
                }
                let mut decode = list("Decode");
                if decode.len() < range.len() {
                    decode = range.clone();
                }
                Function::Sampled { domain, range, size, encode, decode, samples }
            }
            2 => {
                let or = |v: Vec<f64>, d| if v.is_empty() { vec![d] } else { v };
                Function::Power {
                    domain,
                    c0: or(list("C0"), 0.0),
                    c1: or(list("C1"), 1.0),
                    n: file.get(dict, "N").num().unwrap_or(1.0),
                }
            }
            3 => {
                let functions = file.get(dict, "Functions");
                let parts: Vec<_> =
                    functions.array()?.iter().map(|o| Self::new(file, o, depth + 1)).collect::<Option<_>>()?;
                let (bounds, mut encode) = (list("Bounds"), list("Encode"));
                if parts.is_empty() || bounds.len() + 1 < parts.len() {
                    return None;
                }
                while encode.len() < parts.len() * 2 {
                    encode.extend([0.0, 1.0]);
                }
                Function::Stitch { domain, parts, bounds, encode }
            }
            4 => {
                let data = file.decode(object.stream()?);
                let start = data.iter().position(|b| *b == b'{')? + 1;
                let mut pos = start;
                Function::PostScript { domain, range: list("Range"), code: parse_ps(&data, &mut pos, 0)? }
            }
            _ => return None,
        })
    }

    /// Whether it takes this many inputs and can calculate something from them.
    pub fn accepts(&self, inputs: usize) -> bool {
        match self {
            Function::Identity | Function::Power { .. } | Function::Stitch { .. } => inputs == 1,
            Function::Each(parts) => parts.iter().all(|f| f.accepts(inputs)),
            Function::Sampled { domain, .. } => domain.len() / 2 == inputs,
            Function::PostScript { domain, range, code } => {
                let mut stack: Vec<f64> = domain.iter().step_by(2).copied().collect();
                stack.len() == inputs && run_ps(code, &mut stack).is_some() && stack.len() >= range.len() / 2
            }
        }
    }

    pub fn eval(&self, input: &[f64]) -> Vec<f64> {
        match self {
            Function::Identity => input.to_vec(),
            Function::Each(fs) => fs.iter().map(|f| f.eval(input).first().copied().unwrap_or(0.0)).collect(),
            Function::Power { domain, c0, c1, n } => {
                let mut x = [input.first().copied().unwrap_or(0.0)];
                clip(&mut x, domain);
                let t = if *n == 1.0 { x[0] } else { x[0].powf(*n) };
                c0.iter().zip(c1).map(|(a, b)| a + t * (b - a)).collect()
            }
            Function::Stitch { domain, parts, bounds, encode } => {
                let mut x = [input.first().copied().unwrap_or(0.0)];
                clip(&mut x, domain);
                let i = bounds.iter().take(parts.len() - 1).take_while(|b| x[0] >= **b).count();
                let low = if i == 0 { domain[0] } else { bounds[i - 1] };
                let high = if i == parts.len() - 1 { domain[1] } else { bounds[i] };
                parts[i].eval(&[lerp(x[0], low, high, encode[i * 2], encode[i * 2 + 1])])
            }
            Function::Sampled { domain, range, size, encode, decode, samples } => {
                let mut x: Vec<f64> = input.iter().copied().chain(std::iter::repeat(0.0)).take(size.len()).collect();
                clip(&mut x, domain);
                for (i, v) in x.iter_mut().enumerate() {
                    *v = lerp(*v, domain[i * 2], domain[i * 2 + 1], encode[i * 2], encode[i * 2 + 1])
                        .clamp(0.0, (size[i] - 1) as f64);
                }
                let outputs = range.len() / 2;
                let mut out = vec![0.0; outputs];
                // Multilinear interpolation over the corners of the surrounding cell.
                for corner in 0..1usize << size.len().min(8) {
                    let (mut weight, mut index, mut step) = (1.0, 0, 1);
                    for (i, v) in x.iter().enumerate() {
                        let low = v.floor();
                        let up = corner >> i & 1 == 1;
                        weight *= if up { v - low } else { 1.0 - (v - low) };
                        index += (low as usize + up as usize).min(size[i] - 1) * step;
                        step *= size[i];
                    }
                    if weight > 0.0 {
                        for (j, o) in out.iter_mut().enumerate() {
                            *o += weight * samples[index * outputs + j] as f64;
                        }
                    }
                }
                for (j, o) in out.iter_mut().enumerate() {
                    *o = decode[j * 2] + *o * (decode[j * 2 + 1] - decode[j * 2]);
                }
                clip(&mut out, range);
                out
            }
            Function::PostScript { domain, range, code } => {
                let mut stack = input.to_vec();
                clip(&mut stack, domain);
                let ok = run_ps(code, &mut stack).is_some();
                let outputs = range.len() / 2;
                let mut out = if ok && stack.len() >= outputs {
                    stack.split_off(stack.len() - outputs)
                } else {
                    vec![0.0; outputs]
                };
                clip(&mut out, range);
                out
            }
        }
    }
}

pub fn bits_at(data: &[u8], bit: usize, count: usize) -> u32 {
    match count {
        8 => data.get(bit / 8).copied().unwrap_or(0) as u32,
        _ => (bit..bit + count).fold(0, |v, b| v << 1 | data.get(b / 8).map_or(0, |d| (d >> (7 - b % 8) & 1) as u32)),
    }
}

fn parse_ps(data: &[u8], pos: &mut usize, depth: u32) -> Option<Vec<Op>> {
    let mut out = Vec::new();
    let mut blocks = Vec::new();
    if depth > 16 {
        return None;
    }
    loop {
        let mut p = Parser::new(data, *pos);
        p.skip_space();
        *pos = p.pos;
        match data.get(*pos)? {
            b'{' => {
                *pos += 1;
                blocks.push(parse_ps(data, pos, depth + 1)?);
                continue;
            }
            b'}' => {
                *pos += 1;
                return Some(out);
            }
            _ => {}
        }
        match p.next() {
            Item::Obj(Object::Bool(b)) => out.push(Op::Num(b as u8 as f64)),
            Item::Obj(o) => out.push(Op::Num(o.num()?)),
            Item::Word(b"if") => out.push(Op::If(blocks.pop()?)),
            Item::Word(b"ifelse") => {
                let no = blocks.pop()?;
                out.push(Op::IfElse(blocks.pop()?, no));
            }
            Item::Word(w) => out.push(Op::Call(String::from_utf8_lossy(w).into())),
            _ => return None,
        }
        *pos = p.pos;
    }
}

fn run_ps(code: &[Op], s: &mut Vec<f64>) -> Option<()> {
    for op in code {
        match op {
            Op::Num(n) => s.push(*n),
            Op::If(yes) => {
                if s.pop()? != 0.0 {
                    run_ps(yes, s)?;
                }
            }
            Op::IfElse(yes, no) => {
                let branch = if s.pop()? != 0.0 { yes } else { no };
                run_ps(branch, s)?;
            }
            Op::Call(name) => {
                let flag = |b: bool| b as u8 as f64;
                match name.as_str() {
                    "pop" => {
                        s.pop()?;
                    }
                    "dup" => s.push(*s.last()?),
                    "exch" => {
                        let n = s.len();
                        (n >= 2).then(|| s.swap(n - 1, n - 2))?;
                    }
                    "copy" => {
                        let n = s.pop()? as usize;
                        s.extend_from_within(s.len().checked_sub(n)?..);
                    }
                    "index" => {
                        let n = s.pop()? as usize;
                        s.push(*s.get(s.len().checked_sub(n + 1)?)?);
                    }
                    "roll" => {
                        let (j, n) = (s.pop()? as i64, s.pop()? as usize);
                        let start = s.len().checked_sub(n)?;
                        if n > 0 {
                            s[start..].rotate_right(j.rem_euclid(n as i64) as usize);
                        }
                    }
                    "abs" | "neg" | "ceiling" | "floor" | "round" | "truncate" | "cvi" | "cvr" | "sqrt" | "sin"
                    | "cos" | "ln" | "log" | "not" => {
                        let a = s.pop()?;
                        s.push(match name.as_str() {
                            "abs" => a.abs(),
                            "neg" => -a,
                            "ceiling" => a.ceil(),
                            "floor" => a.floor(),
                            "round" => (a + 0.5).floor(),
                            "truncate" | "cvi" => a.trunc(),
                            "sqrt" => a.max(0.0).sqrt(),
                            "sin" => a.to_radians().sin(),
                            "cos" => a.to_radians().cos(),
                            "ln" => a.ln(),
                            "log" => a.log10(),
                            "not" => flag(a == 0.0),
                            _ => a,
                        });
                    }
                    _ => {
                        let (b, a) = (s.pop()?, s.pop()?);
                        s.push(match name.as_str() {
                            "add" => a + b,
                            "sub" => a - b,
                            "mul" => a * b,
                            "div" => if b == 0.0 { 0.0 } else { a / b },
                            "idiv" => if b as i64 == 0 { 0.0 } else { (a / b).trunc() },
                            "mod" => if b as i64 == 0 { 0.0 } else { (a as i64).wrapping_rem(b as i64) as f64 },
                            "exp" => a.powf(b),
                            "atan" => a.atan2(b).to_degrees().rem_euclid(360.0),
                            "eq" => flag(a == b),
                            "ne" => flag(a != b),
                            "gt" => flag(a > b),
                            "ge" => flag(a >= b),
                            "lt" => flag(a < b),
                            "le" => flag(a <= b),
                            "and" => (a as i64 & b as i64) as f64,
                            "or" => (a as i64 | b as i64) as f64,
                            "xor" => (a as i64 ^ b as i64) as f64,
                            "bitshift" => {
                                let shift = (b as i64).clamp(-31, 31);
                                (if shift >= 0 { (a as i64) << shift } else { a as i64 >> -shift }) as f64
                            }
                            _ => return None,
                        });
                    }
                }
            }
        }
        if s.len() > 1000 {
            return None;
        }
    }
    Some(())
}

#[derive(Clone)]
pub enum Space {
    Gray,
    Rgb,
    Cmyk,
    Icc(Arc<Profile>),
    /// CalRGB and CalGray, with the matrix that gives XYZ relative to white.
    Cal { gray: bool, gamma: [f64; 3], matrix: [f64; 9], white: [f64; 3] },
    Lab { white: [f64; 3], range: [f64; 4] },
    Indexed { base: Arc<Space>, table: Arc<Vec<u8>> },
    /// Separation and DeviceN.
    Tint { inputs: usize, alternate: Arc<Space>, function: Arc<Function> },
    Pattern(Option<Arc<Space>>),
}

/// An ICC profile, converting to sRGB.
pub struct Profile {
    components: usize,
    transform: Arc<moxcms::Transform8BitExecutor>,
}

impl Profile {
    /// `None` if the profile is unusable, or if it makes no visible difference.
    fn new(data: &[u8], components: usize) -> Option<Profile> {
        use moxcms::{ColorProfile, DataColorSpace, Layout, RenderingIntent, TransformOptions};
        let source = ColorProfile::new_from_slice(data).ok()?;
        let layout = match (components, source.color_space) {
            (1, DataColorSpace::Gray) => Layout::Gray,
            (3, DataColorSpace::Rgb | DataColorSpace::Lab) => Layout::Rgb,
            (4, DataColorSpace::Cmyk) => Layout::Rgba,
            _ => return None,
        };
        // For print profiles, this turns the darkest ink into black rather than a dark grey.
        let rendering_intent = if components == 4 { RenderingIntent::Perceptual } else { RenderingIntent::RelativeColorimetric };
        let options = TransformOptions { rendering_intent, ..Default::default() };
        let transform = source.create_transform_8bit(layout, &ColorProfile::new_srgb(), Layout::Rgb, options).ok()?;
        let profile = Profile { components, transform };
        // Most RGB profiles are sRGB itself, which has a much faster path.
        if components == 3 {
            let grid: Vec<u8> = (0..125u32).flat_map(|i| [i / 25, i / 5 % 5, i % 5].map(|v| (v * 63) as u8)).collect();
            if profile.bytes(&grid).iter().zip(&grid).all(|(a, b)| a.abs_diff(*b) <= 2) {
                return None;
            }
        }
        Some(profile)
    }

    /// Converts interleaved samples to RGB.
    pub fn bytes(&self, data: &[u8]) -> Vec<u8> {
        let mut out = vec![0; data.len() / self.components * 3];
        let _ = self.transform.transform(data, &mut out);
        out
    }
}

fn srgb_gamma(v: f64) -> f32 {
    let v = v.clamp(0.0, 1.0);
    (if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }) as f32
}

/// Converts XYZ under the given white to sRGB, scaling to its D65 white.
fn xyz_to_rgb(xyz: [f64; 3], white: [f64; 3]) -> [f32; 3] {
    let (x, y, z) = (xyz[0] / white[0] * 0.9505, xyz[1] / white[1], xyz[2] / white[2] * 1.089);
    [
        srgb_gamma(3.2406 * x - 1.5372 * y - 0.4986 * z),
        srgb_gamma(-0.9689 * x + 1.8758 * y + 0.0415 * z),
        srgb_gamma(0.0557 * x - 0.2040 * y + 1.0570 * z),
    ]
}

/// Print-like CMYK, interpolated from a 9x9x9x9 table of RGB bytes (K fastest, then Y, M, C).
fn cmyk(c: [f32; 4]) -> [f32; 3] {
    static TABLE: &[u8; 9 * 9 * 9 * 9 * 3] = include_bytes!("../assets/cmyk.bin");
    const STEP: [usize; 4] = [729 * 3, 81 * 3, 9 * 3, 3];
    let low = c.map(|v| ((v * 8.0) as usize).min(7));
    let part: [f32; 4] = std::array::from_fn(|i| c[i] * 8.0 - low[i] as f32);
    let mut out = [0f32; 3];
    for corner in 0..16usize {
        let (mut weight, mut index) = (1.0, 0);
        for i in 0..4 {
            let up = corner >> i & 1;
            weight *= if up == 1 { part[i] } else { 1.0 - part[i] };
            index += (low[i] + up) * STEP[i];
        }
        if weight > 0.0 {
            for (j, o) in out.iter_mut().enumerate() {
                *o += weight * TABLE[index + j] as f32 / 255.0;
            }
        }
    }
    out
}

impl Space {
    pub fn new(file: &File, object: &Object, resources: &Dict, depth: u32) -> Option<Space> {
        let object = file.resolve(object);
        if depth > 8 {
            return None;
        }
        if let Some(name) = object.name() {
            return match name {
                "DeviceGray" | "G" | "CalGray" => Some(Space::Gray),
                "DeviceRGB" | "RGB" | "CalRGB" => Some(Space::Rgb),
                "DeviceCMYK" | "CMYK" => Some(Space::Cmyk),
                "Pattern" => Some(Space::Pattern(None)),
                _ => {
                    let spaces = file.get(resources, "ColorSpace");
                    let raw = spaces.dict()?.raw(name);
                    (!raw.is_null()).then(|| Space::new(file, raw, resources, depth + 1))?
                }
            };
        }
        let array = object.array()?;
        let nested = |i: usize| Space::new(file, array.get(i)?, resources, depth + 1);
        match file.resolve(array.first()?).name()? {
            "ICCBased" => {
                let stream = file.resolve(array.get(1)?);
                let dict = &stream.stream()?.dict;
                let id = if let Some(Object::Ref(n, _)) = array.get(1) { Some(*n) } else { None };
                let components = file.get(dict, "N").int().unwrap_or(0);
                let load = || Profile::new(&file.decode(stream.stream()?), components as usize).map(Arc::new);
                let profile = match id {
                    Some(id) => {
                        let known = file.profiles.read().unwrap().get(&id).cloned();
                        known.unwrap_or_else(|| file.profiles.write().unwrap().entry(id).or_insert_with(load).clone())
                    }
                    None => load(),
                };
                if let Some(profile) = profile {
                    return Some(Space::Icc(profile));
                }
                match file.get(dict, "N").int() {
                    Some(1) => Some(Space::Gray),
                    Some(3) => match Space::new(file, dict.raw("Alternate"), resources, depth + 1) {
                        Some(lab @ Space::Lab { .. }) => Some(lab),
                        _ => Some(Space::Rgb),
                    },
                    Some(4) => Some(Space::Cmyk),
                    _ => Space::new(file, dict.raw("Alternate"), resources, depth + 1),
                }
            }
            kind @ ("CalRGB" | "CalGray") => {
                let dict = file.resolve(array.get(1)?);
                let dict = dict.dict()?;
                let gray = kind == "CalGray";
                let gamma = file.get(dict, "Gamma").num().map(|g| [g; 3]);
                Some(Space::Cal {
                    gray,
                    gamma: gamma.or_else(|| file.numbers(dict.raw("Gamma")).try_into().ok()).unwrap_or([1.0; 3]),
                    matrix: file.numbers(dict.raw("Matrix")).try_into().unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
                    white: file.numbers(dict.raw("WhitePoint")).try_into().unwrap_or([0.9505, 1.0, 1.089]),
                })
            }
            "Lab" => {
                let dict = file.resolve(array.get(1)?);
                let dict = dict.dict()?;
                Some(Space::Lab {
                    white: file.numbers(dict.raw("WhitePoint")).try_into().unwrap_or([0.95, 1.0, 1.09]),
                    range: file.numbers(dict.raw("Range")).try_into().unwrap_or([-100.0, 100.0, -100.0, 100.0]),
                })
            }
            "Indexed" | "I" => {
                let table = match file.resolve(array.get(3)?) {
                    Object::Str(s) => s.to_vec(),
                    Object::Stream(s) => file.decode(&s),
                    _ => return None,
                };
                Some(Space::Indexed { base: nested(1)?.into(), table: table.into() })
            }
            "Separation" | "DeviceN" => {
                let names = file.resolve(array.get(1)?);
                let function = Function::new(file, array.get(3)?, 0)?.into();
                let inputs = names.array().map_or(1, <[_]>::len);
                if inputs == 0 {
                    return None;
                }
                Some(Space::Tint { inputs, alternate: nested(2)?.into(), function })
            }
            "Pattern" => Some(Space::Pattern(nested(1).map(Arc::new))),
            _ => Space::new(file, &array[0], resources, depth + 1),
        }
    }

    pub fn components(&self) -> usize {
        match self {
            Space::Icc(p) => p.components,
            Space::Gray | Space::Indexed { .. } => 1,
            Space::Cal { gray, .. } => if *gray { 1 } else { 3 },
            Space::Rgb | Space::Lab { .. } => 3,
            Space::Cmyk => 4,
            Space::Tint { inputs, .. } => *inputs,
            Space::Pattern(base) => base.as_ref().map_or(0, |b| b.components()),
        }
    }

    pub fn initial(&self) -> Vec<f64> {
        match self {
            Space::Cmyk => vec![0.0, 0.0, 0.0, 1.0],
            Space::Icc(p) if p.components == 4 => vec![0.0, 0.0, 0.0, 1.0],
            Space::Tint { inputs, .. } => vec![1.0; *inputs],
            s => vec![0.0; s.components()],
        }
    }

    /// The default /Decode array for images.
    pub fn default_decode(&self, bits: usize) -> Vec<f64> {
        match self {
            Space::Indexed { .. } => vec![0.0, ((1u64 << bits) - 1) as f64],
            Space::Lab { range, .. } => vec![0.0, 100.0, range[0], range[1], range[2], range[3]],
            s => [0.0, 1.0].repeat(s.components()),
        }
    }

    pub fn rgb(&self, c: &[f64]) -> [f32; 3] {
        let at = |i: usize| c.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0) as f32;
        match self {
            Space::Icc(p) => {
                let bytes: Vec<u8> = (0..p.components).map(|i| (at(i) * 255.0).round() as u8).collect();
                let rgb = p.bytes(&bytes);
                [rgb[0], rgb[1], rgb[2]].map(|v| v as f32 / 255.0)
            }
            Space::Gray => [at(0); 3],
            Space::Rgb => [at(0), at(1), at(2)],
            Space::Cmyk => cmyk([at(0), at(1), at(2), at(3)]),
            Space::Lab { white, range } => {
                let get = |i: usize| c.get(i).copied().unwrap_or(0.0);
                let l = (get(0).clamp(0.0, 100.0) + 16.0) / 116.0;
                let g = |x: f64| if x >= 6.0 / 29.0 { x * x * x } else { 108.0 / 841.0 * (x - 4.0 / 29.0) };
                let x = white[0] * g(l + get(1).max(range[0]).min(range[1]) / 500.0);
                let y = white[1] * g(l);
                let z = white[2] * g(l - get(2).max(range[2]).min(range[3]) / 200.0);
                xyz_to_rgb([x, y, z], *white)
            }
            Space::Cal { gray: true, gamma, .. } => {
                let y = (at(0) as f64).powf(gamma[0]);
                [srgb_gamma(y); 3]
            }
            Space::Cal { gamma, matrix: m, white, .. } => {
                let v: [f64; 3] = std::array::from_fn(|i| (at(i) as f64).powf(gamma[i]));
                let xyz = std::array::from_fn(|i| m[i] * v[0] + m[i + 3] * v[1] + m[i + 6] * v[2]);
                xyz_to_rgb(xyz, *white)
            }
            Space::Indexed { base, table } => {
                let n = base.components();
                let last = (table.len() / n.max(1)).saturating_sub(1);
                let i = (c.first().copied().unwrap_or(0.0).max(0.0) as usize).min(last) * n;
                let decode = base.default_decode(8);
                let values: Vec<f64> = (0..n)
                    .map(|j| {
                        let v = table.get(i + j).copied().unwrap_or(0) as f64 / 255.0;
                        decode[j * 2] + v * (decode[j * 2 + 1] - decode[j * 2])
                    })
                    .collect();
                base.rgb(&values)
            }
            Space::Tint { alternate, function, .. } => alternate.rgb(&function.eval(c)),
            Space::Pattern(_) => [0.0; 3],
        }
    }
}
