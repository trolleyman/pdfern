//! Cropping pages: a frame on the page whose edges can be dragged, and a panel with the margins.
use super::beside::{Form, MM, Which, read_number, short, written_pages};
use super::*;
use pdfrond_pdf::Margins;

pub(super) struct Crop {
    /// What is cut off, in points, at the left, top, right and bottom.
    margins: Margins,
    /// What of the frame is held, with the mouse on the page and the margins at the start.
    held: Option<(Hit, (f32, f32), Margins)>,
    /// Looking for the content of the pages.
    work: Option<Task<()>>,
}

/// Which sides move: left, top, right and bottom. All of them for the whole frame.
type Hit = [bool; 4];

/// How near to an edge the mouse has to be, in pixels.
const REACH: f32 = 8.0;
/// The least that is left of a page, in points.
const LEAST: f32 = 9.0;
const NAMES: [&str; 4] = ["Left", "Top", "Right", "Bottom"];

/// What is at a place on a page of a size. `reach` is in points.
fn hit(m: Margins, (w, h): (f32, f32), (x, y): (f32, f32), reach: f32) -> Option<Hit> {
    let (l, t, r, b) = (m[0], m[1], w - m[2], h - m[3]);
    if x < l - reach || x > r + reach || y < t - reach || y > b + reach {
        return None;
    }
    // Inside of a narrow frame, the nearer edge.
    let near = |v: f32, a: f32, b: f32| ((v - a).abs() < reach && (v - a).abs() <= (v - b).abs(), (v - b).abs() < reach && (v - b).abs() < (v - a).abs());
    let ((left, right), (top, bottom)) = (near(x, l, r), near(y, t, b));
    let sides = [left, top, right, bottom];
    Some(if sides.contains(&true) { sides } else { [true; 4] })
}

/// The margins after the mouse went some way, within the page.
fn dragged(hit: Hit, m: Margins, (w, h): (f32, f32), (dx, dy): (f32, f32)) -> Margins {
    let mut out = m;
    if hit == [true; 4] {
        let (dx, dy) = (dx.clamp(-m[0], m[2]), dy.clamp(-m[1], m[3]));
        return [m[0] + dx, m[1] + dy, m[2] - dx, m[3] - dy];
    }
    for (side, by) in [dx, dy, -dx, -dy].into_iter().enumerate().filter(|s| hit[s.0]) {
        let whole = if side % 2 == 0 { w } else { h };
        out[side] = (m[side] + by).clamp(0.0, (whole - m[(side + 2) % 4] - LEAST).max(0.0));
    }
    out
}

fn cursor(hit: Option<Hit>) -> Option<CursorStyle> {
    Some(match hit? {
        [true, true, true, true] => CursorStyle::OpenHand,
        [true, true, ..] | [_, _, true, true] => crate::style::corner_cursor(true),
        [true, _, _, true] | [_, true, true, _] => crate::style::corner_cursor(false),
        [true, ..] | [_, _, true, _] => CursorStyle::ResizeLeftRight,
        _ => CursorStyle::ResizeUpDown,
    })
}

impl Viewer {
    /// For some pages, or the current one.
    pub(super) fn open_crop(&mut self, pages: Vec<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        // Their places are on the page as it is.
        if self.has_open_redactions(cx) {
            return;
        }
        let Some(document) = self.document.clone() else { return };
        let page = pages.first().copied().unwrap_or_else(|| self.current_page());
        let margins = document.margins(page);
        let mut fields: Vec<(&'static str, String)> = margins.iter().map(|m| ("0", short(m / MM))).collect();
        fields.push(("1-3, 5", written_pages(&pages)));
        self.open_beside(Form::Crop(Crop { margins, held: None, work: None }), fields, 0, window, cx);
        if let Some(panel) = &mut self.beside {
            panel.which = if pages.len() > 1 { Which::Range } else { Which::Current };
            panel.page = page;
        }
        // What was cut off before shows again meanwhile, so that it can come back.
        let cropped: Vec<usize> = (0..document.page_count()).filter(|p| document.margins(*p).iter().any(|m| *m > 0.01)).collect();
        if !cropped.is_empty() {
            match document.crop_pages(&cropped, [0.0; 4]) {
                Ok(new) => self.preview_sizes(new, "", cx),
                Err(e) => {
                    self.leave_beside(cx);
                    self.say(format!("Could not crop the pages: {}", e.0), cx);
                }
            }
        }
    }

    pub(super) fn with_crop(&self, document: &Document, cx: &App) -> Result<Document, SharedString> {
        let Some(panel) = &self.beside else { return Err(SharedString::default()) };
        let Form::Crop(crop) = &panel.form else { return Err(SharedString::default()) };
        if self.typed_margins(cx).is_none() {
            return Err("Enter margins in millimetres.".into());
        }
        let pages = panel.pages(document.page_count(), cx)?;
        document.crop_pages(&pages, crop.margins).map_err(|e| format!("Could not crop the pages: {}.", e.0).into())
    }

    fn typed_margins(&self, cx: &App) -> Option<Margins> {
        let panel = self.beside.as_ref()?;
        let all: Option<Vec<f32>> = (0..4).map(|i| Some(read_number(&panel.text(i, cx), "mm", 0.0..=5000.0)? * MM)).collect();
        all?.try_into().ok()
    }

    /// Takes over what was typed in the panel.
    pub(super) fn read_margins(&mut self, cx: &mut Context<Self>) {
        let typed = self.typed_margins(cx);
        let count = self.sizes.len();
        let Some(panel) = &mut self.beside else { return };
        let pages = panel.pages(count, cx);
        let Form::Crop(crop) = &mut panel.form else { return };
        match typed {
            // Only what was typed, as the fields are less exact than the frame.
            Some(typed) => {
                for (now, typed) in crop.margins.iter_mut().zip(typed) {
                    if (typed - *now).abs() > 0.06 * MM {
                        *now = typed;
                    }
                }
            }
            None => panel.problem = Some("Enter margins in millimetres.".into()),
        }
        panel.problem = panel.problem.take().or(pages.err());
    }

    fn set_margins(&mut self, margins: Margins, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.beside else { return };
        if let Form::Crop(crop) = &mut panel.form {
            crop.margins = margins;
        }
        margins.iter().enumerate().for_each(|(i, m)| panel.set(i, short(m / MM), cx));
        self.beside_changed(cx);
    }

    /// The frame on a page, or none if it is not one of those to crop.
    fn frame_on(&self, page: usize, cx: &App) -> Option<Margins> {
        let panel = self.beside.as_ref()?;
        let Form::Crop(crop) = &panel.form else { return None };
        let is_in = panel.pages(self.sizes.len(), cx).is_ok_and(|all| all.binary_search(&page).is_ok());
        is_in.then_some(crop.margins)
    }

    fn crop_hit(&self, cx: &App) -> Option<Hit> {
        let (page, x, y) = self.point_on_page(self.mouse);
        hit(self.frame_on(page, cx)?, self.sizes[page], (x, y), REACH / self.zoom)
    }

    pub(super) fn crop_cursor(&self, cx: &App) -> Option<CursorStyle> {
        cursor(self.crop_hit(cx))
    }

    /// A press on the pages while a panel is beside them.
    pub(super) fn beside_down(&mut self, cx: &mut Context<Self>) {
        let (page, x, y) = self.point_on_page(self.mouse);
        let was = self.base().map(|b| b.margins(page));
        let Some(panel) = &mut self.beside else { return };
        if !matches!(panel.form, Form::Crop(_)) {
            return;
        }
        // Another page can be cropped instead with a press on it.
        if panel.which == Which::Current && panel.page != page {
            panel.page = page;
            return self.set_margins(was.unwrap_or_default(), cx);
        }
        let hit = self.crop_hit(cx);
        if let Some(hit) = hit
            && let Some(Form::Crop(crop)) = self.beside.as_mut().map(|p| &mut p.form)
        {
            crop.held = Some((hit, (x, y), crop.margins));
            self.drag = Some(Drag::Crop(page));
        }
    }

    pub(super) fn drag_crop(&mut self, page: usize, cx: &mut Context<Self>) {
        let (left, top) = self.place(page);
        let at = self.local(self.mouse);
        let (x, y) = ((at.0 - left) / self.zoom, (at.1 - top) / self.zoom);
        let Some(Form::Crop(crop)) = self.beside.as_ref().map(|p| &p.form) else { return };
        let (Some((hit, from, start)), Some(size)) = (crop.held, self.sizes.get(page).copied()) else { return };
        self.set_margins(dragged(hit, start, size, (x - from.0, y - from.1)), cx);
    }

    /// Finds the content of all the pages, and leaves as much of each as the one with the most needs.
    fn find_margins(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else { return };
        let Some(panel) = &mut self.beside else { return };
        let Ok(pages) = panel.pages(document.page_count(), cx) else { return };
        let Form::Crop(crop) = &mut panel.form else { return };
        crop.work = Some(cx.spawn(async move |this, cx| {
            let mut least: Option<Margins> = None;
            for page in pages {
                let document = document.clone();
                let found = cx.background_executor().spawn(async move { document.white_margins(page) }).await;
                if let Some(found) = found {
                    least = Some(least.map_or(found, |l| std::array::from_fn(|i| l[i].min(found[i]))));
                }
                if cfg!(target_family = "wasm") {
                    // Everything runs between frames there.
                    cx.background_executor().timer(std::time::Duration::from_millis(5)).await;
                }
            }
            let _ = this.update(cx, |this, cx| {
                let Some(panel) = &mut this.beside else { return };
                if let Form::Crop(crop) = &mut panel.form {
                    crop.work = None;
                }
                match least {
                    Some(margins) => this.set_margins(margins, cx),
                    None => this.say("There is no content on these pages.", cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn draw_crop(&self, page: usize, t: Theme, cx: &App) -> Vec<AnyElement> {
        let is_open = matches!(self.beside.as_ref().map(|p| &p.form), Some(Form::Crop(_)));
        if !is_open {
            return vec![];
        }
        let own = self.frame_on(page, cx);
        // Other pages show what is cut off them now.
        let Some(m) = own.or_else(|| self.base().map(|b| b.margins(page))) else { return vec![] };
        let zoom = self.zoom;
        let (w, h) = (self.sizes[page].0 * zoom, self.sizes[page].1 * zoom);
        let (l, top) = ((m[0] * zoom).min(w), (m[1] * zoom).min(h));
        let (r, b) = ((w - m[2] * zoom).max(l), (h - m[3] * zoom).max(top));
        let part = |x: f32, y: f32, to_x: f32, to_y: f32| div().absolute().left(px(x)).top(px(y)).w(px(to_x - x)).h(px(to_y - y));
        let dark = |d: Div| d.bg(rgba(0x00000070)).into_any_element();
        let mut out = vec![dark(part(0.0, 0.0, w, top)), dark(part(0.0, b, w, h)), dark(part(0.0, top, l, b)), dark(part(r, top, w, b))];
        if own.is_none() {
            return out;
        }
        out.push(part(l, top, r, b).border_1().border_color(t.accent).into_any_element());
        for (x, y) in [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 0.5), (1.0, 0.5), (0.0, 1.0), (0.5, 1.0), (1.0, 1.0)] {
            let (x, y) = (l + (r - l) * x, top + (b - top) * y);
            let handle = part(x - 5.0, y - 5.0, x + 5.0, y + 5.0).rounded(px(2.0)).bg(white()).border_2().border_color(t.accent);
            out.push(handle.into_any_element());
        }
        out
    }

    pub(super) fn crop_rows(&self, t: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(panel) = &self.beside else { return vec![] };
        let Form::Crop(crop) = &panel.form else { return vec![] };
        let faint = |text: &'static str| div().text_color(t.faint).child(text);
        let field = |i: usize| {
            let name = faint(NAMES[i]).w(px(50.0)).flex_none();
            div().flex_1().min_w_0().flex().items_center().gap_1().child(name).child(boxed(&panel.fields[i], t).flex_1().min_w_0()).child(faint("mm"))
        };
        let pair = |a: usize, b: usize| div().flex().gap_4().child(field(a)).child(field(b));
        let page = panel.page.min(self.sizes.len().saturating_sub(1));
        let left = self.sizes.get(page).map(|s| (s.0 - crop.margins[0] - crop.margins[2], s.1 - crop.margins[1] - crop.margins[3]));
        let size = left.filter(|s| s.0 > 0.0 && s.1 > 0.0).map(|s| format!("Cropped page size: {} x {} mm", short(s.0 / MM), short(s.1 / MM)));
        let searching = crop.work.is_some();
        let find = text_button("crop-find", if searching { "Searching..." } else { "Remove white margins" }, false, t)
            .when(searching, |d| d.opacity(0.5))
            .on_click(cx.listener(|this, _, _, cx| {
                if !matches!(this.beside.as_ref().map(|p| &p.form), Some(Form::Crop(Crop { work: Some(_), .. }))) {
                    this.find_margins(cx);
                }
            }));
        let reset = text_button("crop-reset", "Reset", false, t).on_click(cx.listener(|this, _, _, cx| this.set_margins([0.0; 4], cx)));
        vec![
            faint("Drag the edges on the page, or enter margins.").into_any_element(),
            pair(0, 2).into_any_element(),
            pair(1, 3).into_any_element(),
            div().text_color(t.faint).children(size).into_any_element(),
            div().flex().gap_2().child(find).child(reset).into_any_element(),
            self.pages_row(t, cx).into_any_element(),
            faint("Cropped content is hidden, not deleted.").into_any_element(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::{dragged, hit};

    #[test]
    fn edges_corners_and_all_of_it() {
        let (m, size) = ([10.0, 20.0, 30.0, 40.0], (200.0, 300.0));
        assert_eq!(hit(m, size, (12.0, 100.0), 5.0), Some([true, false, false, false]));
        assert_eq!(hit(m, size, (168.0, 262.0), 5.0), Some([false, false, true, true]));
        assert_eq!(hit(m, size, (90.0, 100.0), 5.0), Some([true; 4]));
        assert_eq!(hit(m, size, (190.0, 100.0), 5.0), None);
        assert_eq!(dragged([true, false, false, false], m, size, (-50.0, 9.0)), [0.0, 20.0, 30.0, 40.0]);
        assert_eq!(dragged([false, false, true, true], m, size, (-10.0, -5.0)), [10.0, 20.0, 40.0, 45.0]);
        assert_eq!(dragged([true, false, false, false], m, size, (500.0, 0.0))[0], 161.0);
        assert_eq!(dragged([true; 4], m, size, (100.0, -5.0)), [40.0, 15.0, 0.0, 45.0]);
    }
}
