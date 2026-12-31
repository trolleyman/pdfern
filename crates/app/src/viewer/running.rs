//! Typing headers and footers on the page itself, and what the bar of their tool has for that. The panel for watermarks is here too.
use super::beside::{Form, MM, Which, labelled, read_number, short, written_pages};
use super::color::number;
use super::markup::{Kept, Opens, Spot, read_picture};
use super::repeated::entry;
use super::steps::Did;
use super::*;
use crate::field::Placed;
use pdfrond::{Extra, Facts, HeaderFooter, PLACEHOLDERS, Picture, Running, Show, Stamp, Watermark};

pub(super) struct Lines {
    /// How it was when the tool was chosen, and how it is now.
    was: HeaderFooter,
    pub(super) now: HeaderFooter,
    /// For the texts, from the left at the top to the right at the bottom.
    pub(super) fields: [Entity<Field>; SLOTS],
    margin: Entity<Field>,
    start: Entity<Field>,
    /// The text that is typed in, on the page itself, and which page that is. What the buttons insert goes into it too.
    last: usize,
    pub(super) page: usize,
    /// The one that is chosen of the pictures and other things that are on every page.
    chosen: Option<usize>,
    /// The chosen one while it is dragged: where that began, and what it was then.
    held: Option<(Spot, Extra)>,
    /// The document that has the parts of the new ones.
    pub(super) base: Option<Arc<Document>>,
    typed: Option<TypedPicture>,
}

/// What can be undone.
#[derive(Clone)]
pub(super) struct State {
    pub(super) now: HeaderFooter,
    base: Option<Arc<Document>>,
    slot: usize,
    selection: Range<usize>,
}

/// The text that is typed in as it will be on the page, drawn by the app itself so that it is there at once.
struct TypedPicture {
    /// The page, the text and the scale that it is for.
    of: (usize, usize, HeaderFooter, f32),
    image: Option<Arc<RenderImage>>,
    /// The part of the page, in pixels at that scale.
    area: [u32; 4],
    /// How far from the left of the page it goes.
    ends: (f32, f32),
    /// Where the parts are that stand for something, from and to.
    filled: Vec<(f32, f32)>,
    /// The top and the height of the line.
    top: f32,
    high: f32,
    /// Whether keys go to it.
    focused: bool,
    /// What the places of the characters are for.
    zoom: f32,
}

pub(super) struct Mark {
    pub(super) by_picture: bool,
    /// The picture, if one was chosen or is there already.
    picture: Option<Stamp>,
    under: bool,
    pub(super) has_old: bool,
}

/// Three at the top and three at the bottom.
const SLOTS: usize = 6;
// The fields of the watermark after its text.
const PART: usize = 1;
const ANGLE: usize = 2;
const OPACITY: usize = 3;

/// More pixels than this take too long to draw while typing.
const LARGEST: f32 = 4.0e6;

/// What the buttons insert, with their icons.
const INSERTS: [(&str, &str, &str); 4] =
    [("Page number", "page-number", PLACEHOLDERS[0]), ("Page count", "page-count", PLACEHOLDERS[1]), ("Date", "date", PLACEHOLDERS[2]), ("File name", "file-name", PLACEHOLDERS[3])];
const YES: [(bool, &str); 2] = [(true, "On"), (false, "Off")];
const KINDS: [(bool, &str); 2] = [(false, "Text"), (true, "Image")];
const PLACES: [(bool, &str); 2] = [(false, "In front of page"), (true, "Behind page")];
const ANGLES: [(Option<i32>, &str); 4] = [(Some(0), "0\u{B0}"), (Some(45), "45\u{B0}"), (Some(-45), "-45\u{B0}"), (Some(90), "90\u{B0}")];

impl Lines {
    pub(super) fn state(&self, cx: &App) -> State {
        State { now: self.now.clone(), base: self.base.clone(), slot: self.last, selection: self.fields[self.last].read(cx).selection() }
    }

    pub(super) fn go_to(&mut self, state: State, cx: &mut App) {
        (self.now, self.base, self.last, self.chosen, self.held) = (state.now, state.base, state.slot, None, None);
        let set = |field: &Entity<Field>, text: String, cx: &mut App| field.update(cx, |f, cx| f.set_text(text, cx));
        self.fields.iter().zip(&self.now.texts).for_each(|(f, text)| set(f, text.clone(), cx));
        set(&self.margin, short(self.now.margin / MM), cx);
        set(&self.start, self.now.start.to_string(), cx);
        let end = self.now.texts[self.last].len();
        self.fields[self.last].update(cx, |f, cx| f.select(state.selection.start.min(end)..state.selection.end.min(end), cx));
    }

    pub(super) fn differs(&self) -> bool {
        self.now != self.was || self.base.is_some()
    }

    /// Those that are in the list of the bar.
    pub(super) fn entries(&self) -> [Entity<Field>; 2] {
        [self.start.clone(), self.margin.clone()]
    }

    /// Takes over what was typed on the page.
    pub(super) fn typed(&mut self, slot: usize, cx: &App) -> Did {
        let new = self.fields[slot].read(cx).text().to_string();
        let old = std::mem::replace(&mut self.now.texts[slot], new);
        Did::between(&old, &self.now.texts[slot], false)
    }

    /// The same for one of the other fields. What is wrong with it, if anything.
    pub(super) fn entered(&mut self, field: &Entity<Field>, text: &str) -> Option<&'static str> {
        if *field == self.margin {
            let Some(margin) = read_number(text, "mm", 0.0..=500.0) else { return Some("Enter a margin from 0 to 500 mm") };
            self.now.margin = margin * MM;
        } else {
            let Some(start) = text.trim().parse().ok().filter(|n| *n < 1_000_000_000) else { return Some("Enter the number to start at") };
            self.now.start = start;
        }
        None
    }

    /// Whether a page has it, of so many.
    fn is_on(&self, page: usize) -> bool {
        let first = self.now.pages.as_ref().map_or(Some(0), |p| p.first().copied());
        let there = self.now.pages.as_ref().is_none_or(|p| p.contains(&page));
        there && !(self.now.skip_first && first == Some(page))
    }
}

impl Viewer {
    /// `numbers` puts page numbers at the bottom, if there is nothing yet.
    pub(super) fn open_header_footer(&mut self, numbers: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_some() {
            self.open_lines(self.current_page(), numbers, None, window, cx);
        }
    }

    /// `slot` is the text to type in.
    fn open_lines(&mut self, page: usize, numbers: bool, slot: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let options = &self.markup.options;
        let now = document.header_footer_at(page).unwrap_or(HeaderFooter {
            texts: Default::default(),
            size: options.header,
            margin: 12.7 * MM,
            color: self.markup.ink_of(markup::Tool::Lines).0,
            pages: None,
            skip_first: false,
            start: 1,
            extras: vec![],
        });
        let numbers = numbers && now.is_empty();
        let slot = slot.unwrap_or_else(|| if numbers { 4 } else { now.texts.iter().position(|t| !t.is_empty()).unwrap_or(1) });
        let fields = std::array::from_fn(|i| {
            let field = entry("", now.texts[i].clone(), cx);
            field.update(cx, |f, _| f.wholes = &PLACEHOLDERS);
            field
        });
        let (margin, start) = (entry("mm", short(now.margin / MM), cx), entry("1", now.start.to_string(), cx));
        let lines = Lines { was: now.clone(), now, fields, margin, start, last: slot, page, chosen: None, held: None, base: None, typed: None };
        self.repeat(lines, window, cx);
        self.show_slot(page, slot);
        if !self.is_small() {
            self.refocus(window, cx);
        }
        if numbers {
            self.insert_placeholder(PLACEHOLDERS[0], window, cx);
        }
    }

    /// Scrolls to where a text is typed, if it is out of sight or below the bars.
    fn show_slot(&mut self, page: usize, slot: usize) {
        let below = self.repeated.as_ref().map_or(0.0, |r| r.below);
        let (top, bottom) = (self.top(page) - self.gap() / 2.0, self.top(page) + self.sizes[page].1 * self.zoom + self.gap() / 2.0 + below);
        if slot >= SLOTS / 2 && bottom > self.scroll.1 + self.view.1 {
            self.scroll_to(self.scroll.0, bottom - self.view.1);
        } else if slot < SLOTS / 2 && top < self.scroll.1 {
            self.scroll_to(self.scroll.0, top);
        }
    }

    /// Runs something with what the date and so on are.
    fn with_facts<R>(&self, then: impl FnOnce(Facts) -> R) -> R {
        let (date, time) = comments::today();
        then(Facts { date: &date, file: &self.name, time: &time })
    }

    /// A version with the header and footer as they are now, on all pages or just some of them.
    pub(super) fn with_lines(&self, document: &Document, only: Option<&[usize]>) -> Result<Document, SharedString> {
        let Some(lines) = self.lines_now() else { return Err(SharedString::default()) };
        let new = self.with_facts(|facts| match only {
            // What is being typed is drawn over the page, which is without it until then.
            Some(only) if only.contains(&lines.page) => {
                let mut rest = lines.now.clone();
                rest.texts[lines.last].clear();
                let others: Vec<usize> = only.iter().copied().filter(|p| *p != lines.page).collect();
                let new = document.with_header_footer(Some(&rest), facts, Some(&[lines.page]));
                new.and_then(|new| new.with_header_footer(Some(&lines.now), facts, Some(&others)))
            }
            _ => document.with_header_footer(Some(&lines.now), facts, only),
        });
        new.map_err(|e| format!("Could not change the pages: {}", e.0).into())
    }

    /// Takes off what is there, also from other programs.
    pub(super) fn remove_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.base().filter(|_| self.repeated.is_some()) else { return };
        let new = self.with_facts(|facts| document.with_header_footer(None, facts, None));
        self.drop_repeated(cx);
        self.markup.list = None;
        self.focus.focus(window, cx);
        match new {
            Ok(new) if document.has_running(Running::HeaderFooter) => self.edit(new, "remove header and footer", cx),
            Ok(_) => self.abandon(cx),
            Err(e) => {
                self.abandon(cx);
                self.say(format!("Could not change the pages: {}", e.0), cx);
            }
        }
        self.scroll_by(0.0, 0.0);
        cx.notify();
    }

    /// Before saving, which keeps what was typed: the page, the text and what is selected in it.
    pub(super) fn pause_lines(&self, cx: &App) -> Option<(usize, usize, Range<usize>)> {
        self.lines_now().map(|l| (l.page, l.last, l.fields[l.last].read(cx).selection()))
    }

    /// Goes on typing where that was.
    pub(super) fn resume_lines(&mut self, paused: Option<(usize, usize, Range<usize>)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((page, slot, selection)) = paused else { return };
        self.open_lines(page, false, Some(slot), window, cx);
        if let Some(lines) = self.lines_now().filter(|l| l.now.texts[slot].len() >= selection.end) {
            lines.fields[slot].clone().update(cx, |f, cx| f.select(selection, cx));
        }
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
        let Some(document) = self.base().filter(|_| self.beside.is_some()) else { return };
        let (_, time) = comments::today();
        let facts = Facts { date: "", file: "", time: &time };
        let new = document.with_watermark(None, facts, None);
        self.beside = None;
        self.focus.focus(window, cx);
        match new {
            Ok(new) => self.edit(new, "remove watermark", cx),
            Err(e) => {
                self.abandon(cx);
                self.say(format!("Could not change the pages: {}", e.0), cx);
            }
        }
    }

    fn insert_placeholder(&mut self, text: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lines) = self.lines_mut() else { return };
        lines.chosen = None;
        lines.fields[lines.last].clone().update(cx, |f, cx| {
            let part = f.selection();
            f.replace(part, text, window, cx);
        });
        self.refocus(window, cx);
    }

    // The options of the tool

    pub(super) fn line_size(&self) -> f32 {
        self.lines_now().map_or(self.markup.options.header, |l| l.now.size)
    }

    pub(super) fn use_line_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.markup.options.header = size;
        if let Some(lines) = self.lines_mut() {
            lines.now.size = size;
        }
        self.repeated_changed(Did::Look { held: false }, cx);
    }

    pub(super) fn line_color(&self) -> Option<pdfrond::Rgb> {
        self.lines_now().map(|l| l.now.color)
    }

    /// `held` while it is still being picked.
    pub(super) fn use_line_color(&mut self, color: pdfrond::Rgb, held: bool, cx: &mut Context<Self>) {
        if let Some(lines) = self.lines_mut().filter(|l| l.now.color != color) {
            lines.now.color = color;
            self.repeated_changed(Did::Look { held }, cx);
        }
    }

    // On the page

    fn lines_now(&self) -> Option<&Lines> {
        self.repeated.as_ref().map(|r| &r.lines)
    }

    fn lines_mut(&mut self) -> Option<&mut Lines> {
        self.repeated.as_mut().map(|r| &mut r.lines)
    }

    /// The field that keys go to, unless something else is chosen.
    pub(super) fn line_field(&self) -> Option<&Entity<Field>> {
        self.lines_now().filter(|l| l.chosen.is_none()).map(|l| &l.fields[l.last])
    }

    /// Where a text of the header or footer is typed on a page, if it is not longer than that.
    fn slot_rect(&self, page: usize, slot: usize) -> [f32; 4] {
        let (size, margin) = self.lines_now().map_or((10.0, 12.7 * MM), |l| (l.now.size, l.now.margin));
        let (w, h) = self.sizes[page];
        let third = (w - 2.0 * margin).max(60.0) / 3.0;
        let left = margin + third * (slot % 3) as f32;
        let high = (1.5 * size).max(12.0 / self.zoom);
        let top = if slot < 3 { margin - 0.4 * size } else { h - margin + 0.25 * size - high };
        [left, top, left + third, top + high]
    }

    /// The same for the one that is typed in, with all of its text.
    fn typed_rect(&self) -> Option<[f32; 4]> {
        let lines = self.lines_now()?;
        let [l, t, r, b] = self.slot_rect(lines.page, lines.last);
        let typed = lines.typed.as_ref().filter(|_| !lines.now.texts[lines.last].trim().is_empty());
        // Longer text goes over its neighbours, as it does on the page.
        let [left, right] = typed.map_or([l, r], |p| [p.ends.0 - 3.0, p.ends.1 + 3.0]);
        let past = |v: f32, edge: f32| if (v - edge).abs() <= 3.0 { edge } else { v };
        Some([l.min(past(left, l)), t, r.max(past(right, r)), b])
    }

    /// The text that a point on a page is for, if it is close to the top or bottom.
    fn slot_at(&self, page: usize, (x, y): Spot) -> Option<usize> {
        let (w, h) = self.sizes[page];
        let (top, bottom) = (self.slot_rect(page, 0)[3] + 8.0, self.slot_rect(page, 3)[1] - 8.0);
        if !(0.0..=w).contains(&x) || !(0.0..=h).contains(&y) {
            return None;
        }
        let lines = self.lines_now()?;
        if page == lines.page && self.typed_rect().is_some_and(|r| holds(r, (x, y))) {
            // It can be longer than its part of the page.
            return Some(lines.last);
        }
        let across = ((x / w * 3.0) as usize).min(2);
        if y < top.max(0.06 * h) { Some(across) } else { (y > bottom.min(0.94 * h)).then_some(3 + across) }
    }

    fn extra_at(&self, page: usize, at: Spot) -> Option<usize> {
        let size = self.sizes[page];
        self.lines_now()?.now.extras.iter().rposition(|e| holds(rect_on(e, size), at))
    }

    /// Goes on typing in another text, maybe on another page.
    pub(super) fn type_line(&mut self, page: usize, slot: usize, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.typed_picture();
        let Some(lines) = self.lines_mut() else { return };
        let moved = (lines.page, lines.last) != (page, slot);
        (lines.page, lines.last, lines.chosen) = (page, slot, None);
        let end = lines.now.texts[slot].len();
        lines.fields[slot].clone().update(cx, |f, cx| f.select(end..end, cx));
        self.note_place(cx);
        self.refocus(window, cx);
        self.show_slot(page, slot);
        if moved {
            self.show_again(cx);
            old.into_iter().for_each(|(page, what)| self.keep_until_drawn(page, what));
        }
        cx.notify();
    }

    /// What was typed in last, to show it until its page does.
    pub(super) fn typed_picture(&mut self) -> Option<(usize, Kept)> {
        let lines = self.lines_mut()?;
        let typed = lines.typed.take()?;
        let there = lines.is_on(typed.of.0);
        let image = typed.image?;
        if !there {
            self.retired.push(image);
            return None;
        }
        Some((typed.of.0, Kept::Part(image, typed.area, typed.of.3)))
    }

    /// Draws the text that is typed in if it changed, and tells its field where the characters are. Called before each frame.
    pub(super) fn follow_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (zoom, visible) = (self.zoom, self.visible());
        let Some(lines) = self.lines_now().filter(|l| visible.contains(&l.page)) else { return };
        let field = lines.fields[lines.last].clone();
        if lines.fields.iter().any(|f| *f != field && f.read(cx).is_focused(window)) {
            // Undoing went back to another text.
            field.focus_handle(cx).focus(window, cx);
        }
        let Some(lines) = self.lines_now() else { return };
        let focused = field.read(cx).is_focused(window);
        let (page, slot, size) = (lines.page, lines.last, self.sizes[lines.page]);
        let scale = (zoom * self.pixels).min((LARGEST / (size.0 * lines.now.size * 1.5).max(1.0)).sqrt());
        if let Some(typed) = self.lines_mut().and_then(|l| l.typed.as_mut()) {
            typed.focused = focused;
        }
        if lines_match(self.lines_now(), page, slot, (scale, zoom)) {
            return;
        }
        let Some((wanted, document)) = self.lines_now().map(|l| l.now.clone()).zip(self.document.clone()) else { return };
        let line = match self.with_facts(|facts| document.typed_line(&wanted, slot, page, facts)) {
            Ok(line) => line,
            Err(e) => return log::warn!("the header can't be shown: {}", e.0),
        };
        let place = |at: usize| line.places.iter().rfind(|p| p.0 <= at).map_or(0.0, |p| p.1);
        let ends = (place(0), place(usize::MAX));
        let (top, high) = (line.base - 0.88 * wanted.size, 1.16 * wanted.size);
        // Some letters reach further than their line.
        let reach = 0.4 * wanted.size;
        let (area, _) = float::area_of([ends.0 - reach, top - reach, ends.1 + reach, top + high + reach], size, scale);
        let shown = !wanted.texts[slot].trim().is_empty() && area[2] > 0 && area[3] > 0;
        let image = shown.then(|| line.alone.render_some(0, scale, area, Show::Bare).ok()).flatten().and_then(|mut r| {
            // GPUI wants BGRA.
            r.rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
            Some(Arc::new(RenderImage::new([image::Frame::new(image::RgbaImage::from_raw(r.width, r.height, r.rgba)?)])))
        });
        let row = line.places.iter().map(|p| (p.0, px(p.1 * zoom))).collect();
        let guide = Arc::new(Placed { rows: vec![row], row: px(high * zoom), tops: vec![] });
        field.update(cx, |f, _| f.guide = Some(guide));
        let filled = line.filled.iter().map(|p| (place(p.start), place(p.end))).collect();
        let new = TypedPicture { of: (page, slot, wanted, scale), image, area, ends, filled, top, high, focused, zoom };
        let old = self.lines_mut().and_then(|l| l.typed.replace(new));
        self.retired.extend(old.and_then(|o| o.image));
    }

    /// Where the mouse is in the text that is typed in, for its field.
    fn mouse_in_line(&self) -> Option<Point<Pixels>> {
        let lines = self.lines_now()?;
        let (x, y) = self.mouse_on(lines.page);
        Some(point(px(x * self.zoom), px((y - lines.typed.as_ref()?.top) * self.zoom)))
    }

    /// A press on the pages while headers and footers are edited. Whether it was for them.
    pub(super) fn lines_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (page, x, y) = self.point_on_page(e.position);
        if let Some(at) = self.extra_at(page, (x, y)) {
            if let Some(lines) = self.lines_mut() {
                lines.chosen = Some(at);
                lines.held = Some(((x, y), lines.now.extras[at].clone()));
            }
            self.drag = Some(Drag::Lines(page));
            return true;
        }
        let Some(slot) = self.slot_at(page, (x, y)) else { return false };
        // The press must not take the focus away again.
        window.prevent_default();
        self.type_line(page, slot, window, cx);
        // Another text has no places before it is drawn.
        self.follow_line(window, cx);
        if let (Some(at), Some(field)) = (self.mouse_in_line(), self.line_field().cloned()) {
            field.update(cx, |f, cx| f.press(at, e.modifiers.shift, e.click_count, window, cx));
            self.drag = Some(Drag::Lines(page));
        }
        true
    }

    /// Moves what is held, or selects text.
    pub(super) fn drag_lines(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (x, y) = self.mouse_on(page);
        let Some(lines) = self.lines_mut() else { return };
        let Some(at) = lines.chosen else {
            if let (Some(at), Some(field)) = (self.mouse_in_line(), self.line_field().cloned()) {
                field.update(cx, |f, cx| f.drag(at, window, cx));
            }
            return cx.notify();
        };
        if let Some((from, was)) = &lines.held {
            lines.now.extras[at] = was.moved(x - from.0, y - from.1);
            self.repeated_changed(Did::Look { held: true }, cx);
        }
    }

    /// Whether a finger there moves something.
    pub(super) fn finger_on_extra(&self) -> bool {
        let (page, x, y) = self.point_on_page(self.mouse);
        self.extra_at(page, (x, y)).is_some()
    }

    pub(super) fn lines_cursor(&self) -> Option<CursorStyle> {
        self.lines_now()?;
        let (page, x, y) = self.point_on_page(self.mouse);
        if self.extra_at(page, (x, y)).is_some() {
            return Some(CursorStyle::OpenHand);
        }
        self.slot_at(page, (x, y)).map(|_| CursorStyle::IBeam)
    }

    /// Lets go of the thing that is chosen. Whether there was one.
    pub(super) fn release_extra(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.lines_mut().is_some_and(|l| l.chosen.take().is_some())
    }

    /// The Delete key. Whether it was for something in the header or footer.
    pub(super) fn remove_extra(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(lines) = self.lines_mut() else { return false };
        if let Some(at) = lines.chosen.take() {
            lines.now.extras.remove(at);
            self.repeated_changed(Did::Replace, cx);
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
        let Some(base) = self.repeated_base() else { return };
        match (make(&base), self.lines_mut()) {
            (Ok((document, extras)), Some(lines)) => {
                lines.now.extras.extend(extras);
                (lines.page, lines.chosen, lines.base) = (page, lines.now.extras.len().checked_sub(1), Some(Arc::new(document)));
                self.repeated_changed(Did::Replace, cx);
            }
            (Err(e), _) => self.say(format!("Could not change the pages: {}", e.0), cx),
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
        let Some((page, slot, margin)) = self.lines_now().map(|l| (l.page, l.last, l.now.margin)) else { return };
        let (w, h) = self.sizes[page];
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
        let extra = lines.now.extras.remove(at);
        let Some(document) = self.repeated_base() else { return };
        let new = self.with_lines(&document, None).and_then(|new| new.single(&extra, page).map_err(|e| e.0.into()));
        self.drop_repeated(cx);
        self.focus.focus(window, cx);
        match new {
            Ok((new, id)) => {
                self.edit(new, "change header and footer", cx);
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
    pub(super) fn draw_lines(&self, t: Theme, cx: &App) -> Vec<AnyElement> {
        let Some(lines) = self.lines_now().filter(|l| self.visible().contains(&l.page)) else { return vec![] };
        let (page, zoom) = (lines.page, self.zoom);
        let placed = |r: [f32; 4]| {
            let ((l, top), (r, b)) = (self.on_view(page, (r[0], r[1])), self.on_view(page, (r[2], r[3])));
            div().absolute().left(px(l)).top(px(top)).w(px(r - l)).h(px(b - top))
        };
        let types = lines.chosen.is_none();
        let mut out = vec![];
        for (slot, name) in ["Left", "Centre", "Right"].into_iter().cycle().take(SLOTS).enumerate() {
            if slot == lines.last && types || !lines.now.texts[slot].trim().is_empty() {
                continue;
            }
            let name = div().text_size(px((lines.now.size * zoom).clamp(6.0, 12.0))).text_color(rgba(0x8a8a8aff)).child(name);
            let empty = placed(self.slot_rect(page, slot)).rounded(px(3.0)).flex().items_center().px(px(2.0));
            let empty = empty.border_1().border_dashed().border_color(rgba(0x9a9a9aa0));
            let empty = match slot % 3 {
                0 => empty,
                1 => empty.justify_center(),
                _ => empty.justify_end(),
            };
            out.push(empty.child(name).into_any_element());
        }
        if let (Some(typed), Some(rect)) = (&lines.typed, self.typed_rect()) {
            let part = |from: f32, to: f32| placed([from, typed.top, to, typed.top + typed.high]);
            if types {
                // Light text would not show on paper.
                let [r, g, b] = lines.now.color.map(u32::from);
                let is_light = r * 3 + g * 6 + b > 2000;
                let frame = placed(rect).rounded(px(3.0)).border_1().border_color(t.accent);
                out.push(frame.when(is_light, |d| d.bg(rgba(0x000000a0))).into_any_element());
                // What the page fills in by itself.
                out.extend(typed.filled.iter().map(|(from, to)| part(*from, *to).rounded(px(2.0)).bg(t.accent.opacity(0.22)).into_any_element()));
            }
            if let Some(image) = &typed.image {
                let [x, y, w, h] = typed.area.map(|v| v as f32 / typed.of.3);
                let shown = placed([x, y, x + w, y + h]).child(img(image.clone()).size_full().object_fit(ObjectFit::Fill));
                // Fainter on a page that will be without it.
                out.push(shown.when(!lines.is_on(page), |d| d.opacity(0.4)).into_any_element());
            }
            let field = &lines.fields[lines.last];
            let (cursor, selected) = field.read(cx).marks();
            let at = |b: &Bounds<Pixels>| (f32::from(b.left()) / zoom, f32::from(b.right()) / zoom);
            if types && typed.focused {
                out.extend(selected.iter().map(at).map(|(from, to)| part(from, to).bg(rgba(0x2a7fff50)).into_any_element()));
                out.extend(cursor.iter().map(at).map(|(from, _)| part(from, from).w(px(1.5)).bg(markup::color(lines.now.color)).into_any_element()));
            }
            // It draws nothing itself, and only takes keys.
            let w = self.sizes[page].0;
            out.push(placed([0.0, typed.top, w, typed.top + typed.high]).child(field.clone()).into_any_element());
        }
        if let Some(extra) = lines.chosen.and_then(|i| lines.now.extras.get(i)) {
            out.push(placed(rect_on(extra, self.sizes[page])).border_1().border_color(t.accent).into_any_element());
        }
        out
    }

    /// The buttons of the bar for what goes into the texts, and for things. In an upright bar they are pictures, as words are too wide.
    pub(super) fn line_groups(&self, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let upright = opens.is_upright();
        let group = || div().flex().when(upright, |d| d.flex_col()).flex_none().items_center().gap(px(2.0));
        let insert = |(name, icon, text): (&'static str, &'static str, &'static str)| {
            let button = if upright {
                icon_button(icon, name, Look::Normal, t)
            } else {
                let button = div().id(name).h(px(30.0)).px(px(8.0)).flex().items_center().rounded(px(6.0)).whitespace_nowrap();
                button.hover(|s| s.bg(t.hover)).active(|s| s.bg(t.pressed)).child(name)
            };
            button.on_click(cx.listener(move |this, _, window, cx| this.insert_placeholder(text, window, cx)))
        };
        let inserts = INSERTS.map(insert);
        // They are always there, so that choosing something moves nothing.
        let look = if self.lines_now().is_some_and(|l| l.chosen.is_some()) { Look::Normal } else { Look::Disabled };
        let picture = icon_button("picture", "Add an image", Look::Normal, t).on_click(cx.listener(|this, _, window, cx| this.choose_extra(window, cx)));
        let single = icon_button("page", "Only on this page", look, t).on_click(cx.listener(|this, _, window, cx| this.single_extra(window, cx)));
        let delete = icon_button("delete", "Delete (Del)", look, t).on_click(cx.listener(|this, _, _, cx| {
            this.remove_extra(cx);
        }));
        vec![group().children(inserts).into_any_element(), group().child(picture).child(single).child(delete).into_any_element()]
    }

    /// What is changed less often, for the list of the bar.
    pub(super) fn line_rows(&self, lines: &Lines, t: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let this = cx.weak_entity();
        let skip = move |skip: bool, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                if let Some(lines) = this.lines_mut() {
                    lines.now.skip_first = skip;
                }
                this.repeated_changed(Did::Look { held: false }, cx);
            });
        };
        let skip = div().id("skip-first").w(px(110.0)).flex_none().child(options(&YES, lines.now.skip_first, t, skip));
        let row = |name: &'static str| div().flex().items_center().gap_2().child(div().flex_1().child(name));
        let small = |field: &Entity<Field>| boxed(field, t).w(px(54.0)).flex_none();
        vec![
            row("Skip first page").child(skip).into_any_element(),
            row("Start numbering at").child(small(&lines.start)).into_any_element(),
            row("Margin").child(small(&lines.margin)).child(div().text_color(t.faint).child("mm")).into_any_element(),
        ]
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

/// Whether the picture of the typed text is still right.
fn lines_match(lines: Option<&Lines>, page: usize, slot: usize, scale: (f32, f32)) -> bool {
    let typed = lines.and_then(|l| Some((l.typed.as_ref()?, &l.now)));
    typed.is_some_and(|(typed, now)| (typed.of.0, typed.of.1, (typed.of.3, typed.zoom)) == (page, slot, scale) && typed.of.2 == *now)
}
