//! EMF, the newer format, with numbers of 32 bits. Follows [MS-EMF] by Microsoft.
use super::player::{Brush, Object, Part, Pen, Player, Point, decode, family, outlines};
use super::{Bytes, Dash, Filling, Font, Matrix, Metafile, Mix, moved};
use krilla::paint::LineCap;
use std::collections::HashMap;
use std::rc::Rc;

struct Reader {
    player: Player,
    objects: HashMap<u32, Object>,
}

pub fn read(data: &[u8]) -> Option<Metafile> {
    let file = Bytes(data);
    let four = |at: usize| Some([file.i32(at)?, file.i32(at + 4)?, file.i32(at + 8)?, file.i32(at + 12)?]);
    let (bounds, frame, screen) = (four(8)?, four(24)?, four(72)?);
    // How large a millimetre is on the screen that the picture was made for. The newer files say it more exactly,
    // unless their header ends earlier and the name of the picture is there.
    let mut millimetre = (screen[0] / screen[2], screen[1] / screen[3]);
    if file.u32(4)? >= 108
        && !(1..108).contains(&file.u32(64)?)
        && let (Some(w), Some(h)) = (file.i32(100).filter(|v| *v > 0.0), file.i32(104).filter(|v| *v > 0.0))
    {
        millimetre = (screen[0] * 1000.0 / w, screen[1] * 1000.0 / h);
    }
    if ![millimetre.0, millimetre.1].iter().all(|v| v.is_finite() && *v > 0.0) {
        millimetre = (96.0 / 25.4, 96.0 / 25.4);
    }
    let size = |[l, t, r, b]: [f64; 4]| (r > l && b > t).then_some([l, t, r - l, b - t]);
    // The frame is in hundredths of a millimetre.
    let (x, y) = (millimetre.0 / 100.0, millimetre.1 / 100.0);
    let area = size([frame[0] * x, frame[1] * y, frame[2] * x, frame[3] * y]);
    let area = area.or(size([bounds[0], bounds[1], bounds[2] + 1.0, bounds[3] + 1.0]));
    let points = size(frame).map(|[_, _, w, h]| [w / 2540.0 * 72.0, h / 2540.0 * 72.0]);

    let mut reader = Reader { player: Player::new(), objects: HashMap::new() };
    reader.player.millimetre = millimetre;
    let mut at = file.u32(4)? as usize;
    while let (Some(kind), Some(length)) = (file.u32(at), file.u32(at + 4)) {
        let Some(record) = file.part(at, length as usize).filter(|r| r.len() >= 8 && kind != 14) else { break };
        if reader.player.full() {
            break;
        }
        // One that is damaged is left out.
        let _ = reader.record(kind, Bytes(record));
        at += length as usize;
    }
    reader.player.finish(area, points)
}

/// The objects that are always there.
fn stock(number: u32) -> Option<Object> {
    let solid = |v: u8| Some(Object::Brush(Brush::Solid([v; 3])));
    let font = |name: &str| {
        let name = name.to_string();
        Some(Object::Font(Rc::new(Font { name, height: -12.0, turn: 0.0, bold: false, italic: false, underline: false, strike: false, charset: 0 })))
    };
    match number {
        0 | 18 => solid(255),
        1 => solid(192),
        2 => solid(128),
        3 => solid(64),
        4 => solid(0),
        5 => Some(Object::Brush(Brush::Nothing)),
        6 => Some(Object::Pen(Some(Pen { color: [255; 3], ..Pen::BLACK }))),
        7 | 19 => Some(Object::Pen(Some(Pen::BLACK))),
        8 => Some(Object::Pen(None)),
        10 | 11 | 16 => font("Courier New"),
        12..=14 | 17 => font("Arial"),
        _ => None,
    }
}

impl Reader {
    fn object(&self, number: u32) -> Option<Object> {
        if number & 0x8000_0000 != 0 { stock(number & 0xff) } else { self.objects.get(&number).cloned() }
    }

    fn record(&mut self, kind: u32, record: Bytes) -> Option<()> {
        let player = &mut self.player;
        // Everything here goes by the number of bytes before it.
        let (n, long) = (|at: usize| record.i32(at), |at: usize| record.u32(at));
        let point = |at: usize| Some((n(at)?, n(at + 4)?));
        let area = |at: usize| Some([n(at)?, n(at + 4)?, n(at + 8)?, n(at + 12)?]);
        let matrix = |at: usize| {
            let v = |i: usize| record.f32(at + i * 4).map(|v| v.clamp(-1e9, 1e9));
            Some(Matrix([v(0)?, v(1)?, v(2)?, v(3)?, v(4)?, v(5)?]))
        };
        // Points with numbers of 16 or 32 bits.
        let points = |at: usize, count: usize, short: bool| {
            let all = Bytes(record.part(at, count.checked_mul(if short { 4 } else { 8 })?)?);
            let one = |i: usize| if short { Some((all.i16(i * 4)?, all.i16(i * 4 + 2)?)) } else { Some((all.i32(i * 8)?, all.i32(i * 8 + 4)?)) };
            Some((0..count).filter_map(one).collect::<Vec<Point>>())
        };
        let state = &mut player.state;
        match kind {
            2..=6 | 85..=89 => {
                let all = points(28, long(24)? as usize, kind > 80)?;
                match kind {
                    2 | 85 => player.beziers(&all),
                    3 | 86 => player.polygons(&[all], true),
                    4 | 87 => player.polygons(&[all], false),
                    5 | 88 => player.beziers_to(&all),
                    _ => player.lines_to(&all),
                }
            }
            7 | 8 | 90 | 91 => {
                let count = long(24)? as usize;
                let short = kind > 80;
                let mut at = 32usize.checked_add(count.checked_mul(4)?)?;
                let mut all = vec![];
                for i in 0..count {
                    let length = long(32 + i * 4)? as usize;
                    all.push(points(at, length, short)?);
                    at += length * if short { 4 } else { 8 };
                }
                player.polygons(&all, matches!(kind, 8 | 91));
            }
            56 | 92 => {
                let (count, short) = (long(24)? as usize, kind == 92);
                let all = points(28, count, short)?;
                let kinds = record.part(28 + count * if short { 4 } else { 8 }, count)?;
                let mut i = 0;
                while let (Some(p), Some(kind)) = (all.get(i), kinds.get(i)) {
                    let mut last = *kind;
                    match kind & 6 {
                        6 => player.move_to(*p),
                        4 if i + 3 <= count => {
                            player.beziers_to(&all[i..i + 3]);
                            last = kinds[i + 2];
                            i += 2;
                        }
                        _ => player.lines_to(&[*p]),
                    }
                    if last & 1 != 0 {
                        player.close();
                    }
                    i += 1;
                }
            }
            9 => (state.window[2], state.window[3]) = point(8)?,
            10 => (state.window[0], state.window[1]) = point(8)?,
            11 => (state.viewport[2], state.viewport[3]) = point(8)?,
            12 => (state.viewport[0], state.viewport[1]) = point(8)?,
            31 => Player::scale(&mut state.viewport, area(8)?),
            32 => Player::scale(&mut state.window, area(8)?),
            17 => state.mode = long(8)?,
            18 => state.opaque = long(8)? == 2,
            19 => state.even_odd = long(8)? != 2,
            20 => state.rop = long(8)?,
            22 => state.align = long(8)?,
            24 => player.state.text_color = player.color(long(8)?),
            25 => player.state.back_color = player.color(long(8)?),
            57 => state.clockwise = long(8)? == 2,
            58 => state.miter = (long(8)? as f32).clamp(1.0, 1000.0),
            35 => state.world = matrix(8)?,
            36 => {
                state.world = match long(32)? {
                    1 => Matrix::SAME,
                    2 => matrix(8)?.then(&state.world),
                    3 => state.world.then(&matrix(8)?),
                    4 => matrix(8)?,
                    _ => return None,
                };
                // Growing without end would make numbers that are none.
                if !state.world.0.iter().all(|v| v.is_finite() && v.abs() < 1e12) {
                    state.world = Matrix::SAME;
                }
            }
            33 => player.save(),
            34 => player.restore(n(8)?),

            27 => player.move_to(point(8)?),
            54 => player.lines_to(&[point(8)?]),
            15 => {
                let ((x, y), color) = (point(8)?, player.color(long(16)?));
                let steps = moved(&outlines(&[[x, y, x + 1.0, y + 1.0]]), &player.map());
                player.show_as(steps, Some(Filling::Solid(color)), None, Mix::Over);
            }
            41 => player.swing(point(8)?, n(16)?, record.f32(20)?, record.f32(24)?),
            42 => player.ellipse(area(8)?),
            43 => player.rectangle(area(8)?),
            44 => player.rounded(area(8)?, point(24)?),
            45 => player.part(area(8)?, point(24)?, point(32)?, Part::Line),
            46 => player.part(area(8)?, point(24)?, point(32)?, Part::Chord),
            47 => player.part(area(8)?, point(24)?, point(32)?, Part::Pie),
            55 => player.part(area(8)?, point(24)?, point(32)?, Part::Joined),

            59 => player.begin_path(),
            60 => player.end_path(),
            61 => player.close(),
            62 => player.use_path(true, false),
            63 => player.use_path(true, true),
            64 => player.use_path(false, true),
            67 => player.clip_to_path(long(8)?),
            68 => player.drop_path(),
            26 => player.move_clip(point(8)?),
            29 => player.clip_to_rect(area(8)?, 4),
            30 => player.clip_to_rect(area(8)?, 1),
            75 => {
                let (length, how) = (long(8)? as usize, long(12)?);
                if length == 0 {
                    player.clip_to(None, how);
                } else {
                    player.clip_to(Some(&region(record.part(16, length)?)?), how);
                }
            }
            71 | 74 => {
                let from = if kind == 71 { 32 } else { 28 };
                let rects = region(record.part(from, long(24)? as usize)?)?;
                let brush = if kind == 71 { self.objects.get(&long(28)?).cloned() } else { None };
                let brush = if let Some(Object::Brush(brush)) = brush { brush } else { player.state.brush.clone() };
                // Its rectangles never overlap, so any way to fill them does.
                player.show(moved(&outlines(&rects), &player.map()), player.filling_of(&brush), None);
            }

            37 | 48 => {
                let object = self.object(long(8)?)?;
                self.player.select(&object);
            }
            40 => {
                self.objects.remove(&long(8)?);
            }
            38 => {
                let pen = Pen::new(long(12)?, n(16)?, player.color(long(24)?));
                self.objects.insert(long(8)?, Object::Pen(pen));
            }
            95 => {
                let (style, width) = (long(28)?, n(32)?);
                let color = if matches!(long(36)?, 0 | 2) { player.color(long(40)?) } else { [0; 3] };
                let mut pen = if long(36)? == 1 { None } else { Pen::new(style, width, color) };
                if let Some(pen) = &mut pen {
                    let geometric = style & 0x10000 != 0;
                    if style & 15 == 7 {
                        let scale = if geometric { player.map().area().abs().sqrt() } else { 1.0 };
                        let count = (long(48)? as usize).min(16);
                        pen.dash = Dash::Own(Rc::new((0..count).map_while(|i| Some((n(52 + i * 4)? * scale) as f32)).collect()));
                    }
                    // Lines that do not grow with the picture are as thin as can be.
                    if !geometric {
                        (pen.width, pen.cap) = (0.0, LineCap::Butt);
                    }
                }
                self.objects.insert(long(8)?, Object::Pen(pen));
            }
            39 => {
                let color = player.color(long(16)?);
                let brush = match long(12)? {
                    0 => Brush::Solid(color),
                    2 => Brush::Hatch(long(20)?, color),
                    _ => Brush::Nothing,
                };
                self.objects.insert(long(8)?, Object::Brush(brush));
            }
            93 | 94 => {
                let info = record.part(long(16)? as usize, long(20)? as usize)?;
                let bits = record.part(long(24)? as usize, long(28)? as usize)?;
                let (front, back) = (player.state.text_color, player.state.back_color);
                let mut pixels = player.bitmap(info, Some(bits), long(12)?)?.pixels.opaque();
                if kind == 93 {
                    pixels.each(|p| {
                        let [r, g, b] = if p[0] > 127 { back } else { front };
                        *p = [r, g, b, 255];
                    });
                }
                self.objects.insert(long(8)?, Object::Brush(Brush::Tiles(pixels.image())));
            }
            49 => {
                let count = record.u16(14)? as usize;
                let palette = (0..count).map_while(|i| record.get::<3>(16 + i * 4)).collect();
                self.objects.insert(long(8)?, Object::Palette(Rc::new(palette)));
            }
            82 => {
                let byte = |i: usize| record.u8(32 + i);
                let name: Vec<u16> = (0..32).map_while(|i| record.u16(40 + i * 2)).take_while(|c| *c != 0).collect();
                let font = Font {
                    name: family(&String::from_utf16_lossy(&name)),
                    height: Some(n(12)?).filter(|v| *v != 0.0).unwrap_or(-12.0),
                    turn: n(20)?,
                    bold: n(28)? >= 600.0,
                    italic: byte(0)? != 0,
                    underline: byte(1)? != 0,
                    strike: byte(2)? != 0,
                    charset: byte(3)?,
                };
                self.objects.insert(long(8)?, Object::Font(Rc::new(font)));
            }

            83 | 84 => self.text(record, 36, kind == 84)?,
            96 | 97 => {
                for i in 0..long(36)? as usize {
                    self.text(record, 40 + i * 40, kind == 97)?;
                }
            }
            108 => {
                let (at, count, options) = (point(8)?, long(16)? as usize, long(20)?);
                let (area, from) = if options & 0x100 == 0 { (Some(area(36)?), 52) } else { (None, 36) };
                let text = letters(record, from, count, options & 0x200 == 0)?;
                player.text(at, &text, None, options, area);
            }

            76 | 77 | 78 | 114 | 116 => self.blit(kind, record)?,
            79 => {
                // Three corners of where it goes. The fourth is opposite of the first.
                let [(x, y), (x1, y1), (x2, y2)] = [point(24)?, point(32)?, point(40)?];
                let to = Matrix([x1 - x, y1 - y, x2 - x, y2 - y, x, y]);
                let dib = self.bitmap(record, 96, long(92)?)?;
                self.player.picture(dib.pixels.opaque(), area(48)?, to, 0x00cc_0020);
            }
            80 | 81 => {
                let ([x, y], mut from) = ([n(24)?, n(28)?], area(32)?);
                let ([w, h], rop) = if kind == 81 { ([n(72)?, n(76)?], long(68)?) } else { ([from[2], from[3]], 0x00cc_0020) };
                if long(52)? == 0 {
                    player.pattern([x, y, w, h], rop);
                    return Some(());
                }
                let dib = self.bitmap(record, 48, long(64)?)?;
                if dib.upwards {
                    // Here rows count from the lowest.
                    from[1] = dib.pixels.height as f64 - from[1] - from[3];
                }
                self.player.picture(dib.pixels.opaque(), from, Matrix([w, 0.0, 0.0, h, x, y]), rop);
            }
            118 => {
                let (corners, count, how) = (long(24)? as usize, long(28)? as usize, long(32)?);
                let after = 36usize.checked_add(corners.checked_mul(16)?)?;
                let corner = |i: usize| {
                    let at = 36 + (long(i)? as usize).checked_mul(16).filter(|at| *at < corners * 16)?;
                    let color = [record.u16(at + 8)?, record.u16(at + 10)?, record.u16(at + 12)?].map(|v| (v >> 8) as u8);
                    Some((point(at)?, color))
                };
                let map = player.map();
                let place = |p: Point| {
                    let (x, y) = map.apply(p);
                    (x as f32, y as f32)
                };
                for i in 0..count {
                    if how == 2 {
                        // Triangles get one colour, the one in their middle.
                        let at = after + i * 12;
                        let all = [corner(at)?, corner(at + 4)?, corner(at + 8)?];
                        let color = std::array::from_fn(|i| (all.iter().map(|c| c.1[i] as u32).sum::<u32>() / 3) as u8);
                        let [a, b, c] = all.map(|c| place(c.0));
                        use crate::drawing::geometry::Step;
                        let steps = vec![Step::Move(a), Step::Line(b), Step::Line(c), Step::Close];
                        player.show_as(steps, Some(Filling::Solid(color)), None, Mix::Over);
                    } else {
                        let ((a, from), (b, to)) = (corner(after + i * 8)?, corner(after + i * 8 + 4)?);
                        let end = if how == 0 { (b.0, a.1) } else { (a.0, b.1) };
                        let fill = Filling::Gradient(place(a), place(end), [from, to]);
                        player.show_as(moved(&outlines(&[[a.0, a.1, b.0, b.1]]), &map), Some(fill), None, Mix::Over);
                    }
                }
            }
            _ => {}
        }
        Some(())
    }

    /// Reads a bitmap, given where the record says where its header and its pixels are.
    fn bitmap(&mut self, record: Bytes, at: usize, usage: u32) -> Option<super::dib::Dib> {
        let part = |at: usize| record.part(record.u32(at)? as usize, record.u32(at + 4)? as usize);
        self.player.bitmap(part(at)?, Some(part(at + 8)?), usage)
    }

    /// The commands that copy from another picture, which all start in the same way.
    fn blit(&mut self, kind: u32, record: Bytes) -> Option<()> {
        let (n, long) = (|at: usize| record.i32(at), |at: usize| record.u32(at));
        let [x, y, w, h] = [n(24)?, n(28)?, n(32)?, n(36)?];
        let mut rop = long(40)?;
        if long(88)? == 0 {
            self.player.pattern([x, y, w, h], rop);
            return Some(());
        }
        let mut pixels = self.bitmap(record, 84, long(80)?)?.pixels;
        let (left, top) = (n(44)?, n(48)?);
        let (width, height) = (pixels.width as f64, pixels.height as f64);
        let mut from = [left, top, w, h];
        if matches!(kind, 77 | 114 | 116) {
            (from[2], from[3]) = (n(100)?, n(104)?);
        } else if left + w > width || top + h > height || w < 0.0 || h < 0.0 {
            // The size is in units that are not pixels then, so all of it is meant.
            (from[2], from[3]) = (width - left, height - top);
        }
        match kind {
            114 => {
                // How opaque all of it is, and whether each pixel says so too. Those have been made darker already.
                let (all, each) = ((rop >> 16 & 0xff) as u16, rop >> 24 & 1 != 0);
                pixels.each(|p| {
                    let own = if each { p[3] as u16 } else { 255 };
                    if own > 0 {
                        (0..3).for_each(|i| p[i] = (p[i] as u16 * 255 / own).min(255) as u8);
                    }
                    p[3] = (own * all / 255) as u8;
                });
                rop = 0x00cc_0020;
            }
            116 => {
                let clear = self.player.color(rop);
                pixels.each(|p| p[3] = if p[..3] == clear { 0 } else { 255 });
                rop = 0x00cc_0020;
            }
            _ => pixels = pixels.opaque(),
        }
        if kind == 78 {
            rop = 0x00cc_0020;
            // Only where the mask is white. One of another size is not followed.
            let mask = if long(116)? == 0 { None } else { self.bitmap(record, 112, long(108)?) };
            if let Some(mask) = mask.map(|m| m.pixels).filter(|m| (m.width, m.height) == (pixels.width, pixels.height)) {
                let mut mask = mask.data.as_chunks::<4>().0.iter();
                pixels.each(|p| p[3] = mask.next().map_or(255, |m| m[1]));
            }
        }
        self.player.picture(pixels, from, Matrix([w, 0.0, 0.0, h, x, y]), rop);
        Some(())
    }

    fn text(&mut self, record: Bytes, at: usize, wide: bool) -> Option<()> {
        let (n, long) = (|i: usize| record.i32(at + i), |i: usize| record.u32(at + i));
        let (count, options) = (long(8)? as usize, long(16)?);
        // The numbers of glyphs say nothing without the very same font.
        if options & 0x10 != 0 && count > 0 {
            return None;
        }
        let area = (options & 6 != 0).then_some([n(20)?, n(24)?, n(28)?, n(32)?]);
        let text = if wide {
            letters(record, long(12)? as usize, count, true)?
        } else {
            decode(record.part(long(12)? as usize, count)?, self.player.state.font.charset)
        };
        // There can be distances to the right and up in turns.
        let (from, each) = (long(36)? as usize, if options & 0x2000 != 0 { 8 } else { 4 });
        let advances: Option<Vec<f64>> = (from > 0).then(|| (0..count).map(|i| record.i32(from.checked_add(i * each)?)).collect()).flatten();
        // A character that takes two numbers has its distance at the first.
        let advances = advances.map(|all| {
            let mut all = all.into_iter();
            text.chars().map(|c| if wide { all.by_ref().take(c.len_utf16()).sum() } else { all.next().unwrap_or(0.0) }).collect()
        });
        self.player.text((n(0)?, n(4)?), &text, advances, options, area);
        Some(())
    }
}

fn letters(record: Bytes, at: usize, count: usize, wide: bool) -> Option<String> {
    let bytes = record.part(at, if wide { count.checked_mul(2)? } else { count })?;
    if !wide {
        return Some(bytes.iter().map(|b| *b as char).collect());
    }
    let all: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    Some(String::from_utf16_lossy(&all))
}

/// The rectangles of a region.
fn region(data: &[u8]) -> Option<Vec<[f64; 4]>> {
    let data = Bytes(data);
    let (from, count) = (data.u32(0)? as usize, data.u32(8)? as usize);
    let all = data.0.get(from..)?.as_chunks::<16>().0;
    Some(all.iter().take(count).filter_map(|r| Some([Bytes(r).i32(0)?, Bytes(r).i32(4)?, Bytes(r).i32(8)?, Bytes(r).i32(12)?])).collect())
}
