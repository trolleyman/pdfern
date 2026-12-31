//! What the panels for headers, footers and watermarks have in them, and typing headers and footers on the page itself.
use super::beside::{Form, MM, Which, labelled, read_number, short, written_pages};
use super::color::number;
use super::markup::{Spot, read_picture};
use super::*;
use pdfrond::{Extra, Facts, HeaderFooter, Picture, Running, Stamp, Watermark};

pub(super) struct Lines {
    skip_first: bool,
    /// There is one already, maybe from another program.
    pub(super) has_old: bool,
    /// The text that is typed in, on the page itself, and which page that is. Placeholders go into it too.
    last: usize,
    page: usize,
    /// Pictures and other things that are on every page, and the one that is chosen.
    extras: Vec<Extra>,
    chosen: Option<usize>,
    /// The chosen one while it is dragged: where that began, and what it was then.
    held: Option<(Spot, Extra)>,
    /// The document that has the parts of the new ones.
    base: Option<Arc<Document>>,
}

pub(super) struct Mark {
    pub(super) by_picture: bool,
    /// The picture, if one was chosen or is there already.
    picture: Option<Stamp>,
    under: bool,
    pub(super) has_old: bool,
}

// The fields of the header and footer after the six for text.
const SIZE: usize = 6;
const MARGIN: usize = 7;
const START: usize = 8;
// Those of the watermark after its text.
const PART: usize = 1;
const ANGLE: usize = 2;
const OPACITY: usize = 3;

const PLACEHOLDERS: [(&str, &str); 4] = [("Page number", "{page}"), ("Page count", "{pages}"), ("Date", "{date}"), ("File name", "{file}")];
const YES: [(bool, &str); 2] = [(true, "On"), (false, "Off")];
const KINDS: [(bool, &str); 2] = [(false, "Text"), (true, "Image")];
const PLACES: [(bool, &str); 2] = [(false, "In front of page"), (true, "Behind page")];
const ANGLES: [(Option<i32>, &str); 4] = [(Some(0), "0\u{B0}"), (Some(45), "45\u{B0}"), (Some(-45), "-45\u{B0}"), (Some(90), "90\u{B0}")];

impl Viewer {
    /// `numbers` puts page numbers at the bottom, if there is nothing yet.
    pub(super) fn open_header_footer(&mut self, numbers: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_lines(self.current_page(), numbers, None, window, cx);
    }

    /// `slot` is the text to type in.
    fn open_lines(&mut self, page: usize, numbers: bool, slot: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let old = document.header_footer_at(page);
        let mut now = old.unwrap_or(HeaderFooter {
            texts: Default::default(),
            size: 10.0,
            margin: 12.7 * MM,
            color: super::markup::STRONG[0],
            pages: None,
            skip_first: false,
            start: 1,
            extras: vec![],
        });
        if numbers && now.is_empty() {
            now.texts[4] = "{page}".into();
        }
        let focus = slot.unwrap_or_else(|| if numbers { 4 } else { now.texts.iter().position(|t| !t.is_empty()).unwrap_or(1) });
        // To where it is typed.
        let (top, bottom) = (self.top(page) - self.gap() / 2.0, self.top(page) + self.sizes[page].1 * self.zoom + self.gap() / 2.0);
        if focus >= 3 && bottom > self.scroll.1 + self.view.1 {
            self.scroll_to(self.scroll.0, bottom - self.view.1);
        } else if focus < 3 && top < self.scroll.1 {
            self.scroll_to(self.scroll.0, top);
        }
        let mut fields: Vec<(&'static str, String)> = ["Left", "Centre", "Right"].into_iter().cycle().zip(now.texts.clone()).collect();
        fields.push(("pt", short(now.size)));
        fields.push(("mm", short(now.margin / MM)));
        fields.push(("1", now.start.to_string()));
        fields.push(("#1a1a1a", number(now.color)));
        fields.push(("2-10", written_pages(now.pages.as_deref().unwrap_or_default())));
        let has_old = document.has_running(Running::HeaderFooter);
        let form = Form::Lines(Lines { skip_first: now.skip_first, has_old, last: focus, page, extras: now.extras, chosen: None, held: None, base: None });
        self.open_beside(form, fields, focus, window, cx);
        // Typing goes on after the text instead of replacing it.
        if let Some(field) = self.beside.as_ref().map(|p| p.fields[focus].clone()) {
            field.update(cx, |f, cx| {
                let end = f.text().len();
                f.select(end..end, cx);
            });
        }
        if let Some(panel) = &mut self.beside {
            panel.color = now.color;
            panel.which = if now.pages.is_some() { Which::Range } else { Which::All };
        }
        self.beside_changed(cx);
    }

    pub(super) fn open_watermark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let now = document.watermark().unwrap_or(Watermark {
            stamp: Stamp::Text(String::new()),
            size: 0.7,
            angle: 45.0,
            opacity: 0.25,
            color: super::markup::STRONG[0],
            under: false,
            pages: None,
        });
        let (text, picture) = match now.stamp {
            Stamp::Text(text) => (text, None),
            picture => (String::new(), Some(picture)),
        };
        let fields = vec![
            ("DRAFT", text),
            ("%", short(now.size * 100.0)),
            ("0", short(now.angle)),
            ("%", short(now.opacity * 100.0)),
            ("#1a1a1a", number(now.color)),
            ("2-10", written_pages(now.pages.as_deref().unwrap_or_default())),
        ];
        let by_picture = picture.is_some();
        let form = Form::Mark(Mark { by_picture, picture, under: now.under, has_old: document.has_running(Running::Watermark) });
        self.open_beside(form, fields, by_picture as usize, window, cx);
        if let Some(panel) = &mut self.beside {
            panel.color = now.color;
            panel.which = if now.pages.is_some() { Which::Range } else { Which::All };
        }
        self.beside_changed(cx);
    }

    /// A version with what the panel says, on all pages or just some of them.
    pub(super) fn with_running(&self, document: &Document, only: Option<&[usize]>, cx: &App) -> Result<Document, SharedString> {
        let Some(panel) = &self.beside else { return Err(SharedString::default()) };
        let count = document.page_count();
        let pages = match panel.which {
            Which::All => None,
            _ => Some(panel.pages(count, cx)?),
        };
        let read = |field: usize, unit: &str, range: std::ops::RangeInclusive<f32>, problem: &'static str| {
            read_number(&panel.text(field, cx), unit, range).ok_or(SharedString::from(problem))
        };
        let (date, time) = comments::today();
        let file = self.name.to_string();
        let facts = Facts { date: &date, file: &file, time: &time };
        let new = match &panel.form {
            Form::Lines(lines) => {
                let start = panel.text(START, cx);
                let wanted = HeaderFooter {
                    texts: std::array::from_fn(|i| panel.text(i, cx)),
                    size: read(SIZE, "pt", 1.0..=200.0, "Enter a font size from 1 to 200 pt.")?,
                    margin: read(MARGIN, "mm", 0.0..=500.0, "Enter a margin from 0 to 500 mm.")? * MM,
                    color: panel.color,
                    pages,
                    skip_first: lines.skip_first,
                    start: start.trim().parse().ok().filter(|n| *n < 1_000_000_000).ok_or("Enter the number to start at.")?,
                    extras: lines.extras.clone(),
                };
                match only {
                    // What is being typed is in a field at that place, so the page itself is without it.
                    Some(only) if only.contains(&lines.page) => {
                        let mut rest = wanted.clone();
                        rest.texts[lines.last].clear();
                        let others: Vec<usize> = only.iter().copied().filter(|p| *p != lines.page).collect();
                        let new = document.with_header_footer(Some(&rest), facts, Some(&[lines.page]));
                        new.and_then(|new| new.with_header_footer(Some(&wanted), facts, Some(&others)))
                    }
                    _ => document.with_header_footer(Some(&wanted), facts, only),
                }
            }
            Form::Mark(mark) => {
                let stamp = match &mark.picture {
                    Some(picture) if mark.by_picture => picture.clone(),
                    _ if mark.by_picture => Stamp::Text(String::new()),
                    _ => Stamp::Text(panel.text(0, cx)),
                };
                let wanted = Watermark {
                    stamp,
                    size: read(PART, "%", 1.0..=500.0, "Enter a size from 1 to 500%.")? / 100.0,
                    angle: read(ANGLE, "\u{B0}", -360.0..=360.0, "Enter an angle from -360 to 360.")?,
                    opacity: read(OPACITY, "%", 1.0..=100.0, "Enter an opacity from 1 to 100%.")? / 100.0,
                    color: panel.color,
                    under: mark.under,
                    pages,
                };
                document.with_watermark(Some(&wanted), facts, only)
            }
            Form::Crop(_) => return Err(SharedString::default()),
        };
        new.map_err(|e| format!("Could not change the pages: {}.", e.0).into())
    }

    /// Takes off what is there, also from other programs.
    pub(super) fn remove_running(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(panel), Some(document)) = (&self.beside, self.base()) else { return };
        let (_, time) = comments::today();
        let facts = Facts { date: "", file: "", time: &time };
        let new = match panel.form {
            Form::Lines(_) => document.with_header_footer(None, facts, None),
            _ => document.with_watermark(None, facts, None),
        };
        let what = if let Form::Lines(_) = panel.form { "remove header and footer" } else { "remove watermark" };
        self.beside = None;
        self.focus.focus(window, cx);
        match new {
            Ok(new) => self.edit(new, what, cx),
            Err(e) => {
                self.abandon(cx);
                self.say(format!("Could not change the pages: {}", e.0), cx);
            }
        }
    }

    fn insert_placeholder(&mut self, text: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.beside else { return };
        let Form::Lines(lines) = &mut panel.form else { return };
        // The buttons take the focus, so the field has to be the one from before.
        lines.chosen = None;
        let at = lines.last;
        panel.fields[at].clone().update(cx, |f, cx| {
            let part = f.selection();
            f.replace(part, text, window, cx);
            let place = f.selection();
            f.take_focus(window, cx);
            f.select(place, cx);
        });
        self.beside_changed(cx);
    }

    // On the page

    fn lines_now(&self) -> Option<&Lines> {
        match &self.beside.as_ref()?.form {
            Form::Lines(lines) => Some(lines),
            _ => None,
        }
    }

    fn lines_mut(&mut self) -> Option<&mut Lines> {
        match &mut self.beside.as_mut()?.form {
            Form::Lines(lines) => Some(lines),
            _ => None,
        }
    }

    /// The version that the panel changes.
    pub(super) fn beside_base(&self) -> Option<Arc<Document>> {
        self.lines_now().and_then(|l| l.base.clone()).or_else(|| self.base())
    }

    /// The size of the text and how far it is from the edges, or the usual while something else is entered.
    fn line_measures(&self, cx: &App) -> (f32, f32) {
        let Some(panel) = self.beside.as_ref().filter(|_| self.lines_now().is_some()) else { return (10.0, 12.7 * MM) };
        let size = read_number(&panel.text(SIZE, cx), "pt", 1.0..=200.0).unwrap_or(10.0);
        (size, read_number(&panel.text(MARGIN, cx), "mm", 0.0..=500.0).map_or(12.7 * MM, |m| m * MM))
    }

    /// Where a text of the header or footer is typed on a page.
    fn slot_rect(&self, page: usize, slot: usize, cx: &App) -> [f32; 4] {
        let ((size, margin), (w, h)) = (self.line_measures(cx), self.sizes[page]);
        let third = (w - 2.0 * margin).max(60.0) / 3.0;
        let left = margin + third * (slot % 3) as f32;
        let high = (1.5 * size).max(12.0 / self.zoom);
        let top = if slot < 3 { margin - 0.25 * size } else { h - margin + 0.25 * size - high };
        [left, top, left + third, top + high]
    }

    /// The text that a point on a page is for, if it is close to the top or bottom.
    fn slot_at(&self, page: usize, (x, y): Spot, cx: &App) -> Option<usize> {
        let (w, h) = self.sizes[page];
        let (top, bottom) = (self.slot_rect(page, 0, cx)[3] + 8.0, self.slot_rect(page, 3, cx)[1] - 8.0);
        if !(0.0..=w).contains(&x) || !(0.0..=h).contains(&y) {
            return None;
        }
        let across = ((x / w * 3.0) as usize).min(2);
        if y < top.max(0.06 * h) { Some(across) } else { (y > bottom.min(0.94 * h)).then_some(3 + across) }
    }

    fn extra_at(&self, page: usize, (x, y): Spot) -> Option<usize> {
        let size = self.sizes[page];
        self.lines_now()?.extras.iter().rposition(|e| holds(rect_on(e, size), (x, y)))
    }

    /// Goes on typing in another text, maybe on another page.
    fn type_line(&mut self, page: usize, slot: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lines) = self.lines_mut() else { return };
        (lines.page, lines.last, lines.chosen) = (page, slot, None);
        if let Some(field) = self.beside.as_ref().and_then(|p| p.fields.get(slot)).cloned() {
            field.update(cx, |f, cx| {
                let end = f.text().len();
                f.take_focus(window, cx);
                f.select(end..end, cx);
            });
        }
        self.beside_changed(cx);
    }

    /// The Tab key went to a field, which can be one on the page.
    pub(super) fn note_line(&mut self, field: usize, cx: &mut Context<Self>) {
        if let Some(lines) = self.lines_mut().filter(|l| field < SIZE && l.last != field) {
            (lines.last, lines.chosen) = (field, None);
            self.beside_changed(cx);
        }
    }

    /// A press on the pages while headers and footers are edited.
    pub(super) fn lines_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The other panels have fields of their own.
        if self.lines_now().is_none() {
            return;
        }
        let (page, x, y) = self.point_on_page(e.position);
        if let Some(at) = self.extra_at(page, (x, y)) {
            if let Some(lines) = self.lines_mut() {
                (lines.page, lines.chosen) = (page, Some(at));
                lines.held = Some(((x, y), lines.extras[at].clone()));
            }
            self.drag = Some(Drag::Extra(page));
            return self.beside_changed(cx);
        }
        if let Some(slot) = self.slot_at(page, (x, y), cx) {
            // The press must not take the focus away again.
            window.prevent_default();
            return self.type_line(page, slot, window, cx);
        }
        if e.click_count == 2 {
            // As in Word, that goes back to the rest of the page.
            return self.apply_beside(window, cx);
        }
        if let Some(lines) = self.lines_mut() {
            lines.chosen = None;
        }
    }

    pub(super) fn drag_extra(&mut self, page: usize, cx: &mut Context<Self>) {
        let (x, y) = self.mouse_on(page);
        if let Some(lines) = self.lines_mut()
            && let (Some((from, was)), Some(at)) = (&lines.held, lines.chosen)
        {
            lines.extras[at] = was.moved(x - from.0, y - from.1);
            self.beside_changed(cx);
        }
    }

    pub(super) fn lines_cursor(&self, cx: &App) -> Option<CursorStyle> {
        self.lines_now()?;
        let (page, x, y) = self.point_on_page(self.mouse);
        if self.extra_at(page, (x, y)).is_some() {
            return Some(CursorStyle::OpenHand);
        }
        self.slot_at(page, (x, y), cx).map(|_| CursorStyle::IBeam)
    }

    /// The Delete key. Whether it was for something in the header or footer.
    pub(super) fn remove_extra(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(lines) = self.lines_mut() else { return false };
        if let Some(at) = lines.chosen.take() {
            lines.extras.remove(at);
            self.beside_changed(cx);
        }
        true
    }

    /// Puts things that were added to a page into the header or footer, so that they are on every page.
    pub(super) fn repeat_things(&mut self, page: usize, ids: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        self.open_lines(page, false, None, window, cx);
        self.add_extras(page, |document| document.repeatable(page, ids), cx);
        self.focus.focus(window, cx);
    }

    fn add_extras(&mut self, page: usize, make: impl FnOnce(&Document) -> Result<(Document, Vec<Extra>), pdfrond::Error>, cx: &mut Context<Self>) {
        let Some(base) = self.beside_base() else { return };
        match (make(&base), self.lines_mut()) {
            (Ok((document, extras)), Some(lines)) => {
                lines.extras.extend(extras);
                (lines.page, lines.chosen, lines.base) = (page, lines.extras.len().checked_sub(1), Some(Arc::new(document)));
                self.beside_changed(cx);
            }
            (Err(e), _) => {
                self.leave_beside(cx);
                self.say(format!("Could not change the pages: {}", e.0), cx);
            }
            _ => {}
        }
    }

    fn choose_extra(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Pictures, window, cx);
        cx.spawn(async move |this, cx| {
            let chosen = match chosen.await {
                Ok(Some(file)) => file,
                Ok(None) => return,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
            };
            let picture: Result<Picture, String> =
                cx.background_executor().spawn(async move { read_picture(&chosen.data).ok_or(chosen.name) }).await;
            let _ = this.update(cx, |this, cx| match picture {
                Ok(picture) => this.add_extra_picture(&picture, cx),
                Err(name) => this.say(format!("Can't read {name}"), cx),
            });
        })
        .detach();
    }

    /// Puts a picture where the text is that was typed in last.
    fn add_extra_picture(&mut self, picture: &Picture, cx: &mut Context<Self>) {
        let Some((page, slot)) = self.lines_now().map(|l| (l.page, l.last)) else { return };
        let ((w, h), (_, margin)) = (self.sizes[page], self.line_measures(cx));
        let high = 36.0_f32.min(h / 4.0);
        let wide = (high * picture.width as f32 / picture.height.max(1) as f32).min(w / 2.0);
        let high = wide * picture.height as f32 / picture.width.max(1) as f32;
        let left = margin + (w - 2.0 * margin - wide) * (slot % 3) as f32 / 2.0;
        let top = if slot < 3 { margin.min(20.0) } else { h - margin.min(20.0) - high };
        let shape = pdfrond::Shape::new([left, top, left + wide, top + high]);
        let make = |document: &Document| {
            let (new, id) = document.annotate(page, pdfrond::New::Picture { shape, picture })?;
            new.repeatable(page, &[id])
        };
        self.add_extras(page, make, cx);
    }

    /// Takes the chosen thing out of the header or footer and leaves it on this page only, where it can be changed like anything else.
    fn single_extra(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lines) = self.lines_mut() else { return };
        let (page, Some(at)) = (lines.page, lines.chosen.take()) else { return };
        let extra = lines.extras.remove(at);
        let Some(document) = self.beside_base() else { return };
        let new = self.with_running(&document, None, cx).and_then(|new| new.single(&extra, page).map_err(|e| e.0.into()));
        self.beside = None;
        self.focus.focus(window, cx);
        match new {
            Ok((new, id)) => {
                self.edit(new, "header and footer", cx);
                self.markup.choose((page, id));
            }
            Err(problem) => {
                self.abandon(cx);
                self.say(problem, cx);
            }
        }
        cx.notify();
    }

    /// Whether a header or footer has something there.
    pub(super) fn on_running(&self, page: usize, at: Spot) -> bool {
        let document = self.document.as_ref().filter(|d| d.has_running(Running::HeaderFooter));
        document.is_some_and(|d| d.running_areas(page).iter().any(|r| holds(*r, at)))
    }

    /// Two presses at the top or bottom of a page, where nothing else is. Whether that opened the header and footer.
    pub(super) fn running_at(&mut self, page: usize, at: Spot, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(document) = self.document.clone() else { return false };
        let Some((w, h)) = self.sizes.get(page).copied() else { return false };
        let near = |r: &[f32; 4]| at.0 > r[0] - 2.0 && at.0 < r[2] + 2.0 && at.1 > r[1] - 2.0 && at.1 < r[3] + 2.0;
        let own = document.has_running(Running::HeaderFooter).then(|| document.running_areas(page)).unwrap_or_default();
        let on_own = own.iter().any(near);
        // Text and other things of the page itself come first.
        let free = || {
            let at_edge = at.1 < 0.07 * h || at.1 > 0.93 * h;
            let inside = (0.0..=w).contains(&at.0) && (0.0..=h).contains(&at.1);
            inside && at_edge && !self.texts.get(&page).is_some_and(|t| t.is_over(at.0, at.1))
        };
        if !on_own && !free() {
            return false;
        }
        let across = ((at.0 / w * 3.0) as usize).min(2);
        // The text that is there, wherever its letters end.
        let across = own.iter().find(|r| near(r)).map_or(across, |r| match (r[0] + r[2]) / 2.0 {
            middle if (middle - w / 2.0).abs() < 0.08 * w => 1,
            _ if r[0] < w - r[2] => 0,
            _ => 2,
        });
        self.open_lines(page, false, Some(if at.1 < h / 2.0 { across } else { 3 + across }), window, cx);
        true
    }

    /// What is typed at the top and bottom of the pages, and frames around the rest.
    pub(super) fn draw_lines(&self, t: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (Some(panel), Some(lines)) = (&self.beside, self.lines_now()) else { return vec![] };
        if !self.visible().contains(&lines.page) {
            return vec![];
        }
        let (page, zoom) = (lines.page, self.zoom);
        let placed = |r: [f32; 4]| {
            let ((l, top), (r, b)) = (self.on_view(page, (r[0], r[1])), self.on_view(page, (r[2], r[3])));
            div().absolute().left(px(l)).top(px(top)).w(px(r - l)).h(px(b - top))
        };
        let (size, _) = self.line_measures(cx);
        let mut out = vec![];
        for (slot, name) in ["Left", "Centre", "Right"].into_iter().cycle().take(SIZE).enumerate() {
            let mut rect = self.slot_rect(page, slot, cx);
            let typed = slot == lines.last && lines.chosen.is_none();
            if typed && panel.text(slot, cx).chars().count() as f32 * 0.55 * size > rect[2] - rect[0] {
                // Long text goes over its neighbours, as it does on the page.
                (rect[0], rect[2]) = (self.slot_rect(page, 0, cx)[0], self.slot_rect(page, 2, cx)[2]);
            }
            let at = placed(rect).rounded(px(3.0));
            if typed {
                // Light text is typed on something dark.
                let [r, g, b] = panel.color.map(u32::from);
                let below = if r * 3 + g * 6 + b > 2000 { rgba(0x303030ff) } else { rgba(0xffffffff) };
                let field = at
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .px(px(2.0))
                    .bg(below)
                    .border_1()
                    .border_color(t.accent)
                    .text_size(px((size * zoom).max(9.0)))
                    .text_color(super::markup::color(panel.color))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().flex_1().min_w_0().child(panel.fields[slot].clone()));
                out.push(field.into_any_element());
            } else if panel.text(slot, cx).trim().is_empty() {
                let name = div().text_size(px((size * zoom).clamp(6.0, 12.0))).text_color(rgba(0x8a8a8aff)).child(name);
                let empty = at.flex().items_center().px(px(2.0)).border_1().border_dashed().border_color(rgba(0x9a9a9aa0));
                let empty = match slot % 3 {
                    0 => empty,
                    1 => empty.justify_center(),
                    _ => empty.justify_end(),
                };
                out.push(empty.child(name).into_any_element());
            }
        }
        if let Some(extra) = lines.chosen.and_then(|i| lines.extras.get(i)) {
            out.push(placed(rect_on(extra, self.sizes[page])).border_1().border_color(t.accent).into_any_element());
        }
        out
    }

    fn choose_watermark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Pictures, window, cx);
        cx.spawn(async move |this, cx| {
            let chosen = match chosen.await {
                Ok(Some(file)) => file,
                Ok(None) => return,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
            };
            let picture: Result<Picture, String> =
                cx.background_executor().spawn(async move { read_picture(&chosen.data).ok_or(chosen.name) }).await;
            let _ = this.update(cx, |this, cx| match (picture, this.beside.as_mut().map(|p| &mut p.form)) {
                (Ok(picture), Some(Form::Mark(mark))) => {
                    mark.picture = Some(Stamp::Picture(Arc::new(picture)));
                    this.beside_changed(cx);
                }
                (Err(name), _) => this.say(format!("Can't read {name}"), cx),
                _ => {}
            });
        })
        .detach();
    }

    pub(super) fn line_rows(&self, t: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(panel) = &self.beside else { return vec![] };
        let Form::Lines(lines) = &panel.form else { return vec![] };
        let insert = |(name, text): (&'static str, &'static str)| {
            text_button(name, name, false, t).px_2().py(px(3.0)).text_size(px(12.0)).on_click(cx.listener(move |this, _, window, cx| {
                this.insert_placeholder(text, window, cx);
            }))
        };
        let insert = div().flex().justify_between().children(PLACEHOLDERS.map(insert));
        let small = |field: usize| boxed(&panel.fields[field], t).w(px(50.0)).flex_none();
        let faint = |text: &'static str| div().text_color(t.faint).child(text);
        let sizes = labelled("Font size", t).child(small(SIZE)).child(faint("pt")).child(div().flex_1()).child(faint("Margin")).child(small(MARGIN)).child(faint("mm"));
        let this = cx.weak_entity();
        let skip = move |skip: bool, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                if let Some(Form::Lines(lines)) = this.beside.as_mut().map(|p| &mut p.form) {
                    lines.skip_first = skip;
                }
                this.beside_changed(cx);
            });
        };
        let skip = div().id("skip-first").w(px(110.0)).flex_none().child(options(&YES, lines.skip_first, t, skip));
        let row = || div().flex().items_center().gap_2();
        let picture = text_button("add-extra", "Add image...", false, t).on_click(cx.listener(|this, _, window, cx| this.choose_extra(window, cx)));
        let things = match lines.chosen {
            Some(_) => {
                let single = text_button("single-extra", "Only on this page", false, t);
                let remove = text_button("remove-extra", "Remove", false, t);
                row()
                    .child(single.on_click(cx.listener(|this, _, window, cx| this.single_extra(window, cx))))
                    .child(remove.on_click(cx.listener(|this, _, _, cx| {
                        this.remove_extra(cx);
                    })))
            }
            None => row().child(picture),
        };
        vec![
            faint("Type at the top or bottom of the page.").into_any_element(),
            insert.into_any_element(),
            things.into_any_element(),
            sizes.into_any_element(),
            self.color_row(t, cx).into_any_element(),
            self.pages_row(t, cx).into_any_element(),
            row().child(div().flex_1().child("Skip first page")).child(skip).into_any_element(),
            row().child(div().flex_1().child("Start numbering at")).child(small(START)).into_any_element(),
        ]
    }

    pub(super) fn mark_rows(&self, t: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(panel) = &self.beside else { return vec![] };
        let Form::Mark(mark) = &panel.form else { return vec![] };
        let this = cx.weak_entity();
        let set = move |change: &dyn Fn(&mut Mark), cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                if let Some(Form::Mark(mark)) = this.beside.as_mut().map(|p| &mut p.form) {
                    change(mark);
                }
                this.beside_changed(cx);
            });
        };
        let kind = {
            let set = set.clone();
            options(&KINDS, mark.by_picture, t, move |by: bool, _: &mut Window, cx: &mut App| set(&|m| m.by_picture = by, cx))
        };
        let place = options(&PLACES, mark.under, t, move |under: bool, _: &mut Window, cx: &mut App| set(&|m| m.under = under, cx));
        let source = if mark.by_picture {
            let size = match &mark.picture {
                Some(Stamp::Picture(p)) => format!("{} x {} pixels", p.width, p.height),
                Some(Stamp::Kept(_, w, h)) => format!("{w} x {h} pixels"),
                _ => String::new(),
            };
            let button = text_button("mark-picture", if mark.picture.is_some() { "Change image..." } else { "Choose image..." }, false, t);
            let button = button.on_click(cx.listener(|this, _, window, cx| this.choose_watermark(window, cx)));
            div().flex().items_center().gap_3().child(button).child(div().text_color(t.faint).child(size))
        } else {
            boxed(&panel.fields[0], t)
        };
        let this = cx.weak_entity();
        let turn = move |angle: Option<i32>, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                if let (Some(panel), Some(angle)) = (&this.beside, angle) {
                    panel.set(ANGLE, angle.to_string(), cx);
                }
                this.beside_changed(cx);
            });
        };
        let angle: Option<i32> = panel.text(ANGLE, cx).trim().parse().ok();
        let small = |field: usize| boxed(&panel.fields[field], t).w(px(50.0)).flex_none();
        let faint = |text: &'static str| div().text_color(t.faint).child(text);
        let sizes = labelled("Size", t).child(small(PART)).child(faint("%")).child(div().flex_1()).child(faint("Opacity")).child(small(OPACITY)).child(faint("%"));
        let angles = labelled("Angle", t).child(small(ANGLE)).child(div().id("mark-angles").flex_1().child(options(&ANGLES, angle, t, turn)));
        let mut rows = vec![
            div().id("mark-kind").child(kind).into_any_element(),
            source.into_any_element(),
            sizes.into_any_element(),
            angles.into_any_element(),
        ];
        if !mark.by_picture {
            rows.push(self.color_row(t, cx).into_any_element());
        }
        rows.push(div().id("mark-place").child(place).into_any_element());
        rows.push(self.pages_row(t, cx).into_any_element());
        rows
    }
}

fn holds(r: [f32; 4], (x, y): Spot) -> bool {
    x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3]
}

/// Where something of the header or footer is on a page of this size.
fn rect_on(extra: &Extra, size: (f32, f32)) -> [f32; 4] {
    let ((x, y), [l, t, r, b]) = (extra.shift(size), extra.rect);
    [l + x, t + y, r + x, b + y]
}
