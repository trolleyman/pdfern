//! What is chosen on a page, drawn by the app itself, so that it follows the mouse and the keyboard at once.
//! The page is drawn without it, and gets it back once it is no longer chosen.
use super::*;
use pdfrond::{Annotation, Kind, Show};

/// Something larger, in pixels, takes too long to draw for each movement of the mouse.
const LARGEST: f32 = 6.0e6;

/// How much larger something can be shown than it was drawn.
const MOST_GROWN: f32 = 1.5;

/// How long the zoom has to stay the same before a picture is drawn again.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(150);

pub(super) struct Float {
    page: usize,
    /// Which one the page leaves out. A text box that is still being typed is on no page yet.
    id: Option<usize>,
    /// Not if there is nothing to see.
    image: Option<Arc<RenderImage>>,
    /// The part of the page, in pixels at `scale`: x, y, width, height.
    area: [u32; 4],
    scale: f32,
    /// How far it was moved since it was drawn, in points.
    by: markup::Spot,
    /// How much larger it is than when it was drawn.
    grown: (f32, f32),
    /// Another scale to draw it at, and since when that is wanted.
    wanted: Option<(f32, Instant)>,
    /// Whether an edge of the page cuts it off.
    cut: bool,
    shown: Annotation,
    /// The marks on it, which come along.
    along: Vec<usize>,
    version: Arc<Document>,
    /// What lies above it on the page, and the part that this covers. Otherwise it would hide that while it floats.
    above: Option<(Arc<RenderImage>, [u32; 4])>,
    /// Which ones those are.
    over: Vec<usize>,
}

/// What was added after something and overlaps it. The page shows those too, so what tints is not one of them: without the page below it,
/// a highlight would cover its words.
fn lying_over(all: &[Annotation], now: &Annotation, along: &[usize]) -> Vec<usize> {
    let meets = |r: [f32; 4]| r[0] < now.rect[2] && r[2] > now.rect[0] && r[1] < now.rect[3] && r[3] > now.rect[1];
    all.iter().filter(|a| a.id > now.id && !a.tints && !along.contains(&a.id) && meets(a.rect)).map(|a| a.id).collect()
}

/// Some of what is on a page, without its paper.
fn picture_of(version: &Document, page: usize, scale: f32, area: [u32; 4], ids: Vec<usize>) -> Option<Arc<RenderImage>> {
    if ids.is_empty() || area[2] == 0 || area[3] == 0 {
        return None;
    }
    let mut r = version.render_some(page, scale, area, Show::Only(ids)).ok()?;
    // GPUI wants BGRA.
    r.rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    Some(Arc::new(RenderImage::new([image::Frame::new(image::RgbaImage::from_raw(r.width, r.height, r.rgba)?)])))
}

impl Float {
    pub(super) fn draw(&self, zoom: f32, pixels: f32) -> Option<impl IntoElement + use<>> {
        let image = self.image.clone()?;
        let size = |v: u32| if self.scale == zoom * pixels { px(v as f32 / pixels) } else { px(v as f32 / self.scale * zoom) };
        let [x, y, w, h] = self.area;
        // Growing starts from the top left of what it covers.
        let place = |v: u32, from: f32, by: f32, grown: f32| {
            let from = px(from * zoom);
            from + (size(v) - from) * grown + px(by * zoom)
        };
        let left = place(x, self.shown.rect[0], self.by.0, self.grown.0);
        let top = place(y, self.shown.rect[1], self.by.1, self.grown.1);
        let (w, h) = (size(w) * self.grown.0, size(h) * self.grown.1);
        Some(img(image).absolute().left(left).top(top).w(w).h(h).object_fit(ObjectFit::Fill))
    }

    /// What lies above it, which stays where it is.
    pub(super) fn draw_above(&self, zoom: f32, pixels: f32) -> Option<impl IntoElement + use<>> {
        let (image, area) = self.above.clone()?;
        let [x, y, w, h] = area.map(|v| if self.scale == zoom * pixels { px(v as f32 / pixels) } else { px(v as f32 / self.scale * zoom) });
        Some(img(image).absolute().left(x).top(y).w(w).h(h).object_fit(ObjectFit::Fill))
    }

    pub(super) fn into_images(self) -> impl Iterator<Item = Arc<RenderImage>> {
        self.image.into_iter().chain(self.above.map(|a| a.0))
    }
}

/// Whether a picture differs only in place and size. Large photos take too long to draw at each size on the way.
fn only_grew(a: &Annotation, b: &Annotation) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() < 0.02;
    (a.kind, b.kind) == (Kind::Picture, Kind::Picture) && a.shape.crop == b.shape.crop && near(a.shape.angle, b.shape.angle)
}

/// Whether two states of something differ in nothing but their place.
fn looks_same(a: &Annotation, b: &Annotation) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() < 0.02;
    let size = |r: [f32; 4]| (r[2] - r[0], r[3] - r[1]);
    let (p, q) = (size(a.rect), size(b.rect));
    a.kind == b.kind
        && (a.color, a.opacity, a.text_size, a.width, a.shape.crop) == (b.color, b.opacity, b.text_size, b.width, b.shape.crop)
        && (a.fill, a.fill_opacity, a.round) == (b.fill, b.fill_opacity, b.round)
        && near(a.shape.angle, b.shape.angle)
        && near(p.0, q.0)
        && near(p.1, q.1)
        && (a.kind != Kind::Text || a.text == b.text && a.faces == b.faces)
}

/// The part of a page that something covers, in pixels, and whether an edge of the page cuts it off.
pub(super) fn area_of(rect: [f32; 4], page: (f32, f32), scale: f32) -> ([u32; 4], bool) {
    let side = |from: f32, to: f32, whole: f32| {
        let whole = (whole * scale).round();
        let (a, b) = ((from * scale).floor() - 1.0, (to * scale).ceil() + 1.0);
        (a.clamp(0.0, whole), b.clamp(0.0, whole), a < 0.0 || b > whole)
    };
    let (x, y) = (side(rect[0], rect[2], page.0), side(rect[1], rect[3], page.1));
    ([x.0 as u32, y.0 as u32, (x.1 - x.0) as u32, (y.1 - y.0) as u32], x.2 || y.2)
}

impl Viewer {
    /// What a page has to leave out.
    pub(super) fn left_out(&self, page: usize) -> Option<Vec<usize>> {
        let float = self.float.as_ref().filter(|f| f.page == page)?;
        Some(float.id.into_iter().chain(float.along.iter().copied()).collect())
    }

    pub(super) fn floats_on(&self, page: usize) -> bool {
        self.float.as_ref().is_some_and(|f| f.page == page)
    }

    /// A page has to be drawn again.
    pub(super) fn redraw_page(&mut self, page: usize) {
        self.edits += 1;
        self.edited.insert(page, self.edits);
    }

    /// Follows what is chosen. Called before each frame.
    pub(super) fn update_float(&mut self, window: &mut Window) {
        let mut scale = self.zoom * self.pixels;
        let wanted = self.to_float();
        if self.markup.is_typing_form()
            && let Some((_, _, a, _)) = &wanted
        {
            // Rather a little blurred than not at all, since the text shows nowhere else.
            let (w, h) = ((a.rect[2] - a.rect[0]).max(1.0), (a.rect[3] - a.rect[1]).max(1.0));
            scale = scale.min((LARGEST * 0.9 / (w * h)).sqrt()).min(7900.0 / w.max(h));
        }
        let wanted = wanted.filter(|(page, _, a, _)| {
            let [w, h] = [a.rect[2] - a.rect[0], a.rect[3] - a.rect[1]].map(|v| v * scale);
            w * h < LARGEST && w.max(h) < 8000.0 && self.visible().contains(page)
        });
        if self.float.as_ref().map(|f| (f.page, f.id)) != wanted.as_ref().map(|w| (w.0, w.1)) {
            self.land();
        }
        let Some((page, id, now, version)) = wanted else { return };
        let begins = self.float.is_none();
        if let Some(float) = &mut self.float
            && float.scale != scale
            && now.kind == Kind::Picture
            && Arc::ptr_eq(&float.version, &version)
        {
            // Not at each step of zooming.
            let since = float.wanted.filter(|w| w.0 == scale).map_or_else(Instant::now, |w| w.1);
            if since.elapsed() < SETTLE {
                float.wanted = Some((scale, since));
                window.request_animation_frame();
                return;
            }
        }
        if let Some(float) = &mut self.float
            && float.scale == scale
        {
            let still = !self.markup.is_dragging();
            if Arc::ptr_eq(&float.version, &version) && (!still || float.by == (0.0, 0.0) && float.grown == (1.0, 1.0)) {
                return;
            }
            if !still && !float.cut && looks_same(&float.shown, &now) {
                float.by = (now.rect[0] - float.shown.rect[0], now.rect[1] - float.shown.rect[1]);
                float.version = version;
                return self.look_above(&now);
            }
            let was = float.shown.rect;
            let grown = |a: usize| (now.rect[a + 2] - now.rect[a]) / (was[a + 2] - was[a]).max(0.01);
            let grown = (grown(0), grown(1));
            // Much larger, it would only be a blur, so it is drawn again on the way.
            if !still && !float.cut && only_grew(&float.shown, &now) && grown.0.max(grown.1) < MOST_GROWN {
                float.grown = grown;
                float.by = (now.rect[0] - was[0], now.rect[1] - was[1]);
                float.version = version;
                return self.look_above(&now);
            }
        }
        let all = version.annotations(page);
        // Drawn together, as the colour of a mark goes behind the letters below it.
        let along = if id.is_some() { group::marks_over(&all, &now) } else { vec![] };
        let changed = !begins && self.float.as_ref().is_some_and(|f| f.along != along);
        let together = all.iter().filter(|a| along.contains(&a.id)).map(|a| a.rect);
        let outer = together.fold(now.rect, |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        let (area, cut) = area_of(outer, version.page_size(page), scale);
        // A box that says nothing has something else in it, but the marks on it stay.
        let own = Some(now.id).filter(|_| !self.markup.is_blank());
        let image = picture_of(&version, page, scale, area, own.into_iter().chain(along.iter().copied()).collect());
        // The same as before, unless it is for something else or for another zoom.
        let same = self.float.as_mut().filter(|f| (f.page, f.id, f.scale) == (page, id, scale));
        let (above, over) = same.map(|f| (f.above.take(), std::mem::take(&mut f.over))).unwrap_or_default();
        let seen = now.clone();
        let new = Float { page, id, image, area, scale, by: (0.0, 0.0), grown: (1.0, 1.0), wanted: None, cut, shown: now, along, version, above, over };
        let old = self.float.replace(new);
        self.retired.extend(old.into_iter().flat_map(Float::into_images));
        self.look_above(&seen);
        if begins && id.is_some() {
            self.drop_kept_float(page, id);
            self.redraw_page(page);
        } else if changed {
            self.redraw_page(page);
        }
    }

    /// Draws what lies above it where it is now, if that is something else than before.
    fn look_above(&mut self, now: &Annotation) {
        let Some(float) = &mut self.float else { return };
        let all = float.version.annotations(float.page);
        let over = lying_over(&all, now, &float.along);
        if over == float.over {
            return;
        }
        let rects = all.iter().filter(|a| over.contains(&a.id)).map(|a| a.rect);
        let outer = rects.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        let area = outer.map(|r| area_of(r, float.version.page_size(float.page), float.scale).0);
        let area = area.filter(|a| (a[2] as f32 * a[3] as f32) < LARGEST);
        let above = area.and_then(|area| Some((picture_of(&float.version, float.page, float.scale, area, over.clone())?, area)));
        float.over = over;
        let old = std::mem::replace(&mut float.above, above);
        self.retired.extend(old.map(|a| a.0));
    }

    /// Its picture from the last time would stay behind at its old place.
    fn drop_kept_float(&mut self, page: usize, id: Option<usize>) {
        let is_it = |k: &(usize, u64, u8, markup::Kept)| k.0 == page && matches!(&k.3, markup::Kept::Float(f) if f.id == id);
        let (gone, kept) = std::mem::take(&mut self.markup.kept).into_iter().partition(is_it);
        self.markup.kept = kept;
        self.retire_kept(gone);
    }

    /// Gives what floats back to its page.
    fn land(&mut self) {
        let Some(float) = self.float.take() else { return };
        let there = float.id.is_some_and(|id| self.has_annotation(float.page, id));
        if float.id.is_some() {
            self.redraw_page(float.page);
        }
        if there && float.image.is_some() {
            self.keep_until_drawn(float.page, markup::Kept::Float(float));
        } else {
            self.retired.extend(float.into_images());
        }
    }

    /// Lets go of it at once, as when pages get other places.
    pub(super) fn drop_float(&mut self) {
        if let Some(float) = self.float.take() {
            self.redraw_page(float.page);
            self.retired.extend(float.into_images());
        }
    }

    /// What was a new text box is on its page now.
    pub(super) fn float_has_id(&mut self, id: usize) {
        if let Some(float) = &mut self.float {
            float.id = Some(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{area_of, lying_over};
    use pdfrond::{Document, Mark, New, Shape};

    /// A box, then a highlight over it, one elsewhere, and two more boxes, of which the first overlaps it.
    #[test]
    fn highlights_do_not_lie_over() {
        let mut page = Document::blank(200.0, 200.0).unwrap();
        let text = |top: f32| New::Text { shape: Shape::new([20.0, top, 100.0, top + 30.0]), text: "x", faces: &[], size: 10.0, color: [0; 3], grows: false };
        let mark = |top: f32| [[20.0, top, 60.0, top + 10.0]];
        let (over, away) = (mark(35.0), mark(150.0));
        let highlight = |parts| New::Mark { mark: Mark::Highlight, parts, turn: 0, color: [255, 214, 10] };
        for new in [text(30.0), highlight(&over), highlight(&away), text(45.0), text(120.0)] {
            page = page.annotate(0, new).unwrap().0;
        }
        let all = page.annotations(0);
        assert_eq!(lying_over(&all, &all[0], &[]), [3]);
        assert_eq!(lying_over(&all, &all[0], &[3]), [0; 0]);
    }

    #[test]
    fn areas_stay_on_the_page() {
        assert_eq!(area_of([10.0, 20.0, 30.0, 40.0], (100.0, 100.0), 2.0), ([19, 39, 42, 42], false));
        assert_eq!(area_of([-10.0, 90.0, 30.0, 140.0], (100.0, 100.0), 1.0), ([0, 89, 31, 11], true));
        assert_eq!(area_of([-50.0, 0.0, -10.0, 10.0], (100.0, 100.0), 1.0).0[2], 0);
    }
}
