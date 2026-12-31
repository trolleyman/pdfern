//! A text or picture across pages: what it is, and the parts that only the bar of its tool has.
use super::beside::short;
use super::markup::{List as Opened, Measure, Opens, Tool, across, between, read_picture};
use super::repeated::{Form, entry};
use super::steps::Did;
use super::*;
use pdfrond::{Picture, Stamp, Watermark};

pub(super) struct Mark {
    /// How it was when the tool was chosen, and how it is now.
    was: Watermark,
    pub(super) now: Watermark,
    pub(super) text: Entity<Field>,
    /// The picture, if one was chosen or is there already, also while the text is in use.
    picture: Option<Stamp>,
}

/// What can be undone.
#[derive(Clone)]
pub(super) struct State {
    pub(super) now: Watermark,
    picture: Option<Stamp>,
    text: String,
}

fn same_stamp(a: &Stamp, b: &Stamp) -> bool {
    match (a, b) {
        (Stamp::Text(a), Stamp::Text(b)) => a == b,
        (Stamp::Picture(a), Stamp::Picture(b)) => Arc::ptr_eq(a, b),
        (Stamp::Kept(a, ..), Stamp::Kept(b, ..)) => a == b,
        _ => false,
    }
}

fn same(a: &Watermark, b: &Watermark) -> bool {
    let look = |w: &Watermark| (w.size, w.angle, w.opacity, w.color, w.under);
    // Nothing looks the same in any colour.
    let nothing = |w: &Watermark| matches!(&w.stamp, Stamp::Text(t) if t.trim().is_empty());
    nothing(a) && nothing(b) || look(a) == look(b) && a.pages == b.pages && same_stamp(&a.stamp, &b.stamp)
}

impl Mark {
    pub(super) fn by_picture(&self) -> bool {
        !matches!(self.now.stamp, Stamp::Text(_))
    }

    pub(super) fn is_empty(&self) -> bool {
        matches!(&self.now.stamp, Stamp::Text(t) if t.trim().is_empty())
    }

    pub(super) fn differs(&self) -> bool {
        !same(&self.was, &self.now)
    }

    pub(super) fn state(&self, cx: &App) -> State {
        State { now: self.now.clone(), picture: self.picture.clone(), text: self.text.read(cx).text().into() }
    }

    pub(super) fn go_to(&mut self, state: State, cx: &mut App) {
        (self.now, self.picture) = (state.now, state.picture);
        self.text.update(cx, |f, cx| f.set_text(state.text, cx));
    }

    /// Takes over what was typed.
    pub(super) fn typed(&mut self, cx: &App) -> Did {
        let new = self.text.read(cx).text().to_string();
        let old = std::mem::replace(&mut self.now.stamp, Stamp::Text(new.clone()));
        Did::between(if let Stamp::Text(old) = &old { old } else { "" }, &new, false)
    }
}

impl Viewer {
    pub(super) fn mark_now(&self) -> Option<&Mark> {
        if let Form::Mark(mark) = &self.repeated.as_ref()?.form { Some(mark) } else { None }
    }

    fn mark_mut(&mut self) -> Option<&mut Mark> {
        if let Form::Mark(mark) = &mut self.repeated.as_mut()?.form { Some(mark) } else { None }
    }

    pub(super) fn open_watermark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let options = &self.markup.options;
        let now = document.watermark().unwrap_or(Watermark {
            stamp: Stamp::Text(String::new()),
            size: options.mark_size / 100.0,
            angle: options.mark_angle,
            opacity: options.mark_opacity / 100.0,
            color: self.markup.ink_of(Tool::Watermark).0,
            under: false,
            pages: None,
        });
        let (text, picture) = match &now.stamp {
            Stamp::Text(text) => (text.clone(), None),
            picture => (String::new(), Some(picture.clone())),
        };
        let text = entry("Text, such as DRAFT", text, cx);
        let by_text = picture.is_none();
        self.repeat(Form::Mark(Mark { was: now.clone(), now, text, picture }), Tool::Watermark, window, cx);
        if by_text && self.has_options_beside(cx) {
            // There is no room for the text in the bar itself.
            self.markup.list = Some(Opened::Words);
        }
        if !self.is_small() {
            self.refocus(window, cx);
        }
    }

    /// A version with the watermark as it is now, on all pages or just some of them.
    pub(super) fn with_mark(&self, mark: &Mark, document: &Document, only: Option<&[usize]>) -> Result<Document, SharedString> {
        let new = self.with_facts(|facts| document.with_watermark(Some(&mark.now), facts, only));
        new.map_err(|e| format!("Could not change the pages: {}", e.0).into())
    }

    /// The part of the page that it takes up, its angle or its opacity, as numbers that people use.
    pub(super) fn mark_measure(&self, what: Measure) -> f32 {
        let options = &self.markup.options;
        let now = self.mark_now().map(|m| &m.now);
        match what {
            Measure::Angle => now.map_or(options.mark_angle, |m| m.angle),
            Measure::Opacity => now.map_or(options.mark_opacity, |m| (m.opacity * 100.0).round()),
            _ => now.map_or(options.mark_size, |m| (m.size * 100.0).round()),
        }
    }

    pub(super) fn use_mark_measure(&mut self, what: Measure, to: f32, cx: &mut Context<Self>) {
        let options = &mut self.markup.options;
        *match what {
            Measure::Angle => &mut options.mark_angle,
            Measure::Opacity => &mut options.mark_opacity,
            _ => &mut options.mark_size,
        } = to;
        let Some(mark) = self.mark_mut() else { return };
        match what {
            Measure::Angle => mark.now.angle = to,
            Measure::Opacity => mark.now.opacity = to / 100.0,
            _ => mark.now.size = to / 100.0,
        }
        self.repeated_changed(Did::Look { held: false }, cx);
    }

    fn use_stamp(&mut self, stamp: Stamp, cx: &mut Context<Self>) {
        let Some(mark) = self.mark_mut() else { return };
        if !matches!(stamp, Stamp::Text(_)) {
            mark.picture = Some(stamp.clone());
        }
        mark.now.stamp = stamp;
        self.repeated_changed(Did::Look { held: false }, cx);
    }

    /// Text instead of a picture.
    fn use_words(&mut self, upright: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mark) = self.mark_now() else { return };
        let (by_picture, text) = (mark.by_picture(), mark.text.read(cx).text().to_string());
        self.close_picker(cx);
        if by_picture {
            self.use_stamp(Stamp::Text(text), cx);
        }
        let open = upright && (by_picture || self.markup.list != Some(Opened::Words));
        self.markup.list = open.then_some(Opened::Words);
        self.refocus(window, cx);
        cx.notify();
    }

    /// The picture that was in use before, or else one from a file.
    fn use_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_picker(cx);
        self.markup.list = None;
        let Some(mark) = self.mark_now() else { return };
        match mark.picture.clone().filter(|_| !mark.by_picture()) {
            Some(picture) => self.use_stamp(picture, cx),
            None => self.choose_mark(window, cx),
        }
    }

    fn choose_mark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Pictures, window, cx);
        cx.spawn(async move |this, cx| {
            let chosen = match chosen.await {
                Ok(Some(file)) => file,
                Ok(None) => return,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
            };
            let picture: Result<Picture, String> =
                cx.background_executor().spawn(async move { read_picture(&chosen.data).ok_or(chosen.name) }).await;
            let _ = this.update(cx, |this, cx| match picture {
                Ok(picture) => this.use_stamp(Stamp::Picture(Arc::new(picture)), cx),
                Err(name) => this.say(format!("Can't read {name}"), cx),
            });
        })
        .detach();
    }

    /// The buttons of the bar for what it shows, and for whether that is above or below the page.
    pub(super) fn mark_groups(&self, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(mark) = self.mark_now() else { return vec![] };
        let upright = opens.is_upright();
        let group = || div().flex().when(upright, |d| d.flex_col()).flex_none().items_center().gap(px(2.0));
        let by_picture = mark.by_picture();
        let on = |on: bool| if on { Look::On } else { Look::Normal };
        // Words where there is room for them.
        let kind = |icon: &'static str, name: &'static str, hint: &'static str, is_on: bool| {
            if upright {
                return icon_button_for(icon, name, hint.into(), on(is_on), t);
            }
            let button = div().id(name).h(px(30.0)).px(px(8.0)).flex().items_center().rounded(px(6.0)).tooltip(tip(hint.into())).child(name);
            button.map(|d| if is_on { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) })
        };
        let open = self.markup.list == Some(Opened::Words);
        let words = kind("text", "Text", if open { "" } else { "Text across the page" }, !by_picture);
        let words = words.on_hover(cx.listener(|this, over: &bool, _, _| this.markup.over_list = *over));
        let words = words.on_click(cx.listener(move |this, _, window, cx| this.use_words(upright, window, cx)));
        let list = open.then(|| opens.list(self.list_panel_of(t, cx).w(px(240.0)).p(px(8.0)).child(boxed(&mark.text, t))));
        let words = div().relative().flex_none().child(words).children(list);
        let hint = if by_picture { "Choose another image" } else { "Image across the page" };
        let picture = kind("picture", "Image", hint, by_picture).on_click(cx.listener(|this, _, window, cx| this.use_picture(window, cx)));
        let typed = (!upright && !by_picture).then(|| boxed(&mark.text, t).w(px(210.0)).ml(px(4.0)).cursor(CursorStyle::IBeam));
        let place = |icon: &'static str, name: &'static str, under: bool| {
            icon_button(icon, name, on(mark.now.under == under), t).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(mark) = this.mark_mut() {
                    mark.now.under = under;
                }
                this.repeated_changed(Did::Look { held: false }, cx);
            }))
        };
        let places = group().child(place("to-top", "In front of the page", false)).child(place("to-bottom", "Behind the page", true));
        vec![group().child(words).child(picture).children(typed).into_any_element(), places.into_any_element()]
    }

    /// Its size, angle and opacity, each with what it is.
    pub(super) fn mark_sizes(&mut self, opens: Opens, room: f32, t: Theme, cx: &mut Context<Self>) -> Div {
        let upright = opens.is_upright();
        let all = [(Measure::Share, "resize", "Size"), (Measure::Angle, "turn", "Angle"), (Measure::Opacity, "opacity", "Opacity")];
        let mut out = div().flex().when(upright, |d| d.flex_col()).items_center().gap(px(2.0));
        for (i, (what, icon, name)) in all.into_iter().enumerate() {
            let label = if upright {
                let picture = svg().path(icon).size(px(16.0)).text_color(t.faint);
                div().id(name).h(px(22.0)).flex().items_center().tooltip(tip(name.into())).child(picture).into_any_element()
            } else {
                div().px(px(5.0)).text_color(t.faint).child(name).into_any_element()
            };
            let line = (i > 0).then(|| if upright { across(t) } else { between(t) });
            let control = self.size_control(what, false, (opens, room), t, cx);
            out = out.children(line).child(label).child(control);
        }
        out
    }

}

/// A number of a watermark with its unit.
pub(super) fn with_unit(what: Measure, number: f32) -> String {
    short(number) + if what == Measure::Angle { "\u{B0}" } else { "%" }
}
