//! Bookmarks at the left edge of the pages that they lead to, which a setting shows.
use super::*;

/// How high a title is, and the most room that it takes beside a page.
const HIGH: f32 = 17.0;
const WIDEST: f32 = 180.0;
/// With less room than this there are only lines, on the page itself.
const LEAST: f32 = 70.0;
/// How far below its line a title may be, if others are in its place.
const FURTHEST: f32 = 2.0 * HIGH;

/// How far down each title starts, for lines at these heights with their levels. The outer levels choose first.
/// One that finds no place near its line has no title.
fn title_places(lines: &[(f32, usize)], page_height: f32) -> Vec<Option<f32>> {
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|i| lines[*i].1);
    let mut places: Vec<Option<f32>> = vec![None; lines.len()];
    for i in order {
        let wanted = (lines[i].0 - HIGH / 2.0).min(page_height - HIGH).max(0.0);
        let mut at = wanted;
        // Each one in the way moves it further down, so this ends.
        while let Some(other) = places.iter().flatten().find(|p| (*p - at).abs() < HIGH - 0.01) {
            at = other + HIGH;
        }
        if at - wanted <= FURTHEST && at + HIGH <= page_height.max(HIGH) + 0.01 {
            places[i] = Some(at);
        }
    }
    places
}

impl Viewer {
    pub(super) fn draw_page_marks(&self, t: Theme, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        if Settings::of(cx).page_marks == PageMarks::Hidden || self.bookmarks.is_empty() {
            return vec![];
        }
        let visible = self.visible();
        let mut on_pages: HashMap<usize, Vec<(&Bookmark, f32)>> = HashMap::new();
        for b in &self.bookmarks {
            if let Some(Target::Page(page, height)) = b.target
                && visible.contains(&page)
            {
                let height = height.unwrap_or(0.0).clamp(0.0, self.sizes[page].1) * self.zoom;
                on_pages.entry(page).or_default().push((b, height));
            }
        }
        // With a tool, a press on the page is for the tool.
        let busy = self.markup.tool.is_some();
        let mut out = vec![];
        for (page, marks) in on_pages {
            let (left, top) = self.place(page);
            // Between columns there is no room.
            let beside = page % self.in_row() == 0 && left >= LEAST;
            let places = if beside {
                let lines: Vec<_> = marks.iter().map(|(b, y)| (*y, b.depth)).collect();
                title_places(&lines, self.sizes[page].1 * self.zoom)
            } else {
                vec![None; marks.len()]
            };
            for ((b, y), place) in marks.into_iter().zip(places) {
                let long = [14.0, 10.0, 6.0][b.depth.min(2)];
                let color = if b.depth == 0 { t.accent } else { t.faint };
                let line = div().absolute().h(px(2.0)).w(px(long)).rounded_full().bg(color);
                // A line that is easier to hit than it is high.
                let start = if beside { left - long - 3.0 } else { left };
                let line = div().id(("page-mark", b.id)).absolute().left(px(start)).top(px(top + y - 4.0)).w(px(long)).h(px(8.0)).child(line.top(px(3.0)));
                let title = place.map(|at| {
                    let room = (left - 26.0).min(WIDEST);
                    let title = div().id(("page-mark-title", b.id)).absolute().left(px(left - 22.0 - room)).top(px(top + at)).w(px(room)).h(px(HIGH));
                    let text = div().max_w_full().truncate().child(b.title.clone());
                    title.flex().items_center().justify_end().child(text).map(|d| match b.depth {
                        0 => d.text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.text),
                        1 => d.text_size(px(12.0)).text_color(t.text),
                        _ => d.text_size(px(11.0)).text_color(t.faint),
                    })
                });
                for part in [Some(line), title].into_iter().flatten() {
                    let target = b.target.clone();
                    out.push(part.when(beside || !busy, |d| {
                        d.cursor(CursorStyle::PointingHand)
                            .tooltip(tip(b.title.clone().into()))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(target) = &target {
                                    this.follow(target, cx);
                                }
                            }))
                    }));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{HIGH, title_places};

    #[test]
    fn titles_make_room_for_outer_ones() {
        // A chapter and its first part at the same height: the part goes below, in whatever order they come.
        assert_eq!(title_places(&[(100.0, 1), (100.0, 0)], 500.0), [Some(91.5 + HIGH), Some(91.5)]);
        // Far apart, each is at its line.
        assert_eq!(title_places(&[(100.0, 0), (200.0, 1)], 500.0), [Some(91.5), Some(191.5)]);
        // At the ends of the page they stay beside it.
        assert_eq!(title_places(&[(0.0, 0), (500.0, 0)], 500.0), [Some(0.0), Some(500.0 - HIGH)]);
        // Too many in one place: the innermost have no title.
        let many = title_places(&[(50.0, 0), (50.0, 1), (50.0, 1), (50.0, 2), (50.0, 2)], 500.0);
        assert_eq!(many.iter().filter(|p| p.is_some()).count(), 3);
        assert_eq!(many[3..], [None, None]);
    }
}
