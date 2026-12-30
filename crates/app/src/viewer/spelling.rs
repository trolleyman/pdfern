//! Marking words that may be wrong in text boxes and in text of the page that is being edited, and the menu with what they could be instead.
use super::*;
use crate::spelling;
use pdfrond_pdf::Face;

pub(super) const WAVE: Rgba = Rgba { r: 0.88, g: 0.12, b: 0.12, a: 1.0 };
/// How many suggestions there are at most.
const GUESSES: usize = 5;

/// How long typing has to pause before the text is checked, as that can take longer than a frame.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(200);

/// What is known about the text box that is being typed in.
#[derive(Default)]
pub(super) struct Checked {
    /// What it says. None if nothing is being typed.
    text: Option<String>,
    /// Whether that changed since the text box was opened.
    typed: bool,
    wrong: Vec<Range<usize>>,
    /// A wrong word that is still being typed. It does not show until the cursor leaves it.
    held: Option<Range<usize>>,
    /// Words to leave alone, for as long as the window is open.
    ignored: HashSet<String>,
    menu: Option<Menu>,
    /// Waits for a pause.
    waiting: Option<Task<()>>,
}

struct Menu {
    at: Point<Pixels>,
    word: Range<usize>,
    guesses: Vec<String>,
    /// What was selected, and how the pages were scrolled and zoomed. The menu closes when that changes.
    with: (Range<usize>, (f32, f32), f32),
}

/// Whether a place, or a selection, is in a word or right beside it.
fn touches(word: &Range<usize>, selection: &Range<usize>) -> bool {
    word.start <= selection.end && selection.start <= word.end
}

/// Where words are after the text around them changed. Without those that the change is in or beside.
fn moved(words: &[Range<usize>], old: &str, new: &str) -> Vec<Range<usize>> {
    let start = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    let same = old.bytes().rev().zip(new.bytes().rev()).take_while(|(a, b)| a == b).count();
    let end = same.min(old.len().min(new.len()) - start);
    let place = |w: &Range<usize>| match () {
        _ if w.end < start => Some(w.clone()),
        _ if w.start > old.len() - end => Some(w.start + new.len() - old.len()..w.end + new.len() - old.len()),
        _ => None,
    };
    words.iter().filter_map(place).collect()
}

impl Checked {
    /// Notes what the text box says and what is selected. Returns whether the text has to be checked.
    fn follow(&mut self, text: &str, selection: &Range<usize>) -> bool {
        let changed = self.text.as_deref() != Some(text);
        if changed {
            let old = self.text.replace(text.into());
            // In a text box that was only just opened, nothing was typed yet.
            self.typed = old.is_some();
            self.wrong = moved(&self.wrong, &old.unwrap_or_default(), text);
            (self.held, self.menu) = (None, None);
        }
        self.held.take_if(|w| !touches(w, selection));
        changed
    }

    /// Takes the words that may be wrong in the text.
    fn found(&mut self, wrong: Vec<Range<usize>>, selection: &Range<usize>) {
        let text = self.text.as_deref().unwrap_or_default();
        self.wrong = wrong;
        self.wrong.retain(|w| text.get(w.clone()).is_some_and(|w| !self.ignored.contains(w)));
        self.held = self.wrong.iter().find(|w| self.typed && touches(w, selection)).cloned();
    }

    fn shown(&self) -> impl Iterator<Item = &Range<usize>> {
        self.wrong.iter().filter(|w| self.held.as_ref() != Some(w))
    }

    fn ignore(&mut self, word: &str) {
        let text = self.text.as_deref().unwrap_or_default();
        self.wrong.retain(|w| text.get(w.clone()) != Some(word));
        self.ignored.insert(word.into());
    }

    /// Forgets the text, so that it is checked again if it is still there.
    fn forget(&mut self) {
        *self = Checked { ignored: std::mem::take(&mut self.ignored), ..Default::default() };
    }
}

/// The faces of a text after a part of it was replaced by `new` bytes, which look like the start of what was there.
pub(super) fn replace_faces(faces: &[(usize, Face)], part: &Range<usize>, new: usize, length: usize) -> Vec<(usize, Face)> {
    let end = part.start + new;
    let mut out: Vec<_> = faces.iter().copied().filter(|f| f.0 < part.start).collect();
    out.push((part.start, Face::at(faces, part.start)));
    out.push((end, Face::at(faces, part.end)));
    out.extend(faces.iter().filter(|f| f.0 > part.end).map(|f| (f.0 - part.end + end, f.1)));
    Face::tidy(&out, length)
}

/// A wavy line near the bottom of each area.
pub(super) fn waves(areas: &[Bounds<Pixels>]) -> Vec<Vec<Point<Pixels>>> {
    let wave = |area: &Bounds<Pixels>| {
        // Larger text has larger waves.
        let step = (area.size.height * 0.1).clamp(px(1.5), px(4.0));
        let y = area.top() + area.size.height * 0.92;
        let count = (area.size.width / step).ceil() as usize;
        (0..=count).map(|i| point((area.left() + step * i as f32).min(area.right()), if i % 2 == 0 { y } else { y - step * 0.8 })).collect()
    };
    areas.iter().map(wave).collect()
}

/// The same between the corners of an area that may be turned, from its top left clockwise.
pub(super) fn wave_between([a, b, _, d]: [(f32, f32); 4]) -> Vec<(f32, f32)> {
    let (wide, high) = ((b.0 - a.0).hypot(b.1 - a.1), (d.0 - a.0).hypot(d.1 - a.1));
    let area = Bounds::new(Default::default(), size(px(wide), px(high)));
    let place = |p: &Point<Pixels>| {
        let (x, y) = (f32::from(p.x) / wide.max(0.01), f32::from(p.y) / high.max(0.01));
        (a.0 + (b.0 - a.0) * x + (d.0 - a.0) * y, a.1 + (b.1 - a.1) * x + (d.1 - a.1) * y)
    };
    waves(&[area])[0].iter().map(place).collect()
}

impl Viewer {
    /// What somebody is typing in, if that is checked.
    fn checked_field(&self) -> &Entity<Field> {
        self.typed_field().unwrap_or(self.markup.field())
    }

    /// Where the words that may be wrong are, from the top left of the text that is being typed, and their colour.
    pub(super) fn wrong_words(&mut self, cx: &mut Context<Self>) -> (Vec<Bounds<Pixels>>, Hsla) {
        let field = self.checked_field().read(cx);
        if !spelling::is_available() || Settings::of(cx).spelling == Spelling::Off {
            self.spelling.forget();
        } else if self.spelling.follow(field.text(), &field.selection()) {
            // This drops the one before, so that only the last change counts.
            self.spelling.waiting = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                spelling::prepare().await;
                let _ = this.update(cx, |this, cx| this.check_spelling(cx));
            }));
        }
        let field = self.checked_field().read(cx);
        (self.spelling.shown().flat_map(|w| field.rects(w.clone())).collect(), WAVE.into())
    }

    fn check_spelling(&mut self, cx: &mut Context<Self>) {
        let field = self.checked_field().read(cx);
        // If it changed again just now, the next frame sees to it.
        if self.spelling.text.as_deref() == Some(field.text()) {
            self.spelling.found(spelling::check(field.text()), &field.selection());
            cx.notify();
        }
    }

    /// A press of the right button. On a word that may be wrong, it opens the menu.
    pub(super) fn spelling_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.mouse = e.position;
        let at = if self.is_typing_over() { self.mouse_in_typed() } else { self.mouse_in_text() };
        let Some(at) = at else { return };
        let field = self.checked_field().read(cx);
        let hit = |w: &&Range<usize>| field.rects((*w).clone()).iter().any(|r| r.contains(&at));
        let Some(word) = self.spelling.wrong.iter().find(hit).cloned() else { return };
        let mut guesses = field.text().get(word.clone()).map(|w| spelling::suggest(w, field.text())).unwrap_or_default();
        guesses.truncate(GUESSES);
        let with = (field.selection(), self.scroll, self.zoom);
        self.spelling.menu = Some(Menu { at: e.position, word, guesses, with });
        // The text keeps the focus.
        window.prevent_default();
        self.refocus(window, cx);
        cx.notify();
    }

    pub(super) fn close_spelling_menu(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.spelling.menu.take().is_some()
    }

    pub(super) fn draw_spelling_menu(&mut self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        if !self.markup.is_typing_text() && !self.is_typing_over() {
            // The next text box starts afresh.
            self.spelling.forget();
        }
        let now = (self.checked_field().read(cx).selection(), self.scroll, self.zoom);
        self.spelling.menu.take_if(|m| m.with != now);
        let menu = self.spelling.menu.as_ref()?;
        let word: SharedString = self.spelling.text.as_ref()?.get(menu.word.clone())?.to_string().into();

        let row = |id: (&'static str, usize), name: SharedString| {
            let row = div().id(id).flex_none().h(px(28.0)).px_2().flex().items_center().rounded(px(5.0));
            row.hover(|s| s.bg(t.hover)).child(div().min_w_0().truncate().child(name))
        };
        let guesses = menu.guesses.iter().enumerate().map(|(i, guess)| {
            let (guess, part): (SharedString, _) = (guess.clone().into(), menu.word.clone());
            row(("guess", i), guess.clone()).on_click(cx.listener(move |this, _, window, cx| {
                this.close_spelling_menu(cx);
                this.replace_typed(part.clone(), &guess, window, cx);
            }))
        });
        let guesses: Vec<_> = guesses.collect();
        let rows = guesses.len().max(1) + if spelling::LEARNS { 2 } else { 1 };
        let (wide, high) = (200.0, rows as f32 * 28.0 + 21.0);
        let x = (f32::from(menu.at.x) - self.corner.0).min(self.content.0 - wide - 8.0).max(4.0);
        let y = (f32::from(menu.at.y) - self.corner.1).min(self.content.1 - high - 8.0).max(4.0);
        let learnt = word.clone();
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(wide))
                .p(px(5.0))
                .flex()
                .flex_col()
                .rounded(px(8.0))
                .bg(t.panel)
                .border_1()
                .border_color(t.line)
                .shadow_lg()
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.close_spelling_menu(cx);
                }))
                .when(guesses.is_empty(), |d| {
                    d.child(div().h(px(28.0)).px_2().flex().items_center().text_color(t.faint).child("No suggestions"))
                })
                .children(guesses)
                .child(div().h(px(1.0)).mx_2().my(px(4.0)).flex_none().bg(t.line))
                .child(row(("ignore", 0), "Ignore".into()).on_click(cx.listener(move |this, _, _, cx| {
                    this.close_spelling_menu(cx);
                    this.spelling.ignore(&word);
                })))
                .when(spelling::LEARNS, |d| {
                    d.child(row(("learn", 0), "Add to dictionary".into()).on_click(cx.listener(move |this, _, _, cx| {
                        spelling::learn(&learnt);
                        this.spelling.forget();
                        cx.notify();
                    })))
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Checked, Face, moved, replace_faces, touches, waves};
    use gpui::{Bounds, point, px, size};
    use std::ops::Range;

    /// Finds every "teh" and "wrod".
    fn check(text: &str) -> Vec<Range<usize>> {
        let mut found: Vec<_> = ["teh", "wrod"].iter().flat_map(|w| text.match_indices(w).map(|(i, w)| i..i + w.len())).collect();
        found.sort_by_key(|w| w.start);
        found
    }

    #[test]
    fn knows_the_word_at_a_place() {
        let at = |place: usize| touches(&(4..8), &(place..place));
        assert_eq!([3, 4, 6, 8, 9].map(at), [false, true, true, true, false]);
        assert!(touches(&(4..8), &(0..20)) && !touches(&(4..8), &(9..20)));
    }

    /// What happens for a text and a place of the cursor, once typing pauses.
    fn see(checked: &mut Checked, text: &str, cursor: usize) -> Vec<Range<usize>> {
        if checked.follow(text, &(cursor..cursor)) {
            checked.found(check(text), &(cursor..cursor));
        }
        checked.shown().cloned().collect()
    }

    #[test]
    fn leaves_out_the_word_being_typed() {
        let mut checked = Checked::default();
        see(&mut checked, "", 0);
        assert!(see(&mut checked, "a teh", 5).is_empty(), "the cursor is still behind it");
        assert_eq!(see(&mut checked, "a teh ", 6), [2..5]);
        // Going back to it does not hide it, but changing it does, until the cursor leaves.
        assert_eq!(see(&mut checked, "a teh ", 4), [2..5]);
        assert!(see(&mut checked, "a wrod ", 4).is_empty());
        assert_eq!(see(&mut checked, "a wrod ", 1), [2..6]);
        assert_eq!(see(&mut checked, "a wrod ", 3), [2..6]);
    }

    #[test]
    fn marks_all_of_a_text_box_that_is_opened() {
        let mut checked = Checked::default();
        assert_eq!(see(&mut checked, "teh wrod", 8), [0..3, 4..8]);
        assert!(!checked.follow("teh wrod", &(0..8)), "it is only checked again when it changes");
    }

    #[test]
    fn marks_move_with_their_words_until_the_next_check() {
        let mut checked = Checked::default();
        see(&mut checked, "teh \u{e9} wrod teh", 7);
        assert!(checked.follow("teh \u{e8}\u{e8} wrod teh", &(8..8)));
        assert_eq!(checked.wrong, [0..3, 9..13, 14..17]);
        // Not a word that changes, or that the change is right beside.
        assert_eq!(moved(&[0..3, 4..8], "teh wrod", "teh wro"), [0..3]);
        assert_eq!(moved(&[0..3, 4..8], "teh wrod", "tehn wrod"), [5..9]);
        assert!(moved(&[0..3, 4..7], "teh teh", "").is_empty());
        assert_eq!(moved(&[0..3, 4..7], "teh teh", "teh teh teh"), [0..3]);
    }

    #[test]
    fn ignores_words() {
        let mut checked = Checked::default();
        see(&mut checked, "teh wrod teh", 0);
        checked.ignore("teh");
        assert_eq!(see(&mut checked, "teh wrod teh", 0), [4..8]);
        checked.forget();
        assert_eq!(checked.shown().count(), 0);
        assert_eq!(see(&mut checked, "wrod teh", 0), [0..4], "also in the next text box");
    }

    #[test]
    fn replacing_keeps_faces() {
        let (plain, bold) = (Face::default(), Face { bold: true, ..Default::default() });
        let italic = Face { italic: true, ..plain };
        // "an ello is" with the wrong word bold and what is behind the next space italic.
        let faces = [(3, bold), (7, plain), (8, italic)];
        assert_eq!(replace_faces(&faces, &(3..7), 5, 11), [(3, bold), (8, plain), (9, italic)]);
        // Shorter, at the start, and at the end.
        assert_eq!(replace_faces(&[(0, bold), (4, plain), (5, italic)], &(0..4), 1, 7), [(0, bold), (1, plain), (2, italic)]);
        assert_eq!(replace_faces(&[(3, bold)], &(3..7), 5, 8), [(3, bold)]);
        // Half of it was bold: all of it looks like its start, and what is behind it stays as it was.
        assert_eq!(replace_faces(&[(5, bold)], &(3..7), 4, 10), [(7, bold)]);
    }

    #[test]
    fn waves_stay_below_their_word() {
        let area = Bounds::new(point(px(10.0), px(20.0)), size(px(31.0), px(14.0)));
        let wave = &waves(&[area])[0];
        assert_eq!((wave[0].x, wave[wave.len() - 1].x), (area.left(), area.right()));
        assert!(wave.iter().all(|p| p.y > area.center().y && p.y < area.bottom()));
    }
}
