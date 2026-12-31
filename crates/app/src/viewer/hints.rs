//! Small pictures beside the mouse that say what a click does. The cursors of a system have none for most of this.
use super::markup::{Spot, Tool};
use super::*;
use pdfrond::{Annotation, Kind, Mark, Rgb};

/// How far a picture is from the mouse, to its right and below it.
const AWAY: f32 = 13.0;
/// A thinner line than this is not shown any thinner, or it could not be seen.
const THINNEST: f32 = 2.5;

impl Viewer {
    /// Whether what is at the mouse changes with every movement, so that it has to be drawn again.
    pub(super) fn has_hint(&self) -> bool {
        let tool = matches!(self.markup.tool(), Some(Tool::Comment | Tool::Text | Tool::Draw | Tool::Mark(Mark::Highlight) | Tool::Link | Tool::Redact));
        tool || self.markup.dropper.is_some()
    }

    /// What goes beside the mouse on this page, if it is there and nothing is being dragged.
    pub(super) fn draw_hint(&mut self, page: usize, t: Theme) -> Option<AnyElement> {
        let (on, x, y) = self.point_on_page(self.mouse);
        let (w, h) = *self.sizes.get(page)?;
        let over = on == page && self.over_pages && (0.0..=w).contains(&x) && (0.0..=h).contains(&y);
        if !over || self.drag.is_some() || self.beside.is_some() {
            return None;
        }
        let at = (x * self.zoom, y * self.zoom);
        let place = |d: Div| d.absolute().left(px(at.0 + AWAY)).top(px(at.1 + AWAY));
        let badge = |d: Div| place(d).p(px(3.0)).flex().items_center().gap(px(3.0)).rounded(px(5.0)).bg(t.panel).border_1().border_color(t.line).shadow_sm();
        let icon = |name: &'static str| svg().path(name).size(px(14.0)).flex_none().text_color(t.text);
        if self.markup.dropper.is_some() {
            let c = self.shown_color(page, (x, y))?;
            let below = div().size(px(14.0)).rounded(px(3.0)).border_1().border_color(t.line).bg(markup::color(c));
            return Some(badge(div()).child(icon("dropper")).child(below).into_any_element());
        }
        // A press on what was added is for that.
        let under = |this: &mut Self, wanted: fn(&Annotation) -> bool| this.annotations(page).iter().any(|a| !a.locked && wanted(a) && a.contains((x, y)));
        match self.markup.tool()? {
            Tool::Text if !self.markup.is_typing_text() && !under(self, |a| a.kind == Kind::Text) => Some(badge(div()).child(icon("text")).into_any_element()),
            Tool::Link if self.link_there(page, (x, y)).is_none() => Some(badge(div()).child(icon("link")).into_any_element()),
            Tool::Redact if !self.is_redacted_at(page, (x, y)) => {
                let bar = place(div()).w(px(18.0)).h(px(9.0)).bg(black()).border_1().border_color(white());
                Some(bar.into_any_element())
            }
            Tool::Comment if !under(self, |a| a.kind == Kind::Comment) => {
                let ((x, y), (color, opacity)) = (markup::comment_place((x, y), (w, h)), self.markup.ink_of(Tool::Comment));
                let (image, zoom) = (self.comment_picture(color)?, self.zoom);
                let shown = img(image).absolute().left(px(x * zoom)).top(px(y * zoom)).size(px(20.0 * zoom));
                Some(shown.opacity(0.6 * opacity).into_any_element())
            }
            tool @ (Tool::Draw | Tool::Mark(Mark::Highlight)) => {
                if tool != Tool::Draw && !self.marks_freely(page) {
                    return None;
                }
                let ((color, opacity), wide) = (self.markup.ink_of(tool), self.markup.line_of(tool));
                let side = (wide * self.zoom).max(THINNEST);
                let dot = div().absolute().left(px(at.0 - side / 2.0)).top(px(at.1 - side / 2.0)).size(px(side)).rounded_full();
                Some(dot.bg(markup::color(color).opacity(opacity * if tool == Tool::Draw { 1.0 } else { 0.7 })).into_any_element())
            }
            _ => None,
        }
    }

    /// The colour of a page as it is on the screen, which is there already and need not be drawn for each movement.
    fn shown_color(&self, page: usize, (x, y): Spot) -> Option<Rgb> {
        let of = |b: &Bitmap| {
            let [left, top, w, h] = b.area;
            let place = |v: f32, from: u32, side: u32| ((v * b.scale) as u32).checked_sub(from).filter(|v| *v < side);
            let at = (place(y, top, h)? * w + place(x, left, w)?) as usize * 4;
            // In the order of GPUI.
            let p = b.image.as_bytes(0)?.get(at..at + 4)?;
            Some([p[2], p[1], p[0]])
        };
        self.details.get(&page).and_then(of).or_else(|| self.pages.get(&page).and_then(of))
    }
}
