//! The signatures, stamps and images to choose from, in a row above the tools or in a column beside them. What is chosen follows the mouse,
//! faintly, and a click puts it on the page.
use super::markup::{Spot, Tool, bar};
use super::signature::{Signature, card, small_button};
use super::stamps::{Stamp, as_png};
use super::*;
use pdfrond::{New, Picture, Show};

/// Of a card, in window pixels.
const CARD: Spot = (112.0, 60.0);
/// The gap between two of them.
const GAP: f32 = 6.0;
/// How many images are kept, by their paths.
const MOST: usize = 8;
/// Images in the cards are not larger than this.
const SMALL: u32 = 320;
/// More pixels than this take too long to draw while zooming. It is only shown faintly anyway.
const LARGEST: f32 = 4.0e6;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Stock {
    Image,
    Signature,
    Stamp,
}

#[derive(Clone)]
pub(super) enum Thing {
    Signature(Signature),
    Stamp(Stamp),
    Image(Recent),
}

/// An image that was used before, or was just opened.
#[derive(Clone)]
pub(super) struct Recent {
    name: String,
    /// Not on the web.
    path: Option<PathBuf>,
    /// A small one for its card.
    small: Signature,
    /// The whole one, once it was read.
    picture: Option<Arc<Picture>>,
}

/// What follows the mouse: its picture, which is `scale` pixels to a point, and its size on the page.
struct Ghost {
    image: Arc<RenderImage>,
    scale: f32,
    size: Spot,
}

/// A card that the mouse holds. What is one way along a row is the other way down a column.
struct Held {
    at: usize,
    /// Where the mouse would be if the card was in its place, and where it is, along the row or column.
    from: f32,
    now: f32,
    moved: bool,
    /// Whether it has another place than before.
    changed: bool,
}

pub(super) struct Shelf {
    stock: Stock,
    things: Vec<Thing>,
    chosen: Option<usize>,
    /// The one that was chosen last, also while none is. Not for images.
    last: usize,
    /// Which one is asked about before it is removed.
    removing: Option<usize>,
    ghost: Option<Ghost>,
    held: Option<Held>,
    /// How far each card still is from its place, and how much longer the row still is than its cards. All of it soon goes to nothing.
    slides: Vec<f32>,
    longer: f32,
    slid: Option<Instant>,
    /// Whether the press that ends was for moving a card, so that it is no click.
    dragged: bool,
}

impl Shelf {
    /// How far each card is from its place, for as many as there are.
    fn slides(&mut self) -> &mut Vec<f32> {
        self.slides.resize(self.things.len(), 0.0);
        &mut self.slides
    }

    /// Moves the card that is held to where the mouse is, and those that it passes out of its way. `step` is from one card to the next.
    fn drag_to(&mut self, now: f32, step: f32) {
        let count = self.things.len();
        self.slides();
        let Some(held) = &mut self.held else { return };
        held.now = now;
        held.moved |= (held.now - held.from).abs() > 4.0;
        while held.moved {
            let off = held.now - held.from;
            let to = match () {
                _ if off > step / 2.0 && held.at + 1 < count => held.at + 1,
                _ if off < -step / 2.0 && held.at > 0 => held.at - 1,
                _ => break,
            };
            let way = if to > held.at { step } else { -step };
            self.things.swap(held.at, to);
            self.slides.swap(held.at, to);
            // The other one was there until now.
            self.slides[held.at] += way;
            let follow = |c: usize| if c == held.at { to } else if c == to { held.at } else { c };
            (self.chosen, self.last) = (self.chosen.map(follow), follow(self.last));
            (held.at, held.from, held.changed) = (to, held.from + way, true);
        }
    }

    /// Where the held card is beside its place, no further than the ends of the row.
    fn held_off(&self) -> Option<(usize, f32)> {
        let held = self.held.as_ref().filter(|h| h.moved)?;
        let least = if held.at == 0 { 0.0 } else { f32::MIN };
        let most = if held.at + 1 == self.things.len() { 0.0 } else { f32::MAX };
        Some((held.at, (held.now - held.from).clamp(least, most)))
    }
}

impl Viewer {
    fn placing(&self) -> Option<Stock> {
        if let Some(Tool::Place(stock)) = self.markup.tool() { Some(stock) } else { None }
    }

    pub(super) fn is_placing(&self) -> bool {
        self.placing().is_some()
    }

    /// The button for one of these. If there are none yet, it makes or opens one right away.
    pub(super) fn open_shelf(&mut self, stock: Stock, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        let closes = self.placing() == Some(stock);
        self.pick(Some(Tool::Place(stock)), cx);
        self.empty_shelf();
        if closes {
            return;
        }
        let things: Vec<Thing> = match stock {
            Stock::Signature => Signature::saved().into_iter().map(Thing::Signature).collect(),
            Stock::Stamp => Stamp::saved().into_iter().map(Thing::Stamp).collect(),
            Stock::Image => vec![],
        };
        let none = things.is_empty();
        // The one that was used last is likely meant again.
        let last = match stock {
            Stock::Signature => Settings::of(cx).last_signature,
            Stock::Stamp => Settings::of(cx).last_stamp,
            Stock::Image => 0,
        };
        let last = last.min(things.len().saturating_sub(1));
        let chosen = (!none).then_some(last);
        self.shelf = Some(Shelf { stock, things, chosen, last, removing: None, ghost: None, held: None, slides: vec![], longer: 0.0, slid: None, dragged: false });
        // So that Escape closes it.
        self.focus.focus(window, cx);
        if stock == Stock::Image {
            return self.look_for_images(window, cx);
        }
        if none {
            self.new_thing(stock, window, cx);
        }
    }

    fn empty_shelf(&mut self) {
        if let Some(ghost) = self.shelf.take().and_then(|s| s.ghost) {
            self.retired.push(ghost.image);
        }
    }

    /// Goes back to the usual tool if there is nothing to choose, such as when making the first one was given up.
    pub(super) fn leave_empty_shelf(&mut self, cx: &mut Context<Self>) {
        if self.is_placing() && self.shelf.as_ref().is_none_or(|s| s.things.is_empty()) {
            self.empty_shelf();
            self.pick(None, cx);
        }
    }

    fn new_thing(&mut self, stock: Stock, window: &mut Window, cx: &mut Context<Self>) {
        match stock {
            Stock::Signature => self.make_signature(cx),
            Stock::Stamp => self.make_stamp(window, cx),
            Stock::Image => self.open_image(window, cx),
        }
    }

    /// Adds what was just made, which then follows the mouse.
    pub(super) fn put_on_shelf(&mut self, thing: Thing, cx: &mut Context<Self>) {
        let Some(shelf) = &mut self.shelf else { return };
        let at = if shelf.stock == Stock::Image { 0 } else { shelf.things.len() };
        shelf.things.insert(at, thing);
        shelf.slides.clear();
        self.choose_thing(Some(at), cx);
        self.keep_things(cx);
    }

    fn choose_thing(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let Some(shelf) = &mut self.shelf else { return };
        (shelf.chosen, shelf.removing) = (at, None);
        shelf.last = at.unwrap_or(shelf.last);
        self.retired.extend(shelf.ghost.take().map(|g| g.image));
        self.keep_last(cx);
        cx.notify();
    }

    /// Remembers which one was chosen last, for the next time.
    fn keep_last(&mut self, cx: &mut Context<Self>) {
        let Some(Shelf { stock, last, .. }) = self.shelf else { return };
        let now = Settings::of(cx);
        let same = match stock {
            Stock::Signature => now.last_signature == last,
            Stock::Stamp => now.last_stamp == last,
            Stock::Image => true,
        };
        let change = |s: &mut Settings| if stock == Stock::Stamp { s.last_stamp = last } else { s.last_signature = last };
        if !same && let Err(e) = Settings::change(cx, change) {
            self.say(e, cx);
        }
    }

    /// Lets go of what follows the mouse. Whether there was something.
    pub(super) fn drop_thing(&mut self, cx: &mut Context<Self>) -> bool {
        let several = self.is_placing() && self.shelf.as_ref().is_some_and(|s| s.chosen.is_some() && s.things.len() > 1);
        if several {
            self.choose_thing(None, cx);
        }
        several
    }

    fn keep_things(&mut self, cx: &mut Context<Self>) {
        let Some(shelf) = &self.shelf else { return };
        let data = |t: &Thing| match t {
            Thing::Signature(s) => s.data(),
            Thing::Stamp(s) => s.data(),
            Thing::Image(_) => vec![],
        };
        let all: Vec<Vec<u8>> = shelf.things.iter().map(data).collect();
        let kept = match shelf.stock {
            Stock::Signature => crate::settings::signatures::save(&all).map_err(|e| format!("Could not save the signatures: {e}")),
            Stock::Stamp => crate::settings::signatures::save_stamps(&all).map_err(|e| format!("Could not save the stamps: {e}")),
            Stock::Image => {
                let paths = shelf.things.iter().filter_map(|t| if let Thing::Image(r) = t { r.path.clone() } else { None });
                let paths: Vec<PathBuf> = paths.take(MOST).collect();
                if Settings::of(cx).images == paths { Ok(()) } else { Settings::change(cx, |s| s.images = paths) }
            }
        };
        if let Err(e) = kept {
            self.say(e, cx);
        }
    }

    fn remove_thing(&mut self, at: usize, cx: &mut Context<Self>) {
        let step = self.shelf_step(cx);
        let Some(shelf) = self.shelf.as_mut().filter(|s| at < s.things.len()) else { return };
        // Those after it close the gap.
        shelf.slides()[at..].iter_mut().for_each(|s| *s += step);
        shelf.slides.remove(at);
        shelf.things.remove(at);
        shelf.longer += step;
        // The one after it takes its place, or the last one.
        shelf.last = if shelf.last > at { shelf.last - 1 } else { shelf.last }.min(shelf.things.len().saturating_sub(1));
        // Another one that was chosen still is.
        let chosen = shelf.chosen.filter(|c| *c != at).map(|c| if c > at { c - 1 } else { c });
        self.choose_thing(chosen, cx);
        self.keep_things(cx);
        self.leave_empty_shelf(cx);
    }

    /// From one card to the next, along the row or down the column.
    fn shelf_step(&self, cx: &App) -> f32 {
        GAP + if self.has_options_beside(cx) { CARD.1 } else { CARD.0 }
    }

    /// Where the mouse is along that.
    fn along_shelf(&self, at: Point<Pixels>, cx: &App) -> f32 {
        f32::from(if self.has_options_beside(cx) { at.y } else { at.x })
    }

    fn drag_thing(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let (now, step) = (self.along_shelf(e.position, cx), self.shelf_step(cx));
        if let Some(shelf) = &mut self.shelf {
            shelf.drag_to(now, step);
            cx.notify();
        }
    }

    fn drop_held(&mut self, cx: &mut Context<Self>) {
        let Some(shelf) = &mut self.shelf else { return };
        let off = shelf.held_off();
        let Some(held) = shelf.held.take() else { return };
        shelf.dragged = held.moved;
        if let Some((at, off)) = off {
            shelf.slides()[at] = off;
        }
        if held.changed {
            self.keep_things(cx);
            self.keep_last(cx);
        }
        cx.notify();
    }

    /// Lets the cards go to their places a little further. Called for each frame.
    pub(super) fn slide_shelf(&mut self, window: &mut Window) {
        let Some(shelf) = &mut self.shelf else { return };
        let still = |v: f32| v.abs() < 0.5;
        if still(shelf.longer) && shelf.slides.iter().all(|s| still(*s)) {
            shelf.slides.fill(0.0);
            (shelf.longer, shelf.slid) = (0.0, None);
            return;
        }
        let now = Instant::now();
        let seconds = shelf.slid.replace(now).map_or(0.0, |last| (now - last).as_secs_f32().min(0.1));
        let left = (-COAST * seconds).exp();
        shelf.slides.iter_mut().for_each(|s| *s *= left);
        shelf.longer *= left;
        window.request_animation_frame();
    }

    // Images

    /// Finds the last images that are still there, without waiting for disks that may be slow.
    fn look_for_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = Settings::of(cx).images.clone();
        if paths.is_empty() {
            return self.open_image(window, cx);
        }
        let found = cx.background_executor().spawn(async move { paths.into_iter().filter_map(recent).collect::<Vec<_>>() });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(shelf) = this.shelf.as_mut().filter(|s| s.stock == Stock::Image && s.things.is_empty()) else { return };
                shelf.things = found.into_iter().map(Thing::Image).collect();
                if shelf.things.is_empty() {
                    this.open_image(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Pictures, window, cx);
        cx.spawn(async move |this, cx| {
            let chosen = match chosen.await {
                Ok(Some(file)) => file,
                Ok(None) => return drop(this.update(cx, |this, cx| this.leave_empty_shelf(cx))),
                Err(e) => return drop(this.update(cx, |this, cx| {
                    this.say(e, cx);
                    this.leave_empty_shelf(cx);
                })),
            };
            let read = async move {
                let both = markup::read_picture(&chosen.data).zip(as_png(&chosen.data, SMALL));
                let Some((picture, small)) = both else { return Err(chosen.name) };
                Ok(Recent { name: chosen.name, path: chosen.path, small: Signature::picture(small), picture: Some(Arc::new(picture)) })
            };
            let read = cx.background_executor().spawn(read).await;
            let _ = this.update(cx, |this, cx| match read {
                Ok(new) => {
                    if let Some(shelf) = &mut this.shelf {
                        // It moves to the front if it was there.
                        shelf.things.retain(|t| !matches!(t, Thing::Image(r) if r.path.is_some() && r.path == new.path));
                    }
                    this.put_on_shelf(Thing::Image(new), cx);
                }
                Err(name) => {
                    this.say(format!("Can't read {name}"), cx);
                    this.leave_empty_shelf(cx);
                }
            });
        })
        .detach();
    }

    /// Reads the whole image of a card, and then chooses it.
    fn read_image(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let from = path.clone();
        let read = cx.background_executor().spawn(async move { markup::read_picture(&platform::read_plain(&from)?) });
        cx.spawn(async move |this, cx| {
            let picture = read.await;
            let _ = this.update(cx, |this, cx| {
                let here = |t: &Thing| matches!(t, Thing::Image(r) if r.path.as_ref() == Some(&path));
                let Some(at) = this.shelf.as_ref().and_then(|s| s.things.iter().position(here)) else { return };
                let Some(picture) = picture else {
                    this.remove_thing(at, cx);
                    return this.say("This image is not there any more", cx);
                };
                if let Some(Thing::Image(image)) = this.shelf.as_mut().and_then(|s| s.things.get_mut(at)) {
                    image.picture = Some(Arc::new(picture));
                }
                this.choose_thing(Some(at), cx);
            });
        })
        .detach();
    }

    // On the page

    fn chosen_thing(&self) -> Option<Thing> {
        let shelf = self.shelf.as_ref().filter(|s| Some(s.stock) == self.placing())?;
        shelf.things.get(shelf.chosen?).cloned()
    }

    /// Its size on a page in points, before it is made smaller to fit there.
    fn thing_size(&self, thing: &Thing, cx: &App) -> Option<Spot> {
        match thing {
            Thing::Signature(s) => Some(s.size()),
            Thing::Stamp(s) => s.size(self.document.as_ref()?, cx),
            Thing::Image(r) => r.picture.as_ref().map(|p| (p.width as f32 * 0.75, p.height as f32 * 0.75)),
        }
    }

    /// The same for a page, with how much smaller it is there.
    fn size_on(&self, page: usize, thing: &Thing, cx: &App) -> Option<(Spot, f32)> {
        let ((w, h), (pw, ph)) = (self.thing_size(thing, cx)?, *self.sizes.get(page)?);
        let fit = (pw * 0.8 / w.max(1.0)).min(ph * 0.8 / h.max(1.0)).min(1.0);
        Some(((w * fit, h * fit), fit))
    }

    /// Its middle, so that all of it is on the page.
    fn place_for(&self, page: usize, (x, y): Spot, (w, h): Spot) -> Spot {
        let (pw, ph) = self.sizes[page];
        (x.clamp(w / 2.0, (pw - w / 2.0).max(w / 2.0)), y.clamp(h / 2.0, (ph - h / 2.0).max(h / 2.0)))
    }

    /// A click on a page puts down what follows the mouse.
    pub(super) fn place_thing(&mut self, page: usize, at: Spot, cx: &mut Context<Self>) {
        let Some(thing) = self.chosen_thing() else { return };
        let Some((size, fit)) = self.size_on(page, &thing, cx) else { return };
        let middle = self.place_for(page, at, size);
        match &thing {
            Thing::Signature(s) => s.with_new(middle, fit, |new| self.add_chosen(page, new, cx)),
            Thing::Stamp(s) => s.with_new(middle, fit, &comments::own_name(cx), |new| self.add_chosen(page, new, cx)),
            Thing::Image(r) => with_image(r, middle, fit, |new| self.add_chosen(page, new, cx)),
        };
        if self.markup.chosen_place().is_some() {
            match thing {
                Thing::Signature(_) => self.name_step("add signature"),
                Thing::Stamp(_) => self.name_step("add stamp"),
                Thing::Image(_) => {
                    // The last one that was used comes first.
                    if let Some(shelf) = &mut self.shelf
                        && let Some(at) = shelf.chosen
                    {
                        shelf.things[..=at].rotate_right(1);
                    }
                    self.keep_things(cx);
                }
            }
        }
        if self.shelf.as_ref().is_some_and(|s| s.stock == Stock::Stamp) {
            // Stamps are often put in several places, so the next one follows the mouse already.
            self.markup.take_chosen();
            self.markup.set_tool(Tool::Place(Stock::Stamp));
        } else {
            self.empty_shelf();
        }
        cx.notify();
    }

    /// Makes the picture that follows the mouse, by drawing the thing on an empty page.
    fn make_ghost(&mut self, page: usize, cx: &App) -> Option<()> {
        let thing = self.chosen_thing()?;
        let (size, fit) = self.size_on(page, &thing, cx)?;
        let scale = (self.zoom * self.pixels).min((LARGEST / (size.0 * size.1).max(1.0)).sqrt());
        let shelf = self.shelf.as_mut()?;
        if shelf.ghost.as_ref().is_some_and(|g| g.scale == scale && g.size == size) {
            return Some(());
        }
        let blank = Document::blank(size.0, size.1).ok()?;
        let middle = (size.0 / 2.0, size.1 / 2.0);
        let put = |new: New| blank.annotate(0, new).ok();
        let (made, id) = match &thing {
            Thing::Signature(s) => s.with_new(middle, fit, put),
            Thing::Stamp(s) => s.with_new(middle, fit, &comments::own_name(cx), put),
            Thing::Image(r) => with_image(r, middle, fit, put),
        }??;
        let side = |v: f32| (v * scale).ceil().max(1.0) as u32;
        let mut r = made.render_some(0, scale, [0, 0, side(size.0), side(size.1)], Show::Only(vec![id])).ok()?;
        // GPUI wants BGRA.
        r.rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        let image = Arc::new(RenderImage::new([image::Frame::new(image::RgbaImage::from_raw(r.width, r.height, r.rgba)?)]));
        self.retired.extend(shelf.ghost.replace(Ghost { image, scale, size }).map(|g| g.image));
        Some(())
    }

    /// What follows the mouse, on the page that it is over.
    pub(super) fn draw_ghost(&mut self, page: usize, cx: &App) -> Option<AnyElement> {
        let (on, x, y) = self.point_on_page(self.mouse);
        let (w, h) = *self.sizes.get(page)?;
        let over = on == page && (0.0..=w).contains(&x) && (0.0..=h).contains(&y) && self.over_pages;
        if !over || !self.is_placing() {
            return None;
        }
        self.make_ghost(page, cx)?;
        let ghost = self.shelf.as_ref()?.ghost.as_ref()?;
        let (size, zoom) = (ghost.size, self.zoom);
        let middle = self.place_for(page, (x, y), size);
        let shown = img(ghost.image.clone()).absolute().w(px(size.0 * zoom)).h(px(size.1 * zoom)).object_fit(ObjectFit::Fill).opacity(0.55);
        Some(shown.left(px((middle.0 - size.0 / 2.0) * zoom)).top(px((middle.1 - size.1 / 2.0) * zoom)).into_any_element())
    }

    // The cards

    /// `upright` is for beside the tools.
    pub(super) fn shelf_bar(&self, upright: bool, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let shelf = self.shelf.as_ref()?;
        let cards: Vec<_> = shelf.things.iter().enumerate().map(|(i, thing)| self.thing_card(shelf, i, thing, upright, t, cx)).collect();
        let stock = shelf.stock;
        let hint = match stock {
            Stock::Image => "Open an image",
            Stock::Signature => "New signature",
            Stock::Stamp => "New stamp",
        };
        let new = div().id("shelf-new").flex_none().rounded(px(6.0)).border_1().border_dashed().border_color(t.faint);
        let new = new.map(|d| if upright { d.w(px(CARD.0)).h(px(34.0)) } else { d.w(px(44.0)).h(px(CARD.1)) });
        let new = new.flex().items_center().justify_center().hover(|s| s.bg(t.hover)).tooltip(tip(hint.into()));
        let new = new.child(svg().path("plus").size(px(18.0)).text_color(t.text)).on_click(cx.listener(move |this, _, window, cx| this.new_thing(stock, window, cx)));
        let list = div().id("shelf").flex().gap(px(GAP));
        let long = shelf.things.len() as f32 * self.shelf_step(cx) - GAP + shelf.longer;
        let list = if upright {
            list.flex_col().h(px(long)).max_h(px((self.view.1 - 80.0).max(80.0))).overflow_y_scroll()
        } else {
            list.w(px(long)).max_w(px((self.view.0 - 90.0).max(80.0))).overflow_x_scroll()
        };
        let bar = bar(t).gap(px(GAP)).when(upright, |d| d.flex_col());
        Some(bar.when(!shelf.things.is_empty(), |d| d.child(list.children(cards))).child(new).when(shelf.held.is_some(), |d| {
            d.child(super::color::follow(cx, Self::drag_thing, Self::drop_held))
        }))
    }

    fn thing_card(&self, shelf: &Shelf, i: usize, thing: &Thing, upright: bool, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let group = SharedString::from(format!("shelf-{i}"));
        let (shown, name) = match thing {
            Thing::Signature(s) => (s.draw(CARD), None),
            Thing::Stamp(s) => (s.draw(CARD, cx), None),
            Thing::Image(r) => (r.small.draw(CARD), Some(r.name.clone())),
        };
        let remove = div().id(("shelf-remove", i)).absolute().top(px(2.0)).right(px(2.0)).size(px(20.0)).flex().items_center().justify_center();
        let remove = remove.rounded(px(5.0)).bg(t.panel).invisible().group_hover(group.clone(), |s| s.visible());
        let remove = remove.child(svg().path("delete").size(px(13.0)).text_color(t.text)).tooltip(tip("Remove".into()));
        let is_image = matches!(thing, Thing::Image(_));
        let remove = remove.on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            if is_image {
                // It only goes from this list, and can be opened again.
                return this.remove_thing(i, cx);
            }
            if let Some(shelf) = &mut this.shelf {
                shelf.removing = Some(i);
            }
            cx.notify();
        }));
        let keep = small_button(("shelf-keep", i), "Keep", t).on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            if let Some(shelf) = &mut this.shelf {
                shelf.removing = None;
            }
            cx.notify();
        }));
        let gone = small_button(("shelf-gone", i), "Remove", t).on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.remove_thing(i, cx);
        }));
        // Over the picture, and not after it.
        let ask = div().absolute().inset_0().bg(t.panel).flex().flex_col().items_center().justify_center().gap_1().text_size(px(12.0));
        let ask = ask.child("Remove it?").child(div().flex().gap_1().child(keep).child(gone));
        let on = shelf.chosen == Some(i);
        let asking = shelf.removing == Some(i);
        let held = shelf.held_off().filter(|h| h.0 == i).map(|h| h.1);
        let off = held.unwrap_or_else(|| shelf.slides.get(i).copied().unwrap_or(0.0));
        let made = card(("shelf-card", i), t)
            .flex_none()
            .w(px(CARD.0))
            .h(px(CARD.1))
            .group(group)
            .map(|d| if on { d.border_2().border_color(t.accent) } else { d.hover(|s| s.border_color(t.accent)) })
            .child(shown)
            .when_some(name, |d, name| d.tooltip(tip(name)))
            .map(|d| if asking { d.child(ask) } else { d.child(remove) })
            .map(|d| if upright { d.top(px(off)) } else { d.left(px(off)) })
            .when(held.is_some(), |d| d.shadow_lg().cursor(CursorStyle::ClosedHand))
            // Images are in the order in which they were used.
            .when(!is_image && !asking, |d| {
                d.on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let from = this.along_shelf(e.position, cx);
                    if let Some(shelf) = &mut this.shelf {
                        shelf.dragged = false;
                        shelf.held = Some(Held { at: i, from, now: from, moved: false, changed: false });
                        cx.notify();
                    }
                }))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(shelf) = this.shelf.as_ref().filter(|s| s.removing.is_none() && !s.dragged) else { return };
                match shelf.things.get(i) {
                    Some(Thing::Image(Recent { picture: None, path: Some(path), .. })) => this.read_image(path.clone(), cx),
                    _ => this.choose_thing(if shelf.chosen == Some(i) { None } else { Some(i) }, cx),
                }
            }));
        // Above those that it passes.
        if held.is_some() { deferred(made).with_priority(1).into_any_element() } else { made.into_any_element() }
    }
}

/// An image with a small picture of it, if it is still there.
fn recent(path: PathBuf) -> Option<Recent> {
    let small = as_png(&platform::read_plain(&path)?, SMALL)?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    Some(Recent { name, path: Some(path), small: Signature::picture(small), picture: None })
}

fn with_image<R>(image: &Recent, middle: Spot, fit: f32, f: impl FnOnce(New) -> R) -> Option<R> {
    let picture = image.picture.as_ref()?;
    Some(f(New::Picture { shape: around(picture, middle, 0.75 * fit), picture }))
}

/// Where a picture is if it has this scale.
pub(super) fn around(picture: &Picture, (x, y): Spot, scale: f32) -> pdfrond::Shape {
    let (w, h) = (picture.width as f32 * scale / 2.0, picture.height as f32 * scale / 2.0);
    pdfrond::Shape::new([x - w, y - h, x + w, y + h])
}

#[cfg(test)]
mod tests {
    use super::{Held, Shelf, Signature, Stock, Thing};

    #[test]
    fn cards_make_way() {
        let thing = |n: usize| Thing::Signature(Signature::Drawn(vec![vec![(n as f32, 0.0)]]));
        let which = |s: &Shelf| -> Vec<usize> {
            s.things.iter().map(|t| if let Thing::Signature(Signature::Drawn(d)) = t { d[0][0].0 as usize } else { 9 }).collect()
        };
        let held = Some(Held { at: 0, from: 50.0, now: 50.0, moved: false, changed: false });
        let things = (0..3).map(thing).collect();
        let mut shelf = Shelf { stock: Stock::Signature, things, chosen: Some(0), last: 0, removing: None, ghost: None, held, slides: vec![], longer: 0.0, slid: None, dragged: false };
        shelf.drag_to(52.0, 100.0);
        assert!(shelf.held_off().is_none() && which(&shelf) == [0, 1, 2]);
        // Past the middle of the way to the next one, which goes where this was.
        shelf.drag_to(110.0, 100.0);
        assert_eq!((which(&shelf), shelf.chosen, shelf.held_off()), (vec![1, 0, 2], Some(1), Some((1, -40.0))));
        assert_eq!(shelf.last, 1);
        assert_eq!(shelf.slides, [100.0, 0.0, 0.0]);
        // Further than the end it does not go, and back again it passes both.
        shelf.drag_to(900.0, 100.0);
        assert_eq!((which(&shelf), shelf.held_off()), (vec![1, 2, 0], Some((2, 0.0))));
        shelf.drag_to(50.0, 100.0);
        assert_eq!((which(&shelf), shelf.chosen, shelf.held_off()), (vec![0, 1, 2], Some(0), Some((0, 0.0))));
    }
}
