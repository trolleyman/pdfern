//! A page turned so that most of its text runs from left to right.

pub(crate) type Rect = [f32; 4];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    /// Which way the text runs on the page, in quarter turns clockwise.
    pub turn: u8,
    /// The size of the page as it is displayed.
    pub page: (f32, f32),
}

impl Frame {
    pub fn point(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let (w, h) = self.page;
        match self.turn {
            1 => (y, w - x),
            2 => (w - x, h - y),
            3 => (h - y, x),
            _ => (x, y),
        }
    }

    fn undo(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let (w, h) = self.page;
        match self.turn {
            1 => (w - y, x),
            2 => (w - x, h - y),
            3 => (y, h - x),
            _ => (x, y),
        }
    }

    pub fn rect(&self, r: Rect) -> Rect {
        around(self.point((r[0], r[1])), self.point((r[2], r[3])))
    }

    /// Where something is on the displayed page.
    pub fn back(&self, r: Rect) -> Rect {
        around(self.undo((r[0], r[1])), self.undo((r[2], r[3])))
    }

    pub fn size(&self) -> (f32, f32) {
        if self.turn % 2 == 1 { (self.page.1, self.page.0) } else { self.page }
    }

    /// Turns a picture of the page in the same way.
    pub fn pixels(&self, w: usize, h: usize, rgba: Vec<u8>) -> (usize, usize, Vec<u8>) {
        if self.turn == 0 {
            return (w, h, rgba);
        }
        let (nw, nh) = if self.turn % 2 == 1 { (h, w) } else { (w, h) };
        let mut out = Vec::with_capacity(rgba.len());
        for y in 0..nh {
            for x in 0..nw {
                let (ox, oy) = match self.turn {
                    1 => (w - 1 - y, x),
                    2 => (w - 1 - x, h - 1 - y),
                    _ => (y, h - 1 - x),
                };
                let at = (oy * w + ox) * 4;
                out.extend_from_slice(&rgba[at..at + 4]);
            }
        }
        (nw, nh, out)
    }
}

fn around(a: (f32, f32), b: (f32, f32)) -> Rect {
    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
}

pub(crate) fn union(a: Rect, b: Rect) -> Rect {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

pub(crate) fn overlap(a: Rect, b: Rect) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

pub(crate) fn holds(r: Rect, (x, y): (f32, f32)) -> bool {
    x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3]
}

pub(crate) fn middle(r: Rect) -> (f32, f32) {
    ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
}

pub(crate) fn grown(r: Rect, by: f32) -> Rect {
    [r[0] - by, r[1] - by, r[2] + by, r[3] + by]
}
