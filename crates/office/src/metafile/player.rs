//! What the commands of WMF and EMF have in common: the state that they change, and the list that they fill.
use super::dib::{self, Pixels};
use super::{Area, Clip, Dash, Filling, Font, Item, Line, Matrix, Metafile, Mix, Placed, Words};
use crate::drawing::geometry::Step;
use crate::numbering::symbols;
use crate::theme::Rgb;
use krilla::paint::{LineCap, LineJoin};
use std::rc::Rc;

pub type Point = (f64, f64);

/// How many states can be saved within each other.
const MOST_SAVED: usize = 1000;

/// How many things a picture can have.
const MOST_ITEMS: usize = 1 << 20;

/// How many outlines one clipping area can be made of.
const MOST_AREAS: usize = 32;

#[derive(Clone, Debug)]
pub struct Pen {
    pub color: Rgb,
    /// As in the file, where 0 is the thinnest there is.
    pub width: f64,
    pub dash: Dash,
    pub cap: LineCap,
    pub join: LineJoin,
}

impl Pen {
    pub const BLACK: Pen = Pen { color: [0; 3], width: 0.0, dash: Dash::Usual(&[]), cap: LineCap::Round, join: LineJoin::Round };

    /// A pen from the bits that both formats use for its style, or nothing for the one that does not draw.
    pub fn new(style: u32, width: f64, color: Rgb) -> Option<Pen> {
        let dash: &[f32] = match style & 15 {
            5 => return None,
            1 => &[3.0, 1.0],
            2 => &[1.0, 1.0],
            3 => &[3.0, 1.0, 1.0, 1.0],
            4 => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            _ => &[],
        };
        let cap = match style & 0xf00 {
            // Round ends would fill the gaps.
            0 if dash.is_empty() => LineCap::Round,
            0x100 => LineCap::Square,
            _ => LineCap::Butt,
        };
        let join = match style & 0xf000 {
            0x1000 => LineJoin::Bevel,
            0x2000 => LineJoin::Miter,
            _ => LineJoin::Round,
        };
        Some(Pen { color, width: width.abs(), dash: Dash::Usual(dash), cap, join })
    }
}

#[derive(Clone, Debug)]
pub enum Brush {
    Nothing,
    Solid(Rgb),
    /// The number of a pattern of lines.
    Hatch(u32, Rgb),
    Tiles(krilla::image::Image),
}

/// What a file makes and then selects by its number.
#[derive(Clone, Debug)]
pub enum Object {
    Pen(Option<Pen>),
    Brush(Brush),
    Font(Rc<Font>),
    Palette(Rc<Vec<Rgb>>),
    Region(Rc<Vec<[f64; 4]>>),
    /// One that is not known, which still has a number.
    Other,
}

#[derive(Clone)]
pub struct State {
    /// Where the window and the viewport start, and how large they are.
    pub window: [f64; 4],
    pub viewport: [f64; 4],
    /// The mapping mode, with the numbers that Windows has for them.
    pub mode: u32,
    pub world: Matrix,
    pub pen: Option<Pen>,
    pub brush: Brush,
    pub font: Rc<Font>,
    pub palette: Rc<Vec<Rgb>>,
    pub text_color: Rgb,
    pub back_color: Rgb,
    /// Whether there is something behind text, and between the lines of a pattern.
    pub opaque: bool,
    pub align: u32,
    pub even_odd: bool,
    /// How lines and fills go together with what is below.
    pub rop: u32,
    pub miter: f32,
    /// Whether arcs go with the clock.
    pub clockwise: bool,
    pub at: Point,
    clip: Clip,
}

pub struct Player {
    pub state: State,
    saved: Vec<State>,
    items: Vec<Placed>,
    /// The path that is being made, and whether it goes on where it ended.
    path: Option<Vec<Step>>,
    drawing: bool,
    /// The last path that was made.
    made: Vec<Step>,
    /// The pixels of the last picture, if it was one that makes room for the next.
    hole: Option<Pixels>,
    /// How many pixels pictures can still have.
    pub left: u64,
    /// How large a millimetre is.
    pub millimetre: Point,
}

impl Player {
    pub fn new() -> Player {
        let font = Font { name: "Arial".into(), height: -12.0, turn: 0.0, bold: false, italic: false, underline: false, strike: false, charset: 0 };
        let state = State {
            window: [0.0, 0.0, 1.0, 1.0],
            viewport: [0.0, 0.0, 1.0, 1.0],
            mode: 1,
            world: Matrix::SAME,
            pen: Some(Pen::BLACK),
            brush: Brush::Solid([255; 3]),
            font: Rc::new(font),
            palette: Rc::default(),
            text_color: [0; 3],
            back_color: [255; 3],
            opaque: true,
            align: 0,
            even_odd: true,
            rop: 13,
            miter: 10.0,
            clockwise: false,
            at: (0.0, 0.0),
            clip: Rc::default(),
        };
        Player {
            state,
            saved: vec![],
            items: vec![],
            path: None,
            drawing: false,
            made: vec![],
            hole: None,
            left: dib::MOST_PIXELS,
            millimetre: (4.0, 4.0),
        }
    }

    pub fn finish(self, frame: Option<[f64; 4]>, size: Option<[f64; 2]>) -> Option<Metafile> {
        Metafile::new(self.items, frame, size)
    }

    /// Whether there is so much already that the rest is left out.
    pub fn full(&self) -> bool {
        self.items.len() >= MOST_ITEMS
    }

    pub fn save(&mut self) {
        if self.saved.len() < MOST_SAVED {
            self.saved.push(self.state.clone());
        }
    }

    /// Goes back to a state: the last one for -1, the one before for -2, or the first for 1.
    pub fn restore(&mut self, which: f64) {
        let index = if which < 0.0 { self.saved.len() as f64 + which } else { which - 1.0 };
        if index >= 0.0 && (index as usize) < self.saved.len() {
            self.saved.truncate(index as usize + 1);
            self.state = self.saved.pop().expect("there is one");
            self.drawing = false;
        }
    }

    pub fn select(&mut self, object: &Object) {
        match object {
            Object::Pen(pen) => self.state.pen = pen.clone(),
            Object::Brush(brush) => self.state.brush = brush.clone(),
            Object::Font(font) => self.state.font = font.clone(),
            Object::Palette(palette) => self.state.palette = palette.clone(),
            Object::Region(_) | Object::Other => {}
        }
    }

    /// A colour as both formats have it, which can also be a number of the palette.
    pub fn color(&self, value: u32) -> Rgb {
        let [r, g, b, kind] = value.to_le_bytes();
        let index = u16::from_le_bytes([r, g]) as usize;
        self.state.palette.get(index).copied().filter(|_| kind == 1).unwrap_or([r, g, b])
    }

    /// The palette for bitmaps that have numbers of it in the place of colours. `usage` is 1 for these.
    pub fn numbered(&self, usage: u32) -> Rc<Vec<Rgb>> {
        match usage {
            1 if self.state.palette.is_empty() => Rc::new((0..=255).map(|v| [v; 3]).collect()),
            1 => self.state.palette.clone(),
            _ => Rc::default(),
        }
    }

    pub fn bitmap(&mut self, info: &[u8], bits: Option<&[u8]>, usage: u32) -> Option<dib::Dib> {
        let palette = self.numbered(usage);
        dib::read(info, bits, &palette, &mut self.left)
    }

    /// From the window to the viewport.
    fn page(&self) -> Matrix {
        let State { window: [wx, wy, ww, wh], viewport: [vx, vy, vw, vh], .. } = self.state;
        let part = |a: f64, b: f64| if b == 0.0 { 1.0 } else { a / b };
        let (mx, my) = self.millimetre;
        let units = |mm: f64| (mx * mm, -my * mm);
        let (x, y) = match self.state.mode {
            2 => units(0.1),
            3 => units(0.01),
            4 => units(0.254),
            5 => units(0.0254),
            6 => units(25.4 / 1440.0),
            7 => {
                let (x, y) = (part(vw, ww), part(vh, wh));
                let less = x.abs().min(y.abs());
                (less.copysign(x), less.copysign(y))
            }
            8 => (part(vw, ww), part(vh, wh)),
            _ => (1.0, 1.0),
        };
        Matrix([x, 0.0, 0.0, y, vx - wx * x, vy - wy * y])
    }

    /// From the numbers in the file to those of the list.
    pub fn map(&self) -> Matrix {
        self.state.world.then(&self.page())
    }

    /// Changes the size of the window or the viewport, given what to multiply and then divide its sides by.
    pub fn scale(size: &mut [f64; 4], [x, over_x, y, over_y]: [f64; 4]) {
        if [x, over_x, y, over_y].iter().all(|v| *v != 0.0) {
            size[2] = (size[2] * x / over_x).clamp(-1e9, 1e9);
            size[3] = (size[3] * y / over_y).clamp(-1e9, 1e9);
        }
    }

    // Outlines

    fn line(&self) -> Option<Line> {
        let pen = self.state.pen.as_ref()?;
        let width = (pen.width * self.map().area().abs().sqrt()) as f32;
        let color = self.toned(pen.color);
        Some(Line { color, width, dash: pen.dash.clone(), cap: pen.cap, join: pen.join, miter: self.state.miter })
    }

    /// A few ways of drawing do not use the colour as it is.
    fn toned(&self, color: Rgb) -> Rgb {
        match self.state.rop {
            1 => [0; 3],
            6 | 16 => [255; 3],
            4 | 10 => color.map(|v| 255 - v),
            _ => color,
        }
    }

    pub fn filling(&self) -> Option<Filling> {
        self.filling_of(&self.state.brush)
    }

    pub fn filling_of(&self, brush: &Brush) -> Option<Filling> {
        Some(match brush {
            Brush::Nothing => return None,
            Brush::Solid(color) => Filling::Solid(self.toned(*color)),
            Brush::Hatch(kind, color) => {
                let back = self.state.opaque.then(|| self.toned(self.state.back_color));
                Filling::Hatch(*kind, self.toned(*color), back)
            }
            Brush::Tiles(image) => Filling::Tiles(image.clone()),
        })
    }

    fn add(&mut self, item: Item, mix: Mix) {
        self.hole = None;
        if !self.full() {
            self.items.push(Placed { item, mix, clip: self.state.clip.clone() });
        }
    }

    pub fn show(&mut self, steps: Vec<Step>, fill: Option<Filling>, line: Option<Line>) {
        let mix = match self.state.rop {
            11 => return,
            6 | 7 | 10 => Mix::Xor,
            9 => Mix::And,
            15 => Mix::Or,
            _ => Mix::Over,
        };
        self.show_as(steps, fill, line, mix);
    }

    pub fn show_as(&mut self, steps: Vec<Step>, fill: Option<Filling>, line: Option<Line>, mix: Mix) {
        if !steps.is_empty() && (fill.is_some() || line.is_some()) {
            self.add(Item::Path { steps, even_odd: self.state.even_odd, fill, line }, mix);
        }
    }

    /// Fills and outlines a shape, or adds it to the path that is being made.
    fn shape(&mut self, steps: Vec<Step>, filled: bool) {
        self.drawing = false;
        if let Some(path) = &mut self.path {
            path.extend(steps);
        } else {
            let fill = self.filling().filter(|_| filled);
            self.show(steps, fill, self.line());
        }
    }

    fn at(&self, p: Point) -> (f32, f32) {
        let (x, y) = self.map().apply(p);
        (x as f32, y as f32)
    }

    /// The outline of lines through all points.
    fn through(&self, points: &[Point], closed: bool) -> Vec<Step> {
        let map = self.map();
        let one = |(i, p): (usize, &Point)| {
            let (x, y) = map.apply(*p);
            if i == 0 { Step::Move((x as f32, y as f32)) } else { Step::Line((x as f32, y as f32)) }
        };
        points.iter().enumerate().map(one).chain(closed.then_some(Step::Close)).collect()
    }

    /// Curves through every third point.
    fn curves(&self, points: &[Point]) -> Vec<Step> {
        points.as_chunks::<3>().0.iter().map(|&[a, b, c]| Step::Cubic(self.at(a), self.at(b), self.at(c))).collect()
    }

    /// Several polygons, or lines if they are not closed.
    pub fn polygons(&mut self, all: &[Vec<Point>], closed: bool) {
        let steps = all.iter().filter(|p| p.len() > 1).flat_map(|p| self.through(p, closed)).collect();
        self.shape(steps, closed);
    }

    pub fn beziers(&mut self, points: &[Point]) {
        let Some((first, rest)) = points.split_first() else { return };
        let mut steps = vec![Step::Move(self.at(*first))];
        steps.extend(self.curves(rest));
        self.shape(steps, false);
    }

    pub fn move_to(&mut self, p: Point) {
        self.state.at = p;
        self.drawing = false;
    }

    /// Goes on from where the last line ended.
    fn go(&mut self, steps: Vec<Step>, end: Point) {
        let from = Step::Move(self.at(self.state.at));
        self.state.at = end;
        if let Some(path) = &mut self.path {
            if !std::mem::replace(&mut self.drawing, true) {
                path.push(from);
            }
            return path.extend(steps);
        }
        let line = self.line();
        // Lines that go on become one, so that their corners are drawn well.
        if let Some(Placed { item: Item::Path { steps: before, fill: None, line: same, .. }, mix: Mix::Over, clip }) = self.items.last_mut()
            && self.drawing
            && self.state.rop == 13
            && *same == line
            && Rc::ptr_eq(clip, &self.state.clip)
        {
            return before.extend(steps);
        }
        self.drawing = true;
        self.show([from].into_iter().chain(steps).collect(), None, line);
    }

    pub fn lines_to(&mut self, points: &[Point]) {
        let Some(end) = points.last() else { return };
        self.go(points.iter().map(|p| Step::Line(self.at(*p))).collect(), *end);
    }

    pub fn beziers_to(&mut self, points: &[Point]) {
        let Some(end) = points.as_chunks::<3>().0.last() else { return };
        self.go(self.curves(points), end[2]);
    }

    pub fn close(&mut self) {
        if let Some(path) = self.path.as_mut().filter(|p| !p.is_empty()) {
            path.push(Step::Close);
            self.drawing = false;
        }
    }

    pub fn rectangle(&mut self, [l, t, r, b]: [f64; 4]) {
        self.polygons(&[vec![(l, t), (r, t), (r, b), (l, b)]], true);
    }

    /// A rectangle with corners that are parts of an ellipse, given by its width and height.
    pub fn rounded(&mut self, [l, t, r, b]: [f64; 4], (w, h): Point) {
        let (l, r, t, b) = (l.min(r), l.max(r), t.min(b), t.max(b));
        let (rx, ry) = ((w.abs() / 2.0).min((r - l) / 2.0), (h.abs() / 2.0).min((b - t) / 2.0));
        // How far the handles of a curve are from a corner that they round.
        let (kx, ky) = (rx * 0.4477, ry * 0.4477);
        let corners = [
            [(l, t + ry), (l, t + ky), (l + kx, t), (l + rx, t)],
            [(r - rx, t), (r - kx, t), (r, t + ky), (r, t + ry)],
            [(r, b - ry), (r, b - ky), (r - kx, b), (r - rx, b)],
            [(l + rx, b), (l + kx, b), (l, b - ky), (l, b - ry)],
        ];
        let mut steps = vec![];
        for [from, handles @ ..] in corners {
            let from = self.at(from);
            steps.push(if steps.is_empty() { Step::Move(from) } else { Step::Line(from) });
            steps.extend(self.curves(&handles));
        }
        steps.push(Step::Close);
        self.shape(steps, true);
    }

    /// Where a part of an ellipse starts, and the points of its curves. Two points say in which directions it starts and ends.
    fn arc(&self, [l, t, r, b]: [f64; 4], start: Point, end: Point, clockwise: bool) -> (Point, Vec<Point>) {
        let (cx, cy, rx, ry) = ((l + r) / 2.0, (t + b) / 2.0, (r - l).abs() / 2.0, (b - t).abs() / 2.0);
        let angle = |p: Point| ((p.1 - cy) / ry.max(1e-9)).atan2((p.0 - cx) / rx.max(1e-9));
        // Angles grow with the clock, unless the picture is upside down in the file.
        let forward = clockwise != (self.map().area() < 0.0);
        let (from, to) = (angle(start), angle(end));
        let full = std::f64::consts::TAU;
        let sweep = if forward { (to - from).rem_euclid(full) } else { -(from - to).rem_euclid(full) };
        let sweep = if sweep.abs() < 1e-9 { if forward { full } else { -full } } else { sweep };
        ellipse((cx, cy), (rx, ry), from, sweep)
    }

    pub fn ellipse(&mut self, area: [f64; 4]) {
        let middle = ((area[2]), (area[1] + area[3]) / 2.0);
        let (start, curves) = self.arc(area, middle, middle, false);
        let mut steps = vec![Step::Move(self.at(start))];
        steps.extend(self.curves(&curves));
        steps.push(Step::Close);
        self.shape(steps, true);
    }

    /// A part of an ellipse: only its line, closed with a line, or closed through the middle.
    pub fn part(&mut self, area: [f64; 4], start: Point, end: Point, kind: Part) {
        let (from, curves) = self.arc(area, start, end, self.state.clockwise);
        if let Part::Joined = kind {
            self.lines_to(&[from]);
            return self.beziers_to(&curves);
        }
        let mut steps = vec![Step::Move(self.at(from))];
        steps.extend(self.curves(&curves));
        if let Part::Pie = kind {
            steps.push(Step::Line(self.at(((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0))));
        }
        let closed = !matches!(kind, Part::Line);
        steps.extend(closed.then_some(Step::Close));
        self.shape(steps, closed);
    }

    /// Goes on with a part of a circle, given by its middle, its radius, and where it starts and how far it goes in degrees.
    pub fn swing(&mut self, middle: Point, radius: f64, start: f64, sweep: f64) {
        let (start, sweep) = (-(start % 360.0).to_radians(), -sweep.clamp(-360.0, 360.0).to_radians());
        let (from, curves) = ellipse(middle, (radius, radius), start, sweep);
        self.lines_to(&[from]);
        self.beziers_to(&curves);
    }

    // Paths and clipping

    pub fn begin_path(&mut self) {
        self.path = Some(vec![]);
        self.drawing = false;
    }

    pub fn end_path(&mut self) {
        self.made = self.path.take().unwrap_or_default();
        self.drawing = false;
    }

    pub fn drop_path(&mut self) {
        (self.path, self.made) = (None, vec![]);
    }

    pub fn use_path(&mut self, filled: bool, outlined: bool) {
        let steps = std::mem::take(&mut self.made);
        let (fill, line) = (self.filling().filter(|_| filled), self.line().filter(|_| outlined));
        self.show(steps, fill, line);
    }

    pub fn clip_to_path(&mut self, how: u32) {
        let steps = std::mem::take(&mut self.made);
        self.clip(steps, self.state.even_odd, None, how);
    }

    /// Clips to rectangles in the units of the list, or no more if there are none.
    pub fn clip_to(&mut self, rects: Option<&[[f64; 4]]>, how: u32) {
        match rects {
            None => self.state.clip = Rc::default(),
            Some(rects) => {
                let rect = if let [r] = rects { Some(upright(*r).map(|v| v as f32)) } else { None };
                self.clip(outlines(rects), false, rect, how);
            }
        }
    }

    pub fn clip_to_rect(&mut self, [l, t, r, b]: [f64; 4], how: u32) {
        let map = self.map();
        let ((x1, y1), (x2, y2)) = (map.apply((l, t)), map.apply((r, b)));
        // Those that are turned are no longer upright.
        if map.0[1] == 0.0 && map.0[2] == 0.0 {
            self.clip_to(Some(&[[x1, y1, x2, y2]]), how);
        } else {
            let steps = self.through(&[(l, t), (r, t), (r, b), (l, b)], true);
            self.clip(steps, false, None, how);
        }
    }

    /// Changes the clipping area with another: 1 for what is in both, 2 and 3 for what is in one, 4 to cut it out, or 5 to use only it.
    fn clip(&mut self, steps: Vec<Step>, even_odd: bool, rect: Option<[f32; 4]>, how: u32) {
        let mut areas: Vec<Rc<Area>> = self.state.clip.to_vec();
        // An outline without anything in it.
        let rect = if steps.is_empty() { Some([0.0; 4]) } else { rect };
        match how {
            4 => {
                if steps.is_empty() {
                    return;
                }
                const FAR: f64 = 1e6;
                let mut all = outlines(&[[-FAR, -FAR, FAR, FAR]]);
                all.extend(steps);
                areas.push(Rc::new(Area { steps: all, even_odd: true, rect: None }));
            }
            2 | 3 => {
                // Without an area everything is shown already.
                let Some(last) = areas.pop() else { return };
                let steps = last.steps.iter().copied().chain(steps).collect();
                areas.push(Rc::new(Area { steps, even_odd: how == 3, rect: None }));
            }
            _ => {
                if how == 5 {
                    areas.clear();
                }
                let both = areas.last().and_then(|a| a.rect).zip(rect);
                let area = match both {
                    Some((a, b)) => {
                        areas.pop();
                        let both = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
                        Area { steps: outlines(&[both.map(f64::from)]), even_odd: false, rect: Some(both) }
                    }
                    None => Area { steps, even_odd, rect },
                };
                areas.push(Rc::new(area));
            }
        }
        if areas.len() <= MOST_AREAS {
            self.state.clip = Rc::new(areas);
        }
    }

    pub fn move_clip(&mut self, by: Point) {
        let Matrix([a, b, c, d, ..]) = self.map();
        let by = Matrix([1.0, 0.0, 0.0, 1.0, a * by.0 + c * by.1, b * by.0 + d * by.1]);
        let (x, y) = (by.0[4] as f32, by.0[5] as f32);
        let one = |area: &Rc<Area>| {
            let rect = area.rect.map(|[l, t, r, b]| [l + x, t + y, r + x, b + y]);
            Rc::new(Area { steps: super::moved(&area.steps, &by), even_odd: area.even_odd, rect })
        };
        self.state.clip = Rc::new(self.state.clip.iter().map(one).collect());
    }

    // Pictures

    /// Fills a rectangle with the brush in one of the ways that need no picture.
    pub fn pattern(&mut self, [x, y, w, h]: [f64; 4], rop: u32) {
        let steps = self.through(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], true);
        let (fill, mix) = match rop >> 16 & 0xff {
            0x00 => (Some(Filling::Solid([0; 3])), Mix::Over),
            0xff => (Some(Filling::Solid([255; 3])), Mix::Over),
            0x55 => (Some(Filling::Solid([255; 3])), Mix::Xor),
            0x5a => (self.filling(), Mix::Xor),
            0xa0 => (self.filling(), Mix::And),
            0xfa => (self.filling(), Mix::Or),
            0xf0 => (self.filling(), Mix::Over),
            _ => return,
        };
        self.show_as(steps, fill, None, mix);
    }

    /// Puts a part of a picture into a rectangle, or into one that is turned if `to` goes from the square with sides of 1 there.
    pub fn picture(&mut self, pixels: Pixels, from: [f64; 4], to: Matrix, rop: u32) {
        let Some((mut pixels, [l, t, r, b])) = pixels.cut(from) else { return };
        let to = Matrix([r - l, 0.0, 0.0, b - t, l, t]).then(&to).then(&self.map());
        let invert = |p: &mut [u8; 4]| (0..3).for_each(|i| p[i] = 255 - p[i]);
        let mix = match rop >> 16 & 0xff {
            0xaa => return,
            0x88 => Mix::And,
            0xee => Mix::Or,
            0x66 => Mix::Xor,
            code @ (0x33 | 0xbb | 0x22) => {
                pixels.each(invert);
                if code == 0x33 { Mix::Over } else if code == 0xbb { Mix::Or } else { Mix::And }
            }
            // The picture only says where the colour of the brush goes: where it is black, or where it is white.
            code @ (0xb8 | 0xe2) => {
                let [r, g, b] = if let Brush::Solid(color) = self.state.brush { color } else { [0; 3] };
                pixels.each(|p| *p = [r, g, b, if code == 0xb8 { 255 - p[1] } else { p[1] }]);
                Mix::Over
            }
            _ => Mix::Over,
        };
        // A picture with holes comes in two parts, where the first makes room for the second.
        if let (Mix::Or | Mix::Xor, Some(hole)) = (mix, self.hole.take())
            && (hole.width, hole.height) == (pixels.width, pixels.height)
            && let Some(Placed { item: Item::Image(_, before), clip, .. }) = self.items.last()
            && *before == to
            && Rc::ptr_eq(clip, &self.state.clip)
        {
            let mut holes = hole.data.as_chunks::<4>().0.iter();
            pixels.each(|p| p[3] = holes.next().map_or(255, |h| 255 - h[1]));
            self.items.pop();
            return self.add(Item::Image(pixels.image(), to), Mix::Over);
        }
        let hole = (mix == Mix::And).then(|| pixels.clone());
        self.add(Item::Image(pixels.image(), to), mix);
        self.hole = hole;
    }

    // Text

    /// Writes one line of text. `area` is what the options (2 to fill it, 4 to clip to it) are about.
    pub fn text(&mut self, at: Point, text: &str, advances: Option<Vec<f64>>, options: u32, area: Option<[f64; 4]>) {
        let state = &self.state;
        let (follow, align, font) = (state.align & 1 != 0, state.align & !1, state.font.clone());
        let at = if follow { state.at } else { at };
        let before = state.clip.clone();
        if let Some([l, t, r, b]) = area.map(upright).filter(|[l, t, r, b]| l < r && t < b) {
            if options & 2 != 0 {
                let steps = self.through(&[(l, t), (r, t), (r, b), (l, b)], true);
                self.show_as(steps, Some(Filling::Solid(self.state.back_color)), None, Mix::Over);
            }
            if options & 4 != 0 {
                self.clip_to_rect([l, t, r, b], 1);
            }
        }
        let text: String = text.chars().map(|c| if c.is_control() || c == '\u{fffd}' { ' ' } else { c }).collect();
        let text = symbols(&font.name, &text).unwrap_or(text);
        let total = advances.as_ref().map(|a| a.iter().sum::<f64>()).filter(|v| v.is_finite() && *v > 0.0);
        if follow {
            let wide = total.unwrap_or(text.chars().count() as f64 * font.height.abs() * 0.5);
            let (sin, cos) = (font.turn / 10.0).to_radians().sin_cos();
            self.state.at = (at.0 + wide * cos, at.1 - wide * sin);
        }
        if !text.trim().is_empty() && font.height != 0.0 {
            let (x, y) = self.map().apply(at);
            let mut to = self.upright_text(font.turn);
            (to.0[4], to.0[5]) = (x, y);
            let advances = advances.filter(|_| total.is_some()).map(|a| a.iter().map(|v| *v as f32).collect());
            let behind = self.state.opaque.then_some(self.state.back_color);
            let words = Words { text, font, color: self.state.text_color, behind, align, advances, to };
            self.add(Item::Words(Box::new(words)), Mix::Over);
        }
        self.state.clip = before;
    }

    /// How text is turned and stretched. It stands upright also where the numbers of the file grow upwards.
    fn upright_text(&self, turn: f64) -> Matrix {
        let (sin, cos) = (-turn / 10.0).to_radians().sin_cos();
        let turned = Matrix([cos, sin, -sin, cos, 0.0, 0.0]);
        let (page, world) = (self.page().straight(), self.state.world.straight());
        if world == Matrix::SAME {
            return Matrix::scale(page.0[0].abs(), page.0[3].abs()).then(&turned);
        }
        let all = turned.then(&world).then(&page);
        if all.area() < 0.0 && world.area() > 0.0 { Matrix::scale(1.0, -1.0).then(&all) } else { all }
    }
}

pub enum Part {
    Line,
    /// Joined to the last point with a line.
    Joined,
    Chord,
    Pie,
}

/// The left, top, right and bottom in this order.
fn upright([l, t, r, b]: [f64; 4]) -> [f64; 4] {
    [l.min(r), t.min(b), l.max(r), t.max(b)]
}

/// The outlines of rectangles.
pub fn outlines(rects: &[[f64; 4]]) -> Vec<Step> {
    let one = |rect: &[f64; 4]| {
        let [l, t, r, b] = rect.map(|v| v as f32);
        [Step::Move((l, t)), Step::Line((r, t)), Step::Line((r, b)), Step::Line((l, b)), Step::Close]
    };
    rects.iter().flat_map(one).collect()
}

/// Where a part of an ellipse starts, and the points of its curves. Angles are as if it were a circle, with the clock.
fn ellipse((cx, cy): Point, (rx, ry): Point, from: f64, sweep: f64) -> (Point, Vec<Point>) {
    let count = (sweep.abs() / std::f64::consts::FRAC_PI_2 - 1e-6).ceil().clamp(1.0, 4.0);
    let step = sweep / count;
    let handle = 4.0 / 3.0 * (step / 4.0).tan();
    let mut points = vec![];
    for i in 0..count as usize {
        let ((s1, c1), (s2, c2)) = ((from + step * i as f64).sin_cos(), (from + step * (i + 1) as f64).sin_cos());
        let around = [(c1 - handle * s1, s1 + handle * c1), (c2 + handle * s2, s2 - handle * c2), (c2, s2)];
        points.extend(around.map(|(x, y)| (cx + rx * x, cy + ry * y)));
    }
    ((cx + rx * from.cos(), cy + ry * from.sin()), points)
}

/// Text that has a byte for each character, by the number of its alphabet. Those of East Asia are not known.
pub fn decode(bytes: &[u8], charset: u8) -> String {
    /// What Windows has in the place of rare control characters.
    const SIGNS: [u16; 32] = [
        0x20ac, 0x81, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160, 0x2039, 0x152, 0x8d, 0x17d, 0x8f, 0x90, 0x2018, 0x2019,
        0x201c, 0x201d, 0x2022, 0x2013, 0x2014, 0x2dc, 0x2122, 0x161, 0x203a, 0x153, 0x9d, 0x17e, 0x178,
    ];
    let one = |b: u8| {
        let code = match (charset, b) {
            // Symbols are found by their code.
            (2, _) => b as u32,
            (204, 0xc0..) => b as u32 - 0xc0 + 0x410,
            (204, 0xa8 | 0xb8) => if b == 0xa8 { 0x401 } else { 0x451 },
            (161, 0xb8..=0xba | 0xbc | 0xbe..=0xfe) => b as u32 + 0x2d0,
            (162, 0xd0 | 0xdd | 0xde | 0xf0 | 0xfd | 0xfe) => match b {
                0xd0 => 0x11e,
                0xdd => 0x130,
                0xde => 0x15e,
                0xf0 => 0x11f,
                0xfd => 0x131,
                _ => 0x15f,
            },
            (_, 0x80..=0x9f) => SIGNS[b as usize - 0x80] as u32,
            _ => b as u32,
        };
        char::from_u32(code).unwrap_or(' ')
    };
    bytes.iter().map(|b| one(*b)).collect()
}

/// The name of a font, with those that every Windows had but nothing else has replaced by similar ones.
pub fn family(name: &str) -> String {
    let name = name.trim_start_matches('@').trim();
    match name.to_ascii_lowercase().as_str() {
        "" | "system" | "ms sans serif" | "helv" | "ms shell dlg" | "ms shell dlg 2" => "Arial",
        "ms serif" | "tms rmn" => "Times New Roman",
        "courier" | "fixedsys" | "terminal" => "Courier New",
        _ => name,
    }
    .to_string()
}
