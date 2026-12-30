//! Shadings, evaluated for each device pixel.
use crate::color::{Function, Space};
use crate::document::File;
use crate::object::{Dict, Object};
use tiny_skia::{Pixmap, Point, Transform};

struct Bits<'a>(&'a [u8], usize);
impl Bits<'_> {
    fn read(&mut self, count: usize) -> Option<f64> {
        if count == 0 || self.1 + count > self.0.len() * 8 {
            return None;
        }
        let v = (self.1..self.1 + count).fold(0u64, |v, b| v << 1 | (self.0[b / 8] >> (7 - b % 8) & 1) as u64);
        self.1 += count;
        Some(v as f64 / ((1u64 << count) - 1) as f64)
    }
    fn align(&mut self) {
        self.1 = self.1.div_ceil(8) * 8;
    }
}

#[derive(Clone)]
struct Vertex {
    x: f32,
    y: f32,
    color: Vec<f64>,
}

fn mix(a: &[f64], b: &[f64], t: f64) -> Vec<f64> {
    a.iter().zip(b).map(|(a, b)| a + (b - a) * t).collect()
}

/// Renders a shading into a `w` by `h` pixmap, where `place` maps shading space to its pixels.
pub fn render(
    file: &File,
    object: &Object,
    place: Transform,
    w: u32,
    h: u32,
    background: bool,
    warn: &mut dyn FnMut(&str),
) -> Option<Pixmap> {
    let dict = object.dict()?;
    let space = Space::new(file, dict.raw("ColorSpace"), &Dict::default(), 0)?;
    let function = match dict.raw("Function") {
        Object::Null => None,
        f => Some(Function::new(file, f, 0)?),
    };
    let kind = file.get(dict, "ShadingType").int()?;
    // Other viewers draw nothing either, rather than a black area.
    if function.as_ref().is_some_and(|f| !f.accepts(if kind == 1 { 2 } else { 1 })) {
        warn("unusable shading function");
        return None;
    }
    let list = |k: &str| file.numbers(dict.raw(k));
    let mut map = Pixmap::new(w, h)?;
    let color = |v: &[f64]| {
        let c = match &function {
            Some(f) => space.rgb(&f.eval(v)),
            None => space.rgb(v),
        };
        let c = c.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        [c[0], c[1], c[2], 255]
    };
    if let (true, false) = (background, dict.raw("Background").is_null()) {
        let c = space.rgb(&list("Background")).map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        map.data_mut().chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&[c[0], c[1], c[2], 255]));
    }
    let inverse = place.invert()?;
    let bbox: Option<[f64; 4]> = list("BBox").try_into().ok();
    let mut each = |f: &dyn Fn(f64, f64) -> Option<[u8; 4]>| {
        for (i, out) in map.data_mut().chunks_exact_mut(4).enumerate() {
            let mut p = Point::from_xy((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
            inverse.map_point(&mut p);
            let (x, y) = (p.x as f64, p.y as f64);
            if bbox.is_some_and(|b| x < b[0] || y < b[1] || x > b[2] || y > b[3]) {
                continue;
            }
            if let Some(c) = f(x, y) {
                out.copy_from_slice(&c);
            }
        }
    };
    match kind {
        1 => {
            let domain: [f64; 4] = list("Domain").try_into().unwrap_or([0.0, 1.0, 0.0, 1.0]);
            let m: [f64; 6] = list("Matrix").try_into().unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            let det = m[0] * m[3] - m[1] * m[2];
            if det == 0.0 {
                return None;
            }
            each(&|x, y| {
                let (x, y) = (x - m[4], y - m[5]);
                let (u, v) = ((x * m[3] - y * m[2]) / det, (y * m[0] - x * m[1]) / det);
                (u >= domain[0] && u <= domain[1] && v >= domain[2] && v <= domain[3]).then(|| color(&[u, v]))
            });
        }
        2 | 3 => {
            let domain: [f64; 2] = list("Domain").try_into().unwrap_or([0.0, 1.0]);
            let extend = file.get(dict, "Extend");
            let extend = |i: usize| extend.array().and_then(|a| file.resolve(a.get(i)?).bool()).unwrap_or(false);
            let (before, after) = (extend(0), extend(1));
            // Each is only worked out once it is needed, as some pages have thousands of tiny ones.
            let table = [const { std::cell::OnceCell::new() }; 256];
            let at = |t: f64| {
                let i = (t.clamp(0.0, 1.0) * 255.0).round() as usize;
                *table[i].get_or_init(|| color(&[domain[0] + i as f64 / 255.0 * (domain[1] - domain[0])]))
            };
            let allowed = move |t: f64| (t >= 0.0 || before) && (t <= 1.0 || after);
            let c = list("Coords");
            if let (2, [x0, y0, x1, y1]) = (kind, &c[..]) {
                let (dx, dy) = (x1 - x0, y1 - y0);
                let len = dx * dx + dy * dy;
                if len == 0.0 {
                    return Some(map);
                }
                each(&|x, y| {
                    let t = ((x - x0) * dx + (y - y0) * dy) / len;
                    allowed(t).then(|| at(t))
                });
            } else if let (3, [x0, y0, r0, x1, y1, r1]) = (kind, &c[..]) {
                let (dx, dy, dr) = (x1 - x0, y1 - y0, r1 - r0);
                let a = dx * dx + dy * dy - dr * dr;
                each(&|x, y| {
                    // The largest t whose circle passes through this point.
                    let (px, py) = (x - x0, y - y0);
                    let b = px * dx + py * dy + r0 * dr;
                    let c = px * px + py * py - r0 * r0;
                    let ok = |t: f64| (allowed(t) && r0 + t * dr >= 0.0).then_some(t);
                    let t = if a.abs() < 1e-9 {
                        if b == 0.0 { None } else { ok(c / (2.0 * b)) }
                    } else {
                        let root = b * b - a * c;
                        if root < 0.0 {
                            return None;
                        }
                        let (t0, t1) = ((b + root.sqrt()) / a, (b - root.sqrt()) / a);
                        ok(t0.max(t1)).or_else(|| ok(t0.min(t1)))
                    };
                    t.map(at)
                });
            } else {
                return None;
            }
        }
        4..=7 => {
            let data = file.decode(object.stream()?);
            let int = |k: &str| file.get(dict, k).int().unwrap_or(0).clamp(0, 32) as usize;
            let (coordinate, component, flag) = (int("BitsPerCoordinate"), int("BitsPerComponent"), int("BitsPerFlag"));
            let decode = list("Decode");
            let n = if function.is_some() { 1 } else { space.components() };
            if decode.len() < 4 + n * 2 {
                return None;
            }
            let scale = |v: f64, i: usize| decode[i * 2] + v * (decode[i * 2 + 1] - decode[i * 2]);
            let mut bits = Bits(&data, 0);
            let point = |b: &mut Bits| -> Option<(f32, f32)> {
                let mut p = Point::from_xy(scale(b.read(coordinate)?, 0) as f32, scale(b.read(coordinate)?, 1) as f32);
                place.map_point(&mut p);
                Some((p.x, p.y))
            };
            let colors = |b: &mut Bits| (0..n).map(|i| Some(scale(b.read(component)?, i + 2))).collect::<Option<Vec<f64>>>();
            let mut triangle = |a: &Vertex, b: &Vertex, c: &Vertex| fill_triangle(&mut map, [a, b, c], &color);
            if kind == 4 {
                let mut last: Vec<Vertex> = Vec::new();
                loop {
                    let Some(f) = bits.read(flag) else { break };
                    let f = (f * ((1u64 << flag) - 1) as f64).round() as u64 & 3;
                    let (Some((x, y)), Some(color)) = (point(&mut bits), colors(&mut bits)) else { break };
                    bits.align();
                    if f == 0 && last.len() >= 3 {
                        last.clear();
                    } else if last.len() >= 3 {
                        last.remove(if f == 1 { 0 } else { 1 });
                    }
                    last.push(Vertex { x, y, color });
                    if let [a, b, c] = &last[..] {
                        triangle(a, b, c);
                    }
                }
            } else if kind == 5 {
                let columns = file.get(dict, "VerticesPerRow").int()?.clamp(2, 1 << 16) as usize;
                let mut vertices = Vec::new();
                while let (Some((x, y)), Some(color)) = (point(&mut bits), colors(&mut bits)) {
                    vertices.push(Vertex { x, y, color });
                }
                for y in 1..vertices.len() / columns {
                    for x in 1..columns {
                        let v = |x: usize, y: usize| &vertices[y * columns + x];
                        triangle(v(x - 1, y - 1), v(x, y - 1), v(x - 1, y));
                        triangle(v(x, y - 1), v(x - 1, y), v(x, y));
                    }
                }
            } else {
                let inner = if kind == 7 { 4 } else { 0 };
                // Boundary points in stream order, and the four corner colours.
                let mut edge: Vec<(f32, f32)> = Vec::new();
                let mut corner: Vec<Vec<f64>> = Vec::new();
                loop {
                    let Some(f) = bits.read(flag) else { break };
                    let f = (f * ((1u64 << flag) - 1) as f64).round() as usize & 3;
                    let (mut p, mut c) = (Vec::new(), Vec::new());
                    if f > 0 && edge.len() >= 12 {
                        p.extend((0..4).map(|i| edge[(f * 3 + i) % 12]));
                        c.extend([corner[f].clone(), corner[(f + 1) % 4].clone()]);
                    }
                    let mut ok = true;
                    while p.len() < 12 + inner && ok {
                        point(&mut bits).map_or_else(|| ok = false, |v| p.push(v));
                    }
                    while c.len() < 4 && ok {
                        colors(&mut bits).map_or_else(|| ok = false, |v| c.push(v));
                    }
                    if !ok {
                        break;
                    }
                    bits.align();
                    patch(&p, &c, &mut triangle);
                    (edge, corner) = (p, c);
                }
            }
        }
        _ => {
            warn("unknown shading type");
            return None;
        }
    }
    Some(map)
}

/// Splits a Coons or tensor patch into triangles.
fn patch(p: &[(f32, f32)], c: &[Vec<f64>], triangle: &mut dyn FnMut(&Vertex, &Vertex, &Vertex)) {
    // Rows of the control net, going up the first side.
    let mut net = [[(0f32, 0f32); 4]; 4];
    for (i, (row, column)) in
        [(0, 0), (0, 1), (0, 2), (0, 3), (1, 3), (2, 3), (3, 3), (3, 2), (3, 1), (3, 0), (2, 0), (1, 0)].iter().enumerate()
    {
        net[*row][*column] = p[i];
    }
    if p.len() == 16 {
        (net[1][1], net[1][2], net[2][2], net[2][1]) = (p[12], p[13], p[14], p[15]);
    } else {
        let n = net;
        let get = |f: fn((f32, f32)) -> f32, r: usize, c: usize| {
            // The inner point nearest corner (r, c), as the Coons formula gives it.
            let (ro, co) = (3 - r, 3 - c);
            let (ri, ci) = (if r == 0 { 1 } else { 2 }, if c == 0 { 1 } else { 2 });
            (-4.0 * f(n[r][c]) + 6.0 * (f(n[r][ci]) + f(n[ri][c])) - 2.0 * (f(n[r][co]) + f(n[ro][c]))
                + 3.0 * (f(n[ro][ci]) + f(n[ri][co]))
                - f(n[ro][co]))
                / 9.0
        };
        for (r, c) in [(0, 0), (0, 3), (3, 0), (3, 3)] {
            let (ri, ci) = (if r == 0 { 1 } else { 2 }, if c == 0 { 1 } else { 2 });
            net[ri][ci] = (get(|p| p.0, r, c), get(|p| p.1, r, c));
        }
    }
    let curve = |t: f32| {
        let s = 1.0 - t;
        [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t]
    };
    const STEPS: usize = 12;
    let grid: Vec<Vertex> = (0..=STEPS)
        .flat_map(|i| (0..=STEPS).map(move |j| (i, j)))
        .map(|(i, j)| {
            let (u, v) = (i as f32 / STEPS as f32, j as f32 / STEPS as f32);
            let (bu, bv) = (curve(u), curve(v));
            let (mut x, mut y) = (0.0, 0.0);
            for r in 0..4 {
                for c in 0..4 {
                    x += net[r][c].0 * bu[r] * bv[c];
                    y += net[r][c].1 * bu[r] * bv[c];
                }
            }
            let first = mix(&c[0], &c[1], v as f64);
            let last = mix(&c[3], &c[2], v as f64);
            Vertex { x, y, color: mix(&first, &last, u as f64) }
        })
        .collect();
    let row = STEPS + 1;
    for i in 0..STEPS {
        for j in 0..STEPS {
            let at = i * row + j;
            triangle(&grid[at], &grid[at + 1], &grid[at + row]);
            triangle(&grid[at + 1], &grid[at + row], &grid[at + row + 1]);
        }
    }
}

fn fill_triangle(map: &mut Pixmap, v: [&Vertex; 3], color: &dyn Fn(&[f64]) -> [u8; 4]) {
    let (w, h) = (map.width() as f32, map.height() as f32);
    let [a, b, c] = v;
    let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
    if area == 0.0 || !area.is_finite() {
        return;
    }
    let low = |f: fn(&Vertex) -> f32| v.iter().map(|v| f(v)).fold(f32::MAX, f32::min);
    let high = |f: fn(&Vertex) -> f32| v.iter().map(|v| f(v)).fold(f32::MIN, f32::max);
    let (x0, x1) = (low(|v| v.x).floor().clamp(0.0, w), high(|v| v.x).ceil().clamp(0.0, w));
    let (y0, y1) = (low(|v| v.y).floor().clamp(0.0, h), high(|v| v.y).ceil().clamp(0.0, h));
    // Overlap neighbours slightly, so no gaps show between triangles.
    let slack = -0.5 * (x1 - x0).max(y1 - y0) / area.abs();
    let slack = slack.max(-0.5);
    for y in y0 as u32..y1 as u32 {
        for x in x0 as u32..x1 as u32 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let wb = ((px - a.x) * (c.y - a.y) - (c.x - a.x) * (py - a.y)) / area;
            let wc = ((b.x - a.x) * (py - a.y) - (px - a.x) * (b.y - a.y)) / area;
            let wa = 1.0 - wb - wc;
            if wa < slack || wb < slack || wc < slack {
                continue;
            }
            let value: Vec<f64> = (0..a.color.len())
                .map(|i| a.color[i] * wa as f64 + b.color[i] * wb as f64 + c.color[i] * wc as f64)
                .collect();
            let at = ((y * map.width() + x) * 4) as usize;
            map.data_mut()[at..at + 4].copy_from_slice(&color(&value));
        }
    }
}
