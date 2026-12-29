//! WMF, the older format, with numbers of 16 bits. Follows [MS-WMF] by Microsoft.
//!
//! The window that a file sets always fills the whole picture, so what it says about the viewport is not needed.
use super::player::{Brush, Object, Part, Pen, Player, Point, decode, family};
use super::{Bytes, Font, Matrix, Metafile};
use std::collections::BTreeSet;
use std::rc::Rc;

struct Reader {
    player: Player,
    objects: Vec<Object>,
    /// The numbers of objects that were deleted, of which the lowest is used next.
    free: BTreeSet<usize>,
}

pub fn read(data: &[u8]) -> Option<Metafile> {
    let file = Bytes(data);
    // Most files start with a header that says where the picture is and how large.
    let placed = file.u32(0)? == 0x9ac6_cdd7;
    let start = if placed { 22 } else { 0 };
    if !matches!(file.u16(start)?, 1 | 2) || file.u16(start + 2)? != 9 {
        return None;
    }
    let mut bounds = None;
    let mut size = None;
    if placed {
        let [l, t, r, b] = [file.i16(6)?, file.i16(8)?, file.i16(10)?, file.i16(12)?];
        let inch = file.u16(14).filter(|v| *v > 0).unwrap_or(1440) as f64;
        if l != r && t != b {
            bounds = Some([l, t, r - l, b - t]);
            size = Some([(r - l).abs() / inch * 72.0, (b - t).abs() / inch * 72.0]);
        }
    }
    let records = || {
        let mut at = start + 18;
        std::iter::from_fn(move || {
            let length = (file.u32(at)? as usize).checked_mul(2).filter(|l| *l >= 6)?;
            let kind = file.u16(at + 4)?;
            let record = file.part(at, length)?;
            at += length;
            (kind != 0).then_some((kind, record))
        })
    };
    let window = records().find(|(kind, _)| *kind == 0x020c).and_then(|(_, r)| Some((Bytes(r).i16(8)?, Bytes(r).i16(6)?)));
    let window = window.filter(|(w, h)| *w != 0.0 && *h != 0.0);
    // The list is in units that are about those of the file, as these are fine enough.
    let area = match (window, bounds) {
        (Some((w, h)), _) => Some([w.abs(), h.abs()]),
        (_, Some([_, _, w, h])) => Some([w.abs(), h.abs()]),
        _ => None,
    };
    let mut player = Player::new();
    player.state.mode = 8;
    if let Some([w, h]) = area {
        player.state.viewport = [0.0, 0.0, w, h];
        player.state.window = bounds.unwrap_or(player.state.viewport);
    }
    let mut reader = Reader { player, objects: vec![], free: BTreeSet::new() };
    for (kind, record) in records() {
        if reader.player.full() {
            break;
        }
        // One that is damaged is left out.
        let _ = reader.record(kind, Bytes(record));
    }
    reader.player.finish(area.map(|[w, h]| [0.0, 0.0, w, h]), size)
}

impl Reader {
    fn add(&mut self, object: Option<Object>) {
        // Those that can not be read have a number too.
        let object = object.unwrap_or(Object::Other);
        match self.free.pop_first() {
            Some(index) => self.objects[index] = object,
            None => self.objects.push(object),
        }
    }

    fn record(&mut self, kind: u16, record: Bytes) -> Option<()> {
        let player = &mut self.player;
        // Numbers and points by how many numbers are before them. The y of a point nearly always comes first.
        let n = |i: usize| record.i16(6 + i * 2);
        let word = |i: usize| record.u16(6 + i * 2).map(u32::from);
        let long = |i: usize| record.u32(6 + i * 2);
        let point = |i: usize| Some((n(i + 1)?, n(i)?));
        let area = |i: usize| Some([n(i + 3)?, n(i + 2)?, n(i + 1)?, n(i)?]);
        let points = |from: usize, count: usize| {
            let all = record.part(6 + from * 2, count * 4)?;
            Some((0..count).filter_map(|i| Some((Bytes(all).i16(i * 4)?, Bytes(all).i16(i * 4 + 2)?))).collect::<Vec<Point>>())
        };
        match kind {
            0x001e => player.save(),
            0x0127 => player.restore(n(0)?),
            0x0102 => player.state.opaque = word(0)? == 2,
            0x0104 => player.state.rop = word(0)?,
            0x0106 => player.state.even_odd = word(0)? != 2,
            0x012e => player.state.align = word(0)?,
            0x0201 => player.state.back_color = player.color(long(0)?),
            0x0209 => player.state.text_color = player.color(long(0)?),
            0x020b => (player.state.window[0], player.state.window[1]) = point(0)?,
            0x020c => {
                let (w, h) = point(0)?;
                if w != 0.0 && h != 0.0 {
                    (player.state.window[2], player.state.window[3]) = (w, h);
                }
            }
            0x020f => {
                let (x, y) = point(0)?;
                player.state.window[0] += x;
                player.state.window[1] += y;
            }
            0x0410 => Player::scale(&mut player.state.window, [n(3)?, n(2)?, n(1)?, n(0)?]),
            0x0213 => player.lines_to(&[point(0)?]),
            0x0214 => player.move_to(point(0)?),
            0x0415 => player.clip_to_rect(area(0)?, 4),
            0x0416 => player.clip_to_rect(area(0)?, 1),
            0x0220 => player.move_clip(point(0)?),
            0x0324 | 0x0325 => player.polygons(&[points(1, word(0)? as usize)?], kind == 0x0324),
            0x0538 => {
                let count = word(0)? as usize;
                let mut from = 1 + count;
                let mut all = vec![];
                for i in 0..count {
                    let length = word(1 + i)? as usize;
                    all.push(points(from, length)?);
                    from += length * 2;
                }
                player.polygons(&all, true);
            }
            0x0418 => player.ellipse(area(0)?),
            0x041b => player.rectangle(area(0)?),
            0x061c => player.rounded(area(2)?, point(0)?),
            0x0817 => player.part(area(4)?, point(2)?, point(0)?, Part::Line),
            0x081a => player.part(area(4)?, point(2)?, point(0)?, Part::Pie),
            0x0830 => player.part(area(4)?, point(2)?, point(0)?, Part::Chord),
            0x0521 => {
                let length = word(0)? as usize;
                let text = record.part(8, length)?;
                let text = decode(text, player.state.font.charset);
                player.text(point(1 + length.div_ceil(2))?, &text, None, 0, None);
            }
            0x0a32 => {
                let (length, options) = (word(2)? as usize, word(3)?);
                let area = if options & 6 != 0 { Some([n(4)?, n(5)?, n(6)?, n(7)?]) } else { None };
                let from = if area.is_some() { 8 } else { 4 };
                let text = decode(record.part(6 + from * 2, length)?, player.state.font.charset);
                let from = from + length.div_ceil(2);
                let advances = (0..length).map(|i| n(from + i)).collect::<Option<Vec<f64>>>();
                player.text(point(0)?, &text, advances, options, area);
            }
            0x061d => player.pattern([n(5)?, n(4)?, n(3)?, n(2)?], long(0)?),
            0x041f => {
                let ([x, y], color) = ([n(3)?, n(2)?], player.color(long(0)?));
                let steps = super::player::outlines(&[[x, y, x + 1.0, y + 1.0]]);
                let steps = super::moved(&steps, &player.map());
                player.show_as(steps, Some(super::Filling::Solid(color)), None, super::Mix::Over);
            }
            // Pictures, with the numbers of what comes before the bitmap: where from, how large there, where to, and how large there.
            // Without a bitmap there is one number that says nothing, and only the brush is used.
            0x0940 if record.0.len() == 6 + 9 * 2 => player.pattern([n(8)?, n(7)?, n(6)?, n(5)?], long(0)?),
            0x0940 => self.picture(record, 8, [3, 2, 5, 4], [7, 6, 5, 4], 0)?,
            0x0b41 if record.0.len() == 6 + 11 * 2 => player.pattern([n(10)?, n(9)?, n(8)?, n(7)?], long(0)?),
            0x0b41 => self.picture(record, 10, [5, 4, 3, 2], [9, 8, 7, 6], 0)?,
            0x0f43 => self.picture(record, 11, [6, 5, 4, 3], [10, 9, 8, 7], word(2)?)?,
            0x0d33 => self.picture(record, 9, [4, 3, 6, 5], [8, 7, 6, 5], word(0)?)?,
            0x0228 | 0x012b => {
                let Object::Region(rects) = self.objects.get(word(0)? as usize)?.clone() else { return None };
                let brush = match self.objects.get(word(1).unwrap_or(0) as usize) {
                    Some(Object::Brush(brush)) if kind == 0x0228 => brush.clone(),
                    _ => player.state.brush.clone(),
                };
                let steps = super::moved(&super::player::outlines(&rects), &player.map());
                player.show(steps, player.filling_of(&brush), None);
            }
            0x012c => match self.objects.get(word(0)? as usize) {
                Some(Object::Region(rects)) => {
                    let map = player.map();
                    let rects: Vec<[f64; 4]> = rects
                        .iter()
                        .map(|[l, t, r, b]| {
                            let ((l, t), (r, b)) = (map.apply((*l, *t)), map.apply((*r, *b)));
                            [l, t, r, b]
                        })
                        .collect();
                    player.clip_to(Some(&rects), 5);
                }
                _ => player.clip_to(None, 5),
            },
            0x012d => player.select(self.objects.get(word(0)? as usize)?),
            0x0234 => player.select(self.objects.get(word(0)? as usize)?),
            0x01f0 => {
                let index = word(0)? as usize;
                *self.objects.get_mut(index)? = Object::Other;
                self.free.insert(index);
            }
            0x02fa => {
                let pen = || Some(Object::Pen(Pen::new(word(0)?, n(1)?, player.color(long(3)?))));
                let pen = pen();
                self.add(pen);
            }
            0x02fb => {
                let font = font(record);
                self.add(font);
            }
            0x02fc => {
                let brush = || {
                    let color = player.color(long(1)?);
                    Some(Object::Brush(match word(0)? {
                        0 => Brush::Solid(color),
                        2 => Brush::Hatch(word(3)?, color),
                        _ => Brush::Nothing,
                    }))
                };
                let brush = brush();
                self.add(brush);
            }
            0x0142 => {
                let read = record.0.get(10..).and_then(|info| player.bitmap(info, None, word(1)?));
                self.add(read.map(|dib| Object::Brush(Brush::Tiles(dib.pixels.opaque().image()))));
            }
            0x00f7 => {
                let count = word(1).unwrap_or(0) as usize;
                let palette = (0..count).map_while(|i| record.get::<3>(10 + i * 4)).collect();
                self.add(Some(Object::Palette(Rc::new(palette))));
            }
            0x06ff => {
                let region = region(record);
                self.add(region);
            }
            0x01f9 | 0x02fd | 0x06fe => self.add(None),
            _ => {}
        }
        Some(())
    }

    /// Reads and shows a bitmap. `from` and `to` have the places of the left, top, width and height among the numbers of the record.
    fn picture(&mut self, record: Bytes, bitmap: usize, from: [usize; 4], to: [usize; 4], usage: u32) -> Option<()> {
        let [mut from, to] = [from, to].map(|all| all.map(|i| record.i16(6 + i * 2)));
        let to = [to[0]?, to[1]?, to[2]?, to[3]?];
        let dib = self.player.bitmap(record.0.get(6 + bitmap * 2..)?, None, usage)?;
        let kind = record.u16(4)?;
        if matches!(kind, 0x0f43 | 0x0d33) && dib.upwards {
            // These count from the lowest row.
            from[1] = Some(dib.pixels.height as f64 - from[1]? - from[3]?);
        }
        let rop = if kind == 0x0d33 { 0x00cc_0020 } else { record.u32(6)? };
        let from = [from[0]?, from[1]?, from[2]?, from[3]?];
        self.player.picture(dib.pixels.opaque(), from, Matrix([to[2], 0.0, 0.0, to[3], to[0], to[1]]), rop);
        Some(())
    }
}

fn font(record: Bytes) -> Option<Object> {
    let n = |i: usize| record.i16(6 + i * 2);
    let byte = |i: usize| record.u8(16 + i);
    let name = record.0.get(24..)?;
    let name = &name[..name.iter().position(|b| *b == 0).unwrap_or(name.len()).min(32)];
    let charset = byte(3)?;
    let name = decode(name, if charset == 2 { 0 } else { charset });
    Some(Object::Font(Rc::new(Font {
        name: family(&name),
        height: Some(n(0)?).filter(|v| *v != 0.0).unwrap_or(-12.0),
        turn: n(2)?,
        bold: n(4)? >= 600.0,
        italic: byte(0)? != 0,
        underline: byte(1)? != 0,
        strike: byte(2)? != 0,
        charset,
    })))
}

/// The rectangles of a region, which are kept as rows with the places where it starts and ends.
fn region(record: Bytes) -> Option<Object> {
    let word = |i: usize| record.u16(6 + i * 2);
    let rows = word(5)? as usize;
    let (mut at, mut rects) = (11, vec![]);
    for _ in 0..rows {
        let (count, top, bottom) = (word(at)? as usize, record.i16(6 + at * 2 + 2)?, record.i16(6 + at * 2 + 4)?);
        for i in 0..count / 2 {
            let from = 6 + (at + 3 + i * 2) * 2;
            rects.push([record.i16(from)?, top, record.i16(from + 2)?, bottom]);
        }
        at += 4 + count;
    }
    Some(Object::Region(Rc::new(rects)))
}
