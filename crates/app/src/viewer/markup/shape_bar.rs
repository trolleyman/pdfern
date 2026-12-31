//! What a shape looks like: a row or column for its fill, one for its outline, and buttons with lists for its line and the ends of that.
use super::*;

fn dash_look(dash: Dash) -> (&'static str, &'static str) {
    match dash {
        Dash::Solid => ("line-solid", "Solid"),
        Dash::Dashed => ("line-dashed", "Dashed"),
        Dash::Dotted => ("line-dotted", "Dotted"),
    }
}

fn end_look(end: End) -> (&'static str, &'static str) {
    match end {
        End::None => ("end-none", "Nothing"),
        End::Arrow => ("end-arrow", "Arrow"),
        End::Open => ("end-open", "Open arrow"),
        End::Circle => ("end-circle", "Circle"),
        End::Square => ("end-square", "Square"),
        End::Bar => ("end-bar", "Bar"),
    }
}

impl Viewer {
    /// The figure that a bar is about: the chosen one, or what the tool makes.
    pub(super) fn figure_now(&mut self, chosen: bool) -> Option<Figure> {
        if chosen {
            return self.chosen().and_then(|(_, a)| if let Kind::Figure(f) = a.kind { Some(f) } else { None });
        }
        if let Some(Tool::Figure(f)) = self.markup.tool { Some(f) } else { None }
    }

    /// Whether a figure has something inside, or else an outline.
    fn has_part(&mut self, inside: bool, chosen: bool) -> bool {
        if !inside {
            return self.size_now(Measure::Edge, chosen) > 0.0;
        }
        if chosen { self.chosen().is_some_and(|(_, a)| a.fill.is_some()) } else { self.markup.options.filled }
    }

    /// The thinnest that a line can be. Without an outline, a figure has to have a fill, or it could not be seen.
    pub(super) fn least_edge(&mut self, chosen: bool) -> f32 {
        let around = self.figure_now(chosen).is_some_and(|f| !f.is_line());
        if around && self.has_part(true, chosen) { 0.0 } else { 0.25 }
    }

    /// No fill, or no outline.
    fn none_choice(&mut self, inside: bool, chosen: bool, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let (is_none, needed) = (!self.has_part(inside, chosen), !self.has_part(!inside, chosen));
        let strike = lines(|at| vec![vec![at((1.5, 8.5)), at((8.5, 1.5))]], 1.5, rgb(0xd3302f).into());
        let circle = div().size_full().rounded_full().bg(white()).border_1().border_color(t.line).relative().child(strike);
        let ring = if is_none { t.accent } else { gpui::transparent_black() };
        let none = div().id("no-color").flex_none().size(px(20.0)).ml(px(4.0)).rounded_full().border_2().border_color(ring).p(px(2.0)).child(circle);
        let hint = match (needed && !is_none, inside) {
            (true, true) => "Without an outline, it needs a fill",
            (true, false) => "Without a fill, it needs an outline",
            (false, true) => "No fill",
            (false, false) => "No outline",
        };
        none.tooltip(crate::style::tip(hint.into())).when(needed && !is_none, |d| d.opacity(0.35)).on_click(cx.listener(move |this, _, _, cx| {
            this.close_picker(cx);
            if !this.has_part(!inside, chosen) {
                return;
            }
            if inside { this.set_inside(chosen, None, false, cx) } else { this.use_size(Measure::Edge, chosen, 0.0, cx) }
        }))
    }

    /// The colours for the inside or for the outline of a figure.
    fn part_colors(&mut self, inside: bool, chosen: bool, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Div {
        // What is asked about colours goes by this.
        let before = std::mem::replace(&mut self.markup.for_inside, inside);
        let has = self.has_part(inside, chosen);
        let now = self.color_now(chosen).filter(|_| has);
        let colors = self.colors(STRONG, now, chosen, opens, t, cx);
        self.markup.for_inside = before;
        colors
    }

    /// Everything about how a figure looks. `tail` is what else can be done with it, which stays in its place at the end of the first row.
    pub(super) fn figure_rows(&mut self, figure: Figure, chosen: bool, (opens, room): (Opens, f32), tail: Div, t: Theme, cx: &mut Context<Self>) -> Div {
        let row = || div().w_full().flex().flex_wrap().items_center().gap(px(2.0));
        let line = self.line_buttons(chosen, opens, t, cx);
        let thickness = self.size_control(Measure::Edge, chosen, (opens, room), t, cx);
        let line = div().flex().flex_none().items_center().gap(px(2.0)).child(line).child(thickness);
        if figure.is_line() {
            let colors = self.part_colors(false, chosen, opens, t, cx);
            return row().child(colors).child(between(t)).child(line).child(div().flex_1()).child(tail);
        }
        let round = (figure == Figure::Box).then(|| self.corner_button(chosen, opens, t, cx));
        let (fill, no_fill) = (self.part_colors(true, chosen, opens, t, cx), self.none_choice(true, chosen, t, cx));
        let (outline, no_outline) = (self.part_colors(false, chosen, opens, t, cx), self.none_choice(false, chosen, t, cx));
        // Rings for the outline, and dots for the fill. With ids, as both rows have the same colours.
        let first = row().id("outline-row").child(no_outline).child(outline).child(between(t)).child(line);
        let second = row().id("fill-row").child(no_fill).child(fill).child(between(t)).children(round).child(div().flex_1()).child(tail);
        div().w_full().flex().flex_col().gap(px(2.0)).child(first).child(second)
    }

    /// The same upright, for beside the tools: the outline with its line, and beside that the fill with the corners. What else can be done
    /// is at the end.
    pub(super) fn figure_columns(&mut self, figure: Figure, chosen: bool, (opens, room): (Opens, f32), t: Theme, cx: &mut Context<Self>) -> Div {
        // All of one width, so that what is below each other lines up.
        let column = || div().min_w(px(34.0)).flex().flex_col().items_center().gap(px(2.0));
        let thickness = self.size_control(Measure::Edge, chosen, (opens, room), t, cx);
        let outline = self.part_colors(false, chosen, opens, t, cx);
        let line = self.line_buttons(chosen, opens, t, cx);
        let line = column().child(line).child(thickness);
        let more = self.order_and_delete(chosen, opens, true, t, cx);
        if figure.is_line() {
            return column().child(outline).child(across(t)).child(line).child(across(t)).child(more);
        }
        let (fill, no_fill) = (self.part_colors(true, chosen, opens, t, cx), self.none_choice(true, chosen, t, cx).ml_0());
        let no_outline = self.none_choice(false, chosen, t, cx).ml_0();
        // With ids, as both have the same colours.
        let first = column().id("outline-column").pt(px(4.0)).child(no_outline).child(outline);
        let second = column().id("fill-column").pt(px(4.0)).child(no_fill).child(fill);
        let two = || div().flex().justify_center().gap(px(4.0));
        let round = (figure == Figure::Box).then(|| self.corner_button(chosen, opens, t, cx));
        column().child(two().child(first).child(second)).child(across(t)).child(two().child(line).child(column().children(round).child(more)))
    }

    /// How round the corners of a box are, with less and more in a list.
    fn corner_button(&mut self, chosen: bool, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Div {
        let open = self.markup.list == Some(List::Corners);
        let now = self.size_now(Measure::Round, chosen);
        let button = self.list_button("corners", List::Corners, format!("Corners: {}", Measure::Round.label(now)), opens, t, cx);
        let button = button.child(svg().path("corner").size(px(20.0)).flex_none().text_color(t.text)).when(!opens.is_upright(), |d| d.child(down(t)));
        let list = open.then(|| {
            let step = |by: f32| cx.listener(move |this, _: &ClickEvent, _, cx| this.step_size(Measure::Round, chosen, by, cx));
            let (less, more) = (step(-1.0), step(1.0));
            let steps = div().flex().items_center().gap(px(2.0)).on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| this.wheel_size(Measure::Round, chosen, e, cx)));
            let steps = steps.child(icon_button("minus", "Sharper corners", Look::Normal, t).on_click(less));
            let steps = steps.child(div().min_w(px(34.0)).text_center().child(Measure::Round.label(now)));
            self.list_panel_of(t, cx).child(steps.child(icon_button("plus", "Rounder corners", Look::Normal, t).on_click(more)))
        });
        div().relative().flex_none().child(button).children(list.map(|l| opens.list(l)))
    }

    /// A button that opens a list, without what is on it.
    fn list_button(&self, id: &'static str, which: List, hint: String, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.markup.list == Some(which);
        let button = div().id(id).h(px(30.0)).px(px(5.0)).flex().flex_none().items_center().rounded(px(6.0));
        // Upright, it is as wide as the other buttons.
        let button = button.when(opens.is_upright(), |d| d.justify_center());
        button
            .map(|d| if open { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)).tooltip(crate::style::tip(hint)) })
            .on_hover(cx.listener(|this, over: &bool, _, _| this.markup.over_list = *over))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_picker(cx);
                this.close_sizes(window, cx);
                let other = this.markup.list != Some(which);
                this.markup.list = other.then_some(which);
                cx.notify();
            }))
    }

    /// The dashes and ends of what a bar is about.
    fn line_look(&mut self, chosen: bool) -> (Dash, [End; 2]) {
        if let Some((_, a)) = self.chosen().filter(|_| chosen) {
            return (a.dash, a.ends);
        }
        let ends = if self.figure_now(false) == Some(Figure::Arrow) { self.markup.options.ends } else { [End::None; 2] };
        (self.markup.options.dash, ends)
    }

    /// What an arrow starts with, its line and what it ends with, in this order. Other shapes only have a line. Each has a list to choose from.
    fn line_buttons(&mut self, chosen: bool, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Div {
        let (dash, ends) = self.line_look(chosen);
        // A plain line has no ends to choose, or it would be an arrow.
        let has_ends = self.figure_now(chosen) == Some(Figure::Arrow);
        let (path, name) = dash_look(dash);
        let middle = self.line_button(LinePart::Middle, (path, name), chosen, opens, t, cx);
        let row = div().flex().when(opens.is_upright(), |d| d.flex_col()).items_center().gap(px(2.0));
        if !has_ends {
            return row.child(middle);
        }
        let first = self.line_button(LinePart::Start, end_look(ends[0]), chosen, opens, t, cx);
        let last = self.line_button(LinePart::End, end_look(ends[1]), chosen, opens, t, cx);
        row.child(first).child(middle).child(last)
    }

    fn line_button(&mut self, part: LinePart, (path, name): (&'static str, &'static str), chosen: bool, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Div {
        // The pictures of ends are of the right one.
        let picture = move |path: &'static str| {
            let picture = svg().path(path).size(px(20.0)).flex_none().text_color(t.text);
            if part == LinePart::Start { picture.with_transformation(Transformation::rotate(percentage(0.5))) } else { picture }
        };
        let open = self.markup.list == Some(List::Line(part));
        let id = ["line-start", "line-middle", "line-end"][part as usize];
        let hint = format!("{}: {}", ["Start", "Line", "End"][part as usize], name.to_lowercase());
        let button = self.list_button(id, List::Line(part), hint, opens, t, cx).child(picture(path)).when(!opens.is_upright(), |d| d.child(down(t)));
        let list = open.then(|| {
            let (dash, ends) = self.line_look(chosen);
            let row = |i: usize, (path, name): (&'static str, &'static str), on: bool| {
                let row = div().id(("line-choice", i)).h(px(28.0)).px_2().flex().items_center().gap_2().rounded(px(5.0));
                row.map(|d| if on { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) }).child(picture(path)).child(div().whitespace_nowrap().child(name))
            };
            let rows: Vec<_> = if part == LinePart::Middle {
                Dash::ALL.into_iter().enumerate().map(|(i, d)| row(i, dash_look(d), d == dash).on_click(cx.listener(move |this, _, _, cx| {
                    this.markup.list = None;
                    this.use_dash(chosen, d, cx);
                    cx.notify();
                }))).collect()
            } else {
                let which = (part == LinePart::End) as usize;
                End::ALL.into_iter().enumerate().map(|(i, end)| {
                    let mut new = ends;
                    new[which] = end;
                    row(i, end_look(end), end == ends[which]).on_click(cx.listener(move |this, _, _, cx| {
                        this.markup.list = None;
                        this.use_ends(chosen, new, cx);
                        cx.notify();
                    }))
                }).collect()
            };
            let panel = self.list_panel_of(t, cx).children(rows);
            opens.list(panel)
        });
        div().relative().flex_none().child(button).children(list)
    }
}

/// Says that a button opens a list.
fn down(t: Theme) -> Svg {
    svg().path("down").size(px(10.0)).flex_none().text_color(t.faint)
}
