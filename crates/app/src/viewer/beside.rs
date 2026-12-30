//! The panels beside the pages for headers and footers, watermarks and cropping. Unlike others they do not cover the pages, which
//! show what will come of it. Until it is applied, the version before is kept as for any change that is still going on.
use super::color::{from_number, number};
use super::markup::{STRONG, color};
use super::*;
use pdfrond_pdf::Rgb;

const WIDTH: f32 = 336.0;
/// Points in a millimetre.
pub(super) const MM: f32 = 72.0 / 25.4;

/// The panel while it is open.
pub(super) struct Beside {
    pub(super) form: Form,
    /// In the order of the Tab key. The last is for the pages.
    pub(super) fields: Vec<Entity<Field>>,
    pub(super) which: Which,
    /// The current page when it was opened.
    pub(super) page: usize,
    pub(super) color: Rgb,
    /// The pages that show it already.
    shown: HashSet<usize>,
    pub(super) problem: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

pub(super) enum Form {
    Lines(running::Lines),
    Mark(running::Mark),
    Crop(crop::Crop),
}

/// Which pages it is for.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Which {
    All,
    Current,
    Range,
}

pub(super) const WHICH: [(Which, &str); 3] = [(Which::All, "All"), (Which::Current, "Current"), (Which::Range, "Range")];

/// Pages as people write them, such as `1-3, 5`. They count from 1, and here from 0.
pub(super) fn read_pages(text: &str, count: usize) -> Option<Vec<usize>> {
    let mut pages = BTreeSet::new();
    for part in text.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        let (first, last) = part.split_once(['-', '\u{2013}']).unwrap_or((part, part));
        let first: usize = first.trim().parse().ok()?;
        // An open end goes to the last page.
        let last: usize = if last.trim().is_empty() { count } else { last.trim().parse().ok()? };
        if first == 0 || first > last || first > count {
            return None;
        }
        pages.extend(first - 1..last.min(count));
    }
    (!pages.is_empty()).then(|| pages.into_iter().collect())
}

/// The other way around.
pub(super) fn written_pages(pages: &[usize]) -> String {
    let mut out: Vec<(usize, usize)> = vec![];
    for page in pages {
        match out.last_mut() {
            Some((_, last)) if *last + 1 == *page => *last = *page,
            _ => out.push((*page, *page)),
        }
    }
    let part = |(a, b): &(usize, usize)| if a == b { format!("{}", a + 1) } else { format!("{}-{}", a + 1, b + 1) };
    out.iter().map(part).collect::<Vec<_>>().join(", ")
}

/// A number with its unit or without, in a range.
pub(super) fn read_number(text: &str, unit: &str, range: std::ops::RangeInclusive<f32>) -> Option<f32> {
    let number: f32 = text.trim().trim_end_matches(unit).trim_end().replace(',', ".").parse().ok()?;
    range.contains(&number).then_some(number)
}

/// A number with at most one decimal.
pub(super) fn short(v: f32) -> String {
    let text = format!("{v:.1}");
    let text = text.strip_suffix(".0").unwrap_or(&text);
    if text == "-0" { "0".into() } else { text.into() }
}

impl Beside {
    pub(super) fn text(&self, field: usize, cx: &App) -> String {
        self.fields[field].read(cx).text().to_string()
    }

    /// The pages it is for, or what is wrong with them.
    pub(super) fn pages(&self, count: usize, cx: &App) -> Result<Vec<usize>, SharedString> {
        match self.which {
            Which::All => Ok((0..count).collect()),
            Which::Current => Ok(vec![self.page.min(count.saturating_sub(1))]),
            Which::Range => read_pages(self.fields.last().map_or("", |f| f.read(cx).text()), count).ok_or("Enter pages such as 2-10.".into()),
        }
    }

    pub(super) fn set(&self, field: usize, text: String, cx: &mut App) {
        self.fields[field].update(cx, |f, cx| f.set_text(text, cx));
    }
}

/// A name on the left and something for it on the right.
pub(super) fn labelled(name: &'static str, t: Theme) -> Div {
    div().flex().items_center().gap_2().child(div().w(px(72.0)).flex_none().text_color(t.faint).child(name))
}

impl Viewer {
    pub(super) fn open_beside(
        &mut self,
        form: Form,
        texts: Vec<(&'static str, String)>,
        focus: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The Delete key is not for the pages while this is open.
        self.picked.active = false;
        self.markup.tool = None;
        self.selection = None;
        self.message = None;
        (self.cursor, self.over_text, self.over_link) = (None, false, None);
        let make = |(name, text): (&'static str, String)| {
            cx.new(|cx| {
                let mut field = Field::new(name, cx);
                field.set_text(text, cx);
                field
            })
        };
        let fields: Vec<Entity<Field>> = texts.into_iter().map(make).collect();
        let subscriptions = fields.iter().map(|f| cx.subscribe_in(f, window, Self::beside_event)).collect();
        if !self.is_small() {
            fields[focus].update(cx, |f, cx| f.take_focus(window, cx));
        }
        let page = self.current_page();
        let (which, color) = (Which::All, STRONG[0]);
        self.beside = Some(Beside { form, fields, which, page, color, shown: HashSet::new(), problem: None, _subscriptions: subscriptions });
        cx.notify();
    }

    /// Closes the panel and shows the pages as they were. Whether it was open.
    pub(super) fn leave_beside(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.beside.take().is_some();
        if was_open {
            self.cursor = None;
            self.abandon(cx);
            cx.notify();
        }
        was_open
    }

    pub(super) fn close_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.leave_beside(cx);
        if was_open {
            self.focus.focus(window, cx);
        }
        was_open
    }

    fn beside_event(&mut self, from: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.beside else { return };
        match event {
            FieldEvent::Changed => {
                if let Form::Lines(_) | Form::Mark(_) = panel.form
                    && Some(from) == panel.fields.iter().rev().nth(1)
                    && let Some(new) = from_number(from.read(cx).text())
                {
                    panel.color = new;
                }
                self.beside_changed(cx);
            }
            FieldEvent::Enter { .. } => self.apply_beside(window, cx),
            FieldEvent::Escape => {
                self.close_beside(window, cx);
            }
            FieldEvent::Tab { back } => {
                let count = panel.fields.len();
                let at = panel.fields.iter().position(|f| f == from).unwrap_or(0);
                let is_hidden = |i: usize| i + 1 == count && panel.which != Which::Range || i == 0 && matches!(&panel.form, Form::Mark(m) if m.by_picture);
                let step = if *back { count - 1 } else { 1 };
                let next = (1..=count).map(|n| (at + n * step) % count).find(|i| !is_hidden(*i)).unwrap_or(at);
                panel.fields[next].clone().update(cx, |f, cx| f.take_focus(window, cx));
                self.note_line(next, cx);
            }
        }
    }

    /// Shows what was changed in the panel.
    pub(super) fn beside_changed(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.beside else { return };
        panel.shown.clear();
        panel.problem = None;
        if let Form::Crop(_) = panel.form {
            self.read_margins(cx);
        }
        self.show_beside(cx);
        cx.notify();
    }

    /// Shows it on the pages in view. Others get it when they come into view, as there can be many.
    pub(super) fn show_beside(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible();
        let Some(panel) = &mut self.beside else { return };
        if let Form::Crop(_) = panel.form {
            return;
        }
        let pages: Vec<usize> = visible.filter(|p| !panel.shown.contains(p)).collect();
        if pages.is_empty() {
            return;
        }
        let anew = panel.shown.is_empty();
        panel.shown.extend(&pages);
        let Some(document) = (if anew { self.beside_base() } else { self.document.clone() }) else { return };
        match self.with_running(&document, Some(&pages), cx) {
            Ok(new) => self.preview(new, "", cx),
            Err(problem) => {
                if let Some(panel) = &mut self.beside {
                    panel.problem = Some(problem);
                }
            }
        }
    }

    pub(super) fn apply_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(panel), Some(document), Some(base)) = (&self.beside, self.base(), self.beside_base()) else { return };
        let is_crop = matches!(panel.form, Form::Crop(_));
        let new = if is_crop { self.with_crop(&base, cx) } else { self.with_running(&base, None, cx) };
        match new {
            Ok(new) => {
                let what = match panel.form {
                    Form::Lines(_) => "header and footer",
                    Form::Mark(_) => "watermark",
                    Form::Crop(_) => "crop pages",
                };
                let differs = (0..new.page_count()).any(|p| !new.same_page(&document, p));
                self.beside = None;
                self.cursor = None;
                if differs { self.edit(new, what, cx) } else { self.abandon(cx) }
                self.focus.focus(window, cx);
                cx.notify();
            }
            Err(problem) => {
                if let Some(panel) = &mut self.beside {
                    panel.problem = Some(problem);
                }
                cx.notify();
            }
        }
    }

    // Parts of the panels

    /// The colours, and a field for any other.
    pub(super) fn color_row(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let Some(panel) = &self.beside else { return div() };
        let at = panel.fields.len() - 2;
        let one = |(i, c): (usize, Rgb)| {
            div()
                .id(("beside-color", i))
                .size(px(18.0))
                .flex_none()
                .rounded_full()
                .border_2()
                .border_color(if c == panel.color { t.accent } else { gpui::transparent_black() })
                .p(px(2.0))
                .child(div().size_full().rounded_full().bg(color(c)).when(c == [255; 3], |d| d.border_1().border_color(t.line)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(panel) = &mut this.beside {
                        panel.color = c;
                        panel.set(at, number(c), cx);
                    }
                    this.beside_changed(cx);
                }))
        };
        let all = div().flex().flex_1().justify_between().children(STRONG.into_iter().enumerate().map(one));
        div().flex().items_center().gap_2().child(all).child(boxed(&panel.fields[at], t).w(px(84.0)).flex_none())
    }

    pub(super) fn pages_row(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let Some(panel) = &self.beside else { return div() };
        let this = cx.weak_entity();
        let choose = move |which: Which, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let current = this.current_page();
                let Some(panel) = &mut this.beside else { return };
                panel.which = which;
                panel.page = current;
                if which == Which::Range {
                    panel.fields.last().into_iter().for_each(|f| f.update(cx, |f, cx| f.take_focus(window, cx)));
                }
                this.beside_changed(cx);
            });
        };
        let range = (panel.which == Which::Range).then(|| panel.fields.last()).flatten();
        let choice = labelled("Pages", t).child(div().id("beside-pages").flex_1().child(options(&WHICH, panel.which, t, choose)));
        div().flex().flex_col().gap_2().child(choice).children(range.map(|f| labelled("", t).child(boxed(f, t).flex_1().min_w_0())))
    }

    /// All of the panel, from its title to its buttons.
    fn beside_frame(&self, title: &'static str, rows: Vec<AnyElement>, can_remove: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        let problem = self.beside.as_ref().and_then(|p| p.problem.clone());
        let can = problem.is_none();
        let buttons = div()
            .pt_1()
            .flex()
            .gap_2()
            .when(can_remove, |d| {
                d.child(text_button("beside-remove", "Remove", false, t).on_click(cx.listener(|this, _, window, cx| this.remove_running(window, cx))))
            })
            .child(div().flex_1())
            .child(text_button("beside-cancel", "Cancel", false, t).on_click(cx.listener(|this, _, window, cx| {
                this.close_beside(window, cx);
            })))
            .child(
                text_button("beside-apply", "Apply", true, t)
                    .when(!can, |d| d.opacity(0.4))
                    .on_click(cx.listener(|this, _, window, cx| this.apply_beside(window, cx))),
            );
        let panel = div()
            .flex()
            .flex_col()
            .bg(t.panel)
            .border_color(t.line)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().px_4().pt_3().pb_2().child(Self::panel_title(title)))
            .child(div().id("beside-rows").min_h_0().overflow_y_scroll().px_4().flex().flex_col().gap(px(10.0)).children(rows))
            .child(div().px_4().pb_3().pt_2().flex().flex_col().gap_1().children(problem.map(|p| div().child(p))).child(buttons));
        if self.is_small() {
            // On a phone it leaves the upper half to the pages.
            return panel.absolute().left_0().right_0().bottom_0().max_h(relative(0.55)).border_t_1().shadow_lg();
        }
        let panel = panel.w(px(WIDTH)).flex_none().h_full().border_l_1();
        if self.beside_width() > 0.0 { panel } else { panel.absolute().right_0().shadow_lg() }
    }

    /// What the panel takes from the pages. In narrow windows it goes over them.
    pub(super) fn beside_width(&self) -> f32 {
        if self.beside.is_some() && self.content.0 >= NARROW { WIDTH } else { 0.0 }
    }

    pub(super) fn draw_beside(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (title, rows, can_remove) = match &self.beside.as_ref()?.form {
            Form::Lines(lines) => ("Header and footer", self.line_rows(t, cx), lines.has_old),
            Form::Mark(mark) => ("Watermark", self.mark_rows(t, cx), mark.has_old),
            Form::Crop(_) => ("Crop pages", self.crop_rows(t, cx), false),
        };
        Some(self.beside_frame(title, rows, can_remove, t, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{read_number, read_pages, short, written_pages};

    #[test]
    fn pages_in_words() {
        assert_eq!(read_pages("1-3, 5", 10), Some(vec![0, 1, 2, 4]));
        assert_eq!(read_pages(" 8- ", 10), Some(vec![7, 8, 9]));
        assert_eq!(read_pages("9-99", 10), Some(vec![8, 9]));
        for text in ["", "0", "4-2", "11", "a", "-3"] {
            assert_eq!(read_pages(text, 10), None, "{text}");
        }
        assert_eq!(written_pages(&[0, 1, 2, 4, 7, 8]), "1-3, 5, 8-9");
    }

    #[test]
    fn numbers_with_units() {
        assert_eq!(read_number(" 12,5 mm", "mm", 0.0..=100.0), Some(12.5));
        assert_eq!(read_number("50%", "%", 0.0..=100.0), Some(50.0));
        assert_eq!(read_number("101", "%", 0.0..=100.0), None);
        assert_eq!((short(12.04), short(12.7), short(-0.01)), ("12".into(), "12.7".into(), "0".into()));
    }
}
