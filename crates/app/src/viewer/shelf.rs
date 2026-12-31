//! The signatures, stamps and images to choose from, in a row above the tools or in a column beside them. What is chosen follows the mouse,
//! faintly, and a click puts it on the page.
use super::markup::{Spot, Tool, bar};
use super::signature::{Signature, card, small_button};
use super::stamps::{Stamp, as_png};
use super::*;
use pdfrond::{New, Picture, Show};

/// Of a card, in window pixels.
const CARD: Spot = (112.0, 60.0);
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

pub(super) struct Shelf {
    stock: Stock,
    things: Vec<Thing>,
    chosen: Option<usize>,
    /// Which one is asked about before it is removed.
    removing: Option<usize>,
    ghost: Option<Ghost>,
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
        // The only one is what is meant.
        let chosen = (things.len() == 1).then_some(0);
        self.shelf = Some(Shelf { stock, things, chosen, removing: None, ghost: None });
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
        self.choose_thing(Some(at), cx);
        self.keep_things(cx);
    }

    fn choose_thing(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let Some(shelf) = &mut self.shelf else { return };
        (shelf.chosen, shelf.removing) = (at, None);
        self.retired.extend(shelf.ghost.take().map(|g| g.image));
        cx.notify();
    }

    /// Lets go of what follows the mouse. Whether there was something.
    pub(super) fn drop_thing(&mut self, cx: &mut Context<Self>) -> bool {
        // The only one is always chosen, so Escape leaves the tool.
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
        let Some(shelf) = self.shelf.as_mut().filter(|s| at < s.things.len()) else { return };
        shelf.things.remove(at);
        self.choose_thing(None, cx);
        self.keep_things(cx);
        self.leave_empty_shelf(cx);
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
        self.empty_shelf();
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
        let cards: Vec<_> = shelf.things.iter().enumerate().map(|(i, thing)| self.thing_card(shelf, i, thing, t, cx)).collect();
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
        let list = div().id("shelf").flex().gap(px(6.0));
        let list = if upright {
            list.flex_col().max_h(px((self.view.1 - 80.0).max(80.0))).overflow_y_scroll()
        } else {
            list.max_w(px((self.view.0 - 90.0).max(80.0))).overflow_x_scroll()
        };
        let bar = bar(t).gap(px(6.0)).when(upright, |d| d.flex_col());
        Some(bar.when(!shelf.things.is_empty(), |d| d.child(list.children(cards))).child(new))
    }

    fn thing_card(&self, shelf: &Shelf, i: usize, thing: &Thing, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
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
        let ask = div().absolute().size_full().bg(t.panel).flex().flex_col().items_center().justify_center().gap_1().text_size(px(12.0));
        let ask = ask.child("Remove it?").child(div().flex().gap_1().child(keep).child(gone));
        let on = shelf.chosen == Some(i);
        let asking = shelf.removing == Some(i);
        card(("shelf-card", i), t)
            .flex_none()
            .w(px(CARD.0))
            .h(px(CARD.1))
            .group(group)
            .map(|d| if on { d.border_2().border_color(t.accent) } else { d.hover(|s| s.border_color(t.accent)) })
            .child(shown)
            .when_some(name, |d, name| d.tooltip(tip(name)))
            .map(|d| if asking { d.child(ask) } else { d.child(remove) })
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(shelf) = this.shelf.as_ref().filter(|s| s.removing.is_none()) else { return };
                match shelf.things.get(i) {
                    Some(Thing::Image(Recent { picture: None, path: Some(path), .. })) => this.read_image(path.clone(), cx),
                    _ => this.choose_thing(if shelf.chosen == Some(i) { None } else { Some(i) }, cx),
                }
            }))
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
