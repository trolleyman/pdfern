//! The panel that changes the size of pages, opened from the menu of a thumbnail.
use super::*;

/// The panel while it is open.
pub(super) struct Resizing {
    pages: Vec<usize>,
    /// In millimetres.
    width: Entity<Field>,
    height: Entity<Field>,
    /// The new size in points, or none while the fields do not say one.
    size: Option<(f32, f32)>,
    /// Whether what is on the pages gets larger or smaller with them.
    scale: bool,
    _subscriptions: [Subscription; 2],
}

/// Points in a millimetre.
const MM: f32 = 72.0 / 25.4;
/// The shortest and longest side in points that a page can have.
const SIDES: std::ops::RangeInclusive<f32> = 3.0..=14400.0;
/// Width and height in points, upright.
const SIZES: [(f32, f32); 5] = [(841.89, 1190.551), (595.276, 841.89), (419.528, 595.276), (612.0, 792.0), (612.0, 1008.0)];
/// Their places in the list above, with their names.
const NAMES: [(Option<usize>, &str); 5] =
    [(Some(0), "A3"), (Some(1), "A4"), (Some(2), "A5"), (Some(3), "Letter"), (Some(4), "Legal")];
const WAYS: [(Option<bool>, &str); 2] = [(Some(false), "Portrait"), (Some(true), "Landscape")];
const SCALING: [(bool, &str); 2] = [(true, "On"), (false, "Off")];

/// A length in points as people write it, in millimetres.
fn written(points: f32) -> String {
    let text = format!("{:.1}", points / MM);
    text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
}

/// The other way around.
fn read(text: &str) -> Option<f32> {
    let number: f32 = text.trim().trim_end_matches("mm").trim_end().replace(',', ".").parse().ok()?;
    Some(number * MM).filter(|v| SIDES.contains(v))
}

/// Whether two sizes are the same for people. Files round them in different ways.
fn alike(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0
}

/// Which of the usual sizes this is, upright or on its side.
fn usual((w, h): (f32, f32)) -> Option<usize> {
    SIZES.iter().position(|s| alike(*s, (w.min(h), w.max(h))))
}

/// Upright or on its side, or neither for a square.
fn is_wide((w, h): (f32, f32)) -> Option<bool> {
    (w != h).then_some(w > h)
}

/// A size turned upright or on its side.
fn turned((w, h): (f32, f32), wide: bool) -> (f32, f32) {
    if wide { (w.max(h), w.min(h)) } else { (w.min(h), w.max(h)) }
}

impl Viewer {
    pub(super) fn open_page_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pages: Vec<usize> = self.picked.pages.iter().copied().filter(|p| *p < self.sizes.len()).collect();
        let Some(first) = pages.first() else { return };
        self.finish_markup(cx);
        // The Delete key is not for the pages while this is open.
        self.picked.active = false;
        let size = self.sizes[*first];
        let [width, height] = [size.0, size.1].map(|side| {
            cx.new(|cx| {
                let mut field = Field::new("mm", cx);
                field.set_text(written(side), cx);
                field
            })
        });
        let subscriptions = [&width, &height].map(|f| cx.subscribe_in(f, window, Self::page_size_event));
        width.update(cx, |f, cx| f.take_focus(window, cx));
        self.resizing = Some(Resizing { pages, width, height, size: Some(size), scale: true, _subscriptions: subscriptions });
        cx.notify();
    }

    /// Whether the panel was open.
    pub(super) fn close_page_size(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.resizing.take().is_some();
        if was_open {
            self.focus.focus(window, cx);
            cx.notify();
        }
        was_open
    }

    fn page_size_event(&mut self, from: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.resizing else { return };
        match event {
            FieldEvent::Changed => {
                let [w, h] = [&panel.width, &panel.height].map(|f| read(f.read(cx).text()));
                panel.size = w.zip(h);
                cx.notify();
            }
            FieldEvent::Enter { .. } => self.use_page_size(window, cx),
            FieldEvent::Escape => {
                self.close_page_size(window, cx);
            }
            FieldEvent::Tab { .. } => {
                let other = if *from == panel.width { &panel.height } else { &panel.width };
                other.clone().update(cx, |f, cx| f.take_focus(window, cx));
            }
        }
    }

    fn set_page_size(&mut self, size: (f32, f32), cx: &mut Context<Self>) {
        let Some(panel) = &mut self.resizing else { return };
        panel.size = Some(size);
        for (field, side) in [(&panel.width, size.0), (&panel.height, size.1)] {
            field.update(cx, |f, cx| f.set_text(written(side), cx));
        }
        cx.notify();
    }

    fn use_page_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Resizing { size: Some(size), .. }) = self.resizing else { return };
        let Some(Resizing { pages, scale, .. }) = self.resizing.take() else { return };
        self.focus.focus(window, cx);
        self.picked.active = true;
        cx.notify();
        let Some(document) = self.document.clone() else { return };
        // Those that have this size already stay as they are.
        let differs = |s: &(f32, f32)| written(s.0) != written(size.0) || written(s.1) != written(size.1);
        let pages: Vec<usize> = pages.into_iter().filter(|p| self.sizes.get(*p).is_some_and(differs)).collect();
        if pages.is_empty() {
            return;
        }
        match document.resize_pages(&pages, size, scale) {
            Ok(new) => {
                // What was at the top of the view stays there, and pages that were not wider than it do not become so.
                let page = self.page_at(self.scroll.1);
                let part = (self.scroll.1 - self.top(page)) / (self.sizes[page].1 * self.zoom).max(1.0);
                let had_room = self.zoom <= self.width_zoom() * 1.001;
                self.edit(new, "change page size", cx);
                if had_room && self.fit.is_none() {
                    self.zoom = self.zoom.min(self.width_zoom());
                }
                // Above a page there is only a gap, which has the same height for all.
                let within = if part > 0.0 { part.min(1.0) * self.sizes[page].1 * self.zoom } else { -self.gap() / 2.0 };
                self.scroll_to(self.scroll.0, self.top(page) + within);
            }
            Err(e) => self.say(format!("Could not change the size: {}", e.0), cx),
        }
    }

    pub(super) fn page_size_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let panel = self.resizing.as_ref()?;
        let first = *panel.pages.first()?;
        let now = *self.sizes.get(first)?;
        let same = panel.pages.iter().all(|p| self.sizes.get(*p).is_some_and(|s| alike(*s, now)));
        let name = usual(now).map(|i| format!(" ({})", NAMES[i].1)).unwrap_or_default();
        let about = match panel.pages.len() {
            1 => format!("Now {} x {} mm{name}", written(now.0), written(now.1)),
            n if same => format!("{n} pages, now {} x {} mm{name}", written(now.0), written(now.1)),
            n => format!("{n} pages, now of different sizes"),
        };
        let this = cx.weak_entity();
        let choose_size = {
            let this = this.clone();
            move |chosen: Option<usize>, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    let Some(size) = chosen.map(|i| SIZES[i]) else { return };
                    let wide = this.resizing.as_ref().and_then(|r| is_wide(r.size?)).unwrap_or(false);
                    this.set_page_size(turned(size, wide), cx);
                });
            }
        };
        let choose_way = {
            let this = this.clone();
            move |wide: Option<bool>, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    if let (Some(size), Some(wide)) = (this.resizing.as_ref().and_then(|r| r.size), wide) {
                        this.set_page_size(turned(size, wide), cx);
                    }
                });
            }
        };
        let choose_scale = move |scale: bool, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                if let Some(panel) = &mut this.resizing {
                    panel.scale = scale;
                    cx.notify();
                }
            });
        };
        let label = |text: &'static str| div().flex_none().text_color(t.faint).child(text);
        let field = |name: &'static str, field: &Entity<Field>| {
            div().flex_1().min_w_0().flex().items_center().gap_2().child(label(name)).child(boxed(field, t).flex_1().min_w_0())
        };
        let before = first.checked_sub(1).and_then(|p| self.sizes.get(p).copied());
        let usable = panel.size.is_some();
        let panel = Self::panel(t)
            .w(px(400.0))
            .child(Self::panel_title("Page size"))
            .child(div().text_color(t.faint).child(about))
            .child(options(&NAMES, panel.size.and_then(usual), t, choose_size))
            .child(options(&WAYS, panel.size.and_then(is_wide), t, choose_way))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(field("Width", &panel.width))
                    .child(field("Height", &panel.height))
                    .child(label("mm")),
            )
            .children(before.map(|size| {
                let button = text_button("size-before", "Same as page before", false, t);
                div().flex().child(button.on_click(cx.listener(move |this, _, _, cx| this.set_page_size(size, cx))))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().child("Scale content to fit"))
                    .child(options(&SCALING, panel.scale, t, choose_scale).w(px(120.0)).flex_none()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(text_button("size-cancel", "Cancel", false, t).on_click(cx.listener(|this, _, window, cx| {
                        this.close_page_size(window, cx);
                    })))
                    .child(
                        text_button("size-use", "Change", true, t)
                            .when(!usable, |d| d.opacity(0.4))
                            .on_click(cx.listener(|this, _, window, cx| this.use_page_size(window, cx))),
                    ),
            );
        Some(Self::over_pages().child(panel))
    }
}

#[cfg(test)]
mod tests {
    // Not everything, as GPUI has a `test` of its own.
    use super::{SIZES, is_wide, read, turned, usual, written};

    #[test]
    fn lengths_in_millimetres() {
        assert_eq!((written(595.276), written(841.89), written(612.0)), ("210".into(), "297".into(), "215.9".into()));
        for text in ["210", " 210 mm", "210,0", "210.0mm"] {
            assert!(read(text).is_some_and(|v| (v - 595.276).abs() < 0.01), "{text}");
        }
        for text in ["", "mm", "0", "-5", "1e9", "NaN", "wide"] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn usual_sizes() {
        assert_eq!(usual((595.0, 842.0)), Some(1));
        assert_eq!(usual((792.0, 612.0)), Some(3));
        assert_eq!(usual((600.0, 600.0)), None);
        assert_eq!(turned(SIZES[1], true), (841.89, 595.276));
        assert_eq!((is_wide((2.0, 1.0)), is_wide((1.0, 2.0)), is_wide((1.0, 1.0))), (Some(true), Some(false), None));
        // Each as wide as its name says, in millimetres.
        assert_eq!(SIZES.map(|s| written(s.0)), ["297", "210", "148", "215.9", "215.9"]);
        assert_eq!(SIZES.map(|s| written(s.1)), ["420", "297", "210", "279.4", "355.6"]);
    }
}
