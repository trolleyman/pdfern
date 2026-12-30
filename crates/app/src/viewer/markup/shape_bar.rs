//! What a shape or drawing looks like: a row for its fill, one for its outline, and a button that shows the line and opens a panel for it.
use super::*;

/// How long the line in the button is.
const SHOWN: f32 = 46.0;
/// How long those in the panel are, so that they fill it: with nothing beside them, and with the ends of a line below.
const ROW: f32 = 128.0;
const WIDE_ROW: f32 = 176.0;
/// Thicker lines than this are not shown any thicker, as they would not fit.
const THICKEST: f32 = 14.0;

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

/// The strokes of a level line from one place to another, `wide` thick, with its dashes and ends.
fn strokes(from: Spot, to: Spot, wide: f32, dash: Dash, ends: [End; 2]) -> Vec<Vec<Spot>> {
    let y = from.1;
    // Round ends make each dash longer by the thickness.
    let (on, off) = match dash {
        Dash::Solid => (to.0 - from.0, 0.0),
        Dash::Dashed => (2.0 * wide + 2.0, 2.0 * wide + 3.0),
        Dash::Dotted => (0.0, 2.0 * wide + 1.5),
    };
    let mut out = vec![];
    let mut x = from.0;
    while x <= to.0 && out.len() < 100 {
        out.push(vec![(x, y), ((x + on).min(to.0), y)]);
        if off == 0.0 {
            break;
        }
        x += on + off;
    }
    let size = 3.5 + wide;
    for (end, at, way) in [(ends[0], from.0, 1.0), (ends[1], to.0, -1.0)] {
        let p = |along: f32, across: f32| (at + along * way * size, y + across * size);
        out.extend(match end {
            End::None => None,
            End::Arrow => Some(vec![p(0.0, 0.0), p(1.0, -0.6), p(1.0, 0.6), p(0.0, 0.0), p(0.8, 0.0)]),
            End::Open => Some(vec![p(1.0, -0.7), p(0.0, 0.0), p(1.0, 0.7)]),
            End::Circle => Some((0..=12).map(|i| (i as f32 / 12.0 * std::f32::consts::TAU).sin_cos()).map(|(s, c)| p(0.45 * c, 0.45 * s)).collect()),
            End::Square => Some(vec![p(-0.4, -0.4), p(0.4, -0.4), p(0.4, 0.4), p(-0.4, 0.4), p(-0.4, -0.4)]),
            End::Bar => Some(vec![p(0.0, -0.7), p(0.0, 0.7)]),
        });
    }
    out
}

impl Viewer {
    /// The figure that a bar is about: the chosen one, or what the tool makes.
    fn figure_now(&mut self, chosen: bool) -> Option<Figure> {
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
        if chosen { self.chosen().is_some_and(|(_, a)| a.fill.is_some()) } else { self.markup.inside.is_some() }
    }

    /// The thinnest that a line can be. Without an outline, a figure has to have a fill, or it could not be seen.
    pub(super) fn least_edge(&mut self, chosen: bool) -> f32 {
        let around = self.figure_now(chosen).is_some_and(|f| !f.is_line());
        if around && self.has_part(true, chosen) { 0.0 } else { 0.25 }
    }

    /// No fill, or no outline.
    fn none_choice(&mut self, inside: bool, chosen: bool, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let (is_none, needed) = (!self.has_part(inside, chosen), !self.has_part(!inside, chosen));
        let strike = lines(|at| vec![vec![at((2.5, 11.5)), at((11.5, 2.5))]], 1.5, rgb(0xd3302f).into());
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
    fn part_colors(&mut self, inside: bool, chosen: bool, up: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        // What is asked about colours goes by this.
        let before = std::mem::replace(&mut self.markup.for_inside, inside);
        let has = self.has_part(inside, chosen);
        let now = self.color_now(chosen).filter(|_| has);
        let colors = self.colors(STRONG, now, chosen, up, t, cx);
        self.markup.for_inside = before;
        colors
    }

    /// Everything about how a figure looks. `tail` is what else can be done with it, which stays in its place at the end of the first row.
    pub(super) fn figure_rows(&mut self, figure: Figure, chosen: bool, (up, room): (bool, f32), tail: Div, t: Theme, cx: &mut Context<Self>) -> Div {
        let row = || div().w_full().flex().flex_wrap().items_center().gap(px(2.0));
        let line = self.line_button(Measure::Edge, chosen, t, cx);
        if figure.is_line() {
            let colors = self.part_colors(false, chosen, up, t, cx);
            return row().child(colors).child(between(t)).child(line).child(div().flex_1()).child(tail);
        }
        let name = |name: &'static str| div().flex_none().w(px(58.0)).pl(px(6.0)).whitespace_nowrap().text_color(t.faint).child(name);
        let round = (figure == Figure::Box).then(|| {
            let round = self.size_control(Measure::Round, chosen, (up, room), t, cx);
            div().flex().items_center().child(between(t)).child(div().px(px(5.0)).text_color(t.faint).child("Corners")).child(round)
        });
        let (fill, no_fill) = (self.part_colors(true, chosen, up, t, cx), self.none_choice(true, chosen, t, cx));
        let (outline, no_outline) = (self.part_colors(false, chosen, up, t, cx), self.none_choice(false, chosen, t, cx));
        // With ids, as both rows have the same colours.
        let first = row().id("fill-row").child(name("Fill")).child(no_fill).child(fill).children(round).child(div().flex_1()).child(tail);
        let second = row().id("outline-row").child(name("Outline")).child(no_outline).child(outline).child(between(t)).child(line);
        div().w_full().flex().flex_col().gap(px(2.0)).child(first).child(second)
    }

    /// Shows the line as it is, and opens the panel for it. The wheel over it makes it thicker or thinner.
    pub(super) fn line_button(&mut self, what: Measure, chosen: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        let open = self.markup.list == Some(List::Line);
        let now = self.size_now(what, chosen);
        let (dash, ends) = self.line_look(what, chosen);
        let ink = color(self.line_color(chosen).unwrap_or(STRONG[2])).opacity(self.opacity_now(chosen));
        let wide = (now * self.zoom).clamp(0.75, THICKEST);
        let shown = lines(move |at| strokes((7.0, 10.0), (SHOWN - 7.0, 10.0), wide, dash, ends).iter().map(|l| l.iter().map(|p| at(*p)).collect()).collect(), wide, ink);
        let hint = if now > 0.0 { format!("Line: {} pt", what.label(now)) } else { "No outline".into() };
        let button = div()
            .id("line-button")
            .h(px(30.0))
            .px(px(3.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .map(|d| if open { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)).tooltip(crate::style::tip(hint)) })
            .child(div().relative().flex_none().overflow_hidden().w(px(SHOWN)).h(px(20.0)).map(|d| if now > 0.0 { d.child(shown) } else { d.text_center().text_color(t.faint).child("None") }))
            .child(svg().path("down").size(px(12.0)).flex_none().text_color(t.faint))
            .on_hover(cx.listener(|this, over: &bool, _, _| this.markup.over_list = *over))
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| this.wheel_size(what, chosen, e, cx)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_picker(cx);
                this.close_sizes(window, cx);
                this.markup.list = (this.markup.list != Some(List::Line)).then_some(List::Line);
            }));
        let panel = open.then(|| self.line_panel(what, chosen, t, cx));
        div().relative().flex_none().child(button).children(panel)
    }

    /// The dashes and ends of what a bar is about.
    fn line_look(&mut self, what: Measure, chosen: bool) -> (Dash, [End; 2]) {
        if what != Measure::Edge {
            return (Dash::Solid, [End::None; 2]);
        }
        if let Some((_, a)) = self.chosen().filter(|_| chosen) {
            return (a.dash, a.ends);
        }
        let ends = if self.figure_now(false) == Some(Figure::Arrow) { self.markup.ends } else { [End::None; 2] };
        (self.markup.dash, ends)
    }

    fn line_panel(&mut self, what: Measure, chosen: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        let now = self.size_now(what, chosen);
        let (dash, ends) = self.line_look(what, chosen);
        let zoom = self.zoom;
        // A plain line has no ends to choose, or it would be an arrow.
        let has_ends = what == Measure::Edge && self.figure_now(chosen) == Some(Figure::Arrow);
        let long = if has_ends { WIDE_ROW } else { ROW };
        let sizes = what.choices().iter().filter(|s| **s > 0.0).enumerate().map(|(i, size)| {
            let wide = (size * zoom).clamp(0.75, THICKEST);
            let shown = lines(move |at| vec![vec![at((wide / 2.0, 8.0)), at((long - wide / 2.0, 8.0))]], wide, t.text);
            let row = div().id(("line-size", i)).h(px(24.0)).px(px(6.0)).flex().items_center().gap_2().rounded(px(5.0));
            row.map(|d| if *size == now { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) })
                .child(div().w(px(24.0)).text_right().child(what.label(*size)))
                .child(div().relative().w(px(long)).h(px(16.0)).child(shown))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.use_size(what, chosen, *size, cx);
                    this.close_sizes(window, cx);
                }))
        });
        let sizes: Vec<_> = sizes.collect();
        let picture = |path: &'static str, back: bool| {
            let picture = svg().path(path).size(px(20.0)).flex_none().text_color(t.text);
            if back { picture.with_transformation(Transformation::rotate(percentage(0.5))) } else { picture }
        };
        let choice = |id: (&'static str, usize), path: &'static str, tip: &'static str, back: bool, on: bool| {
            let one = div().id(id).size(px(28.0)).flex().items_center().justify_center().rounded(px(6.0)).tooltip(crate::style::tip(tip.into()));
            one.map(|d| if on { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) }).child(picture(path, back))
        };
        let part = |name: &'static str| div().flex().items_center().gap(px(2.0)).child(div().flex_none().w(px(40.0)).pl(px(6.0)).text_color(t.faint).child(name));
        let rule = || div().h(px(1.0)).mx(px(4.0)).my(px(4.0)).flex_none().bg(t.line);
        let dashes = (what == Measure::Edge).then(|| {
            part("Style").children(Dash::ALL.into_iter().enumerate().map(|(i, d)| {
                let (path, name) = dash_look(d);
                choice(("line-dash", i), path, name, false, d == dash).on_click(cx.listener(move |this, _, _, cx| this.use_dash(chosen, d, cx)))
            }))
        });
        let ends = has_ends.then(|| {
            let row = |which: usize| {
                part(["Start", "End"][which]).children(End::ALL.into_iter().enumerate().map(|(i, end)| {
                    let ((path, name), mut new) = (end_look(end), ends);
                    new[which] = end;
                    choice((["line-start", "line-end"][which], i), path, name, which == 0, end == ends[which])
                        .on_click(cx.listener(move |this, _, _, cx| this.use_ends(chosen, new, cx)))
                }))
            };
            div().flex().flex_col().child(row(0)).child(row(1))
        });
        // As elsewhere, a press on the number is for typing one. There it opens a list too, which is right below here.
        let step = |by: f32| cx.listener(move |this, _: &ClickEvent, _, cx| this.step_size(what, chosen, by, cx));
        let (thinner, thicker) = (step(-1.0), step(1.0));
        let number = if self.markup.sizes == Some((what, chosen)) {
            boxed(&self.size_field, t).w(px(40.0)).px(px(4.0)).into_any_element()
        } else {
            let number = div().id("line-number").w(px(40.0)).py(px(5.0)).text_center().rounded(px(6.0)).hover(|s| s.bg(t.hover)).child(what.label(now));
            number.on_click(cx.listener(move |this, _, window, cx| this.type_size(what, chosen, window, cx))).into_any_element()
        };
        let other = div()
            .pl(px(6.0))
            .pb(px(4.0))
            .flex()
            .items_center()
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| this.wheel_size(what, chosen, e, cx)))
            .child(div().flex_1().text_color(t.faint).child("Thickness"))
            .child(icon_button("minus", "Thinner line", Look::Normal, t).on_click(thinner))
            .child(number)
            .child(icon_button("plus", "Thicker line", Look::Normal, t).on_click(thicker));
        let panel = div()
            .p(px(6.0))
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                // A click on the button closes it too, by itself.
                if !this.markup.over_list {
                    this.markup.list = None;
                    this.close_sizes(window, cx);
                }
            }))
            .child(other)
            .children(sizes)
            .when(dashes.is_some(), |d| d.child(rule()))
            .children(dashes)
            .children(ends);
        // Where there is room, above the button or below it.
        let place = anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(8.0)).child(panel);
        div().absolute().left(px(-8.0)).top(px(-4.0)).child(deferred(place))
    }
}

#[cfg(test)]
mod tests {
    use super::{Dash, End, strokes};

    #[test]
    fn lines_stay_within_their_place() {
        for dash in Dash::ALL {
            for wide in [0.75, 3.0, 14.0] {
                let all = strokes((5.0, 10.0), (40.0, 10.0), wide, dash, [End::None; 2]);
                assert!(!all.is_empty() && all.iter().flatten().all(|p| (5.0..=40.0).contains(&p.0) && p.1 == 10.0), "{dash:?} {wide}");
            }
        }
        assert_eq!(strokes((5.0, 10.0), (40.0, 10.0), 2.0, Dash::Solid, [End::None; 2]), [[(5.0, 10.0), (40.0, 10.0)]]);
        // The tip of an arrow is where the line ends.
        let arrow = strokes((5.0, 10.0), (40.0, 10.0), 2.0, Dash::Solid, [End::None, End::Arrow]);
        assert_eq!((arrow.len(), arrow[1][0]), (2, (40.0, 10.0)));
        assert!(arrow[1].iter().all(|p| p.0 <= 40.0));
    }
}
