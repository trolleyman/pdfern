//! What the panels for headers, footers and watermarks have in them.
use super::beside::{Form, MM, Which, labelled, read_number, short, written_pages};
use super::color::number;
use super::markup::read_picture;
use super::*;
use pdfrond_pdf::{Facts, HeaderFooter, Picture, Running, Stamp, Watermark};

pub(super) struct Lines {
    skip_first: bool,
    /// There is one already, maybe from another program.
    pub(super) has_old: bool,
    /// The field that placeholders go into.
    last: usize,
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
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let old = document.header_footer();
        let mut now = old.unwrap_or(HeaderFooter {
            texts: Default::default(),
            size: 10.0,
            margin: 12.7 * MM,
            color: super::markup::STRONG[0],
            pages: None,
            skip_first: false,
            start: 1,
        });
        if numbers && now.is_empty() {
            now.texts[4] = "{page}".into();
        }
        if numbers {
            // To where they will be.
            let page = self.current_page();
            let bottom = self.top(page) + self.sizes[page].1 * self.zoom + self.gap() / 2.0;
            if bottom > self.scroll.1 + self.view.1 {
                self.scroll_to(self.scroll.0, bottom - self.view.1);
            }
        }
        let focus = if numbers { 4 } else { now.texts.iter().position(|t| !t.is_empty()).unwrap_or(0) };
        let mut fields: Vec<(&'static str, String)> = ["Left", "Centre", "Right"].into_iter().cycle().zip(now.texts.clone()).collect();
        fields.push(("pt", short(now.size)));
        fields.push(("mm", short(now.margin / MM)));
        fields.push(("1", now.start.to_string()));
        fields.push(("#1a1a1a", number(now.color)));
        fields.push(("2-10", range_text(now.pages, document.page_count())));
        let has_old = document.has_running(Running::HeaderFooter);
        let form = Form::Lines(Lines { skip_first: now.skip_first, has_old, last: focus });
        self.open_beside(form, fields, focus, window, cx);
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
            ("2-10", range_text(now.pages, document.page_count())),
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
            _ => {
                let pages = panel.pages(count, cx)?;
                let ends = (pages[0], pages[pages.len() - 1]);
                if ends.1 - ends.0 + 1 != pages.len() {
                    return Err("Enter a single range such as 2-10.".into());
                }
                Some(ends)
            }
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
                };
                document.with_header_footer(Some(&wanted), facts, only)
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
        let at = panel.fields[..SIZE].iter().position(|f| f.read(cx).is_focused(window)).unwrap_or(lines.last);
        lines.last = at;
        panel.fields[at].clone().update(cx, |f, cx| {
            let part = f.selection();
            f.replace(part, text, window, cx);
            let place = f.selection();
            f.take_focus(window, cx);
            f.select(place, cx);
        });
        self.beside_changed(cx);
    }

    /// Remembers which text was typed in last.
    pub(super) fn note_line(&mut self, window: &Window, cx: &App) {
        if let Some(panel) = &mut self.beside
            && let Form::Lines(lines) = &mut panel.form
            && let Some(at) = panel.fields[..SIZE].iter().position(|f| f.read(cx).is_focused(window))
        {
            lines.last = at;
        }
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
        let part = |name: &'static str, from: usize| {
            let names = ["Left", "Centre", "Right"].into_iter().zip(&panel.fields[from..from + 3]);
            div().flex().flex_col().gap(px(5.0)).child(div().font_weight(FontWeight::MEDIUM).child(name)).children(
                names.map(|(name, field)| labelled(name, t).child(boxed(field, t).flex_1().min_w_0())),
            )
        };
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
        vec![
            part("Header", 0).into_any_element(),
            part("Footer", 3).into_any_element(),
            insert.into_any_element(),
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

fn range_text(pages: Option<(usize, usize)>, count: usize) -> String {
    pages.map(|(first, last)| written_pages(&(first..=last.min(count.saturating_sub(1))).collect::<Vec<_>>())).unwrap_or_default()
}
