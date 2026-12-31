//! Adding, changing and removing links.
use super::markup::{Spot, Tool, bar};
use super::popup::Subject;
use super::*;
use pdfrond::typed_address;

/// The shortest side of an area in points.
const LEAST: f32 = 2.0;
/// The most pages that the text of one link can be on.
const MOST_PAGES: usize = 2;

#[derive(Clone, Copy)]
enum Action {
    /// Around something, from this point.
    Box(usize, Spot),
    /// Along the text, from this character.
    Text(usize, usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Address,
    Page,
}

/// The panel while it is open.
struct Panel {
    /// The areas on each page.
    areas: Vec<(usize, Vec<[f32; 4]>)>,
    /// The page and id of a link that is there already, and where it leads.
    own: Option<(usize, usize, Target)>,
    kind: Kind,
    address: Entity<Field>,
    page: Entity<Field>,
    problem: Option<SharedString>,
    _subscriptions: [Subscription; 2],
}

#[derive(Default)]
pub(super) struct Linking {
    action: Option<Action>,
    panel: Option<Panel>,
}

impl Linking {
    pub(super) fn is_open(&self) -> bool {
        self.panel.is_some()
    }
}

fn holds(r: [f32; 4], (x, y): Spot) -> bool {
    (r[0]..=r[2]).contains(&x) && (r[1]..=r[3]).contains(&y)
}

impl Viewer {
    pub(super) fn is_linking(&self) -> bool {
        self.markup.tool() == Some(Tool::Link)
    }

    /// The link on a page at a point in the version that shows now. What is known from drawing can still be of the last one.
    pub(super) fn link_there(&self, page: usize, at: Spot) -> Option<Link> {
        self.document.as_ref()?.links(page).into_iter().rev().find(|l| holds(l.rect, at))
    }

    /// Asks where the selected text should lead. Without any, an area can be dragged out first.
    pub(super) fn add_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, to)) = self.selected() else { return self.pick(Some(Tool::Link), cx) };
        if to.0 - from.0 >= MOST_PAGES {
            return self.say("Select text on fewer pages for a link.", cx);
        }
        let Some(document) = self.document.clone() else { return };
        let mut areas = vec![];
        for page in from.0..=to.0 {
            let text = self.texts.get(&page).cloned().unwrap_or_else(|| document.page_text(page).into());
            let rects = text.rects(self.selected_on(page, text.len()));
            // Text that has a link already can not get another one on top of it.
            let middle = |r: &[f32; 4]| ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
            if let Some(link) = rects.iter().find_map(|r| self.link_there(page, middle(r))) {
                return self.edit_link(page, link.id, window, cx);
            }
            if !rects.is_empty() {
                areas.push((page, rects));
            }
        }
        let typed = self.selected_line().and_then(|l| typed_address(&l).map(|_| l));
        self.finish_markup(cx);
        self.open_linking(areas, None, typed.unwrap_or_default(), window, cx);
    }

    pub(super) fn edit_link(&mut self, page: usize, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        match document.whole_link(page, id) {
            Ok((target, areas)) => self.open_linking(vec![(page, areas)], Some((page, id, target)), String::new(), window, cx),
            Err(e) => self.say(format!("Could not edit the link: {}", e.0), cx),
        }
    }

    pub(super) fn copy_address(&mut self, page: usize, id: usize, cx: &mut Context<Self>) {
        let link = self.document.as_ref().and_then(|d| d.links(page).into_iter().find(|l| l.id == id));
        if let Some(Link { target: Target::Address(address), .. }) = link {
            // For mail, it is what people write.
            let mail = address.get(..7).filter(|s| s.eq_ignore_ascii_case("mailto:")).map(|_| &address[7..]);
            cx.write_to_clipboard(ClipboardItem::new_string(mail.unwrap_or(&address).to_string()));
        }
    }

    pub(super) fn remove_link(&mut self, page: usize, id: usize, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        self.change_links(document.remove_link(page, id), cx);
    }

    fn change_links(&mut self, new: Result<Document, pdfrond::Error>, cx: &mut Context<Self>) {
        match new {
            Ok(new) => self.edit(new, "remove link", cx),
            Err(e) => self.say(format!("Could not change the link: {}", e.0), cx),
        }
    }

    // The mouse

    /// The right button on a page. On a link, it opens the menu.
    pub(super) fn right_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.spelling_down(e, window, cx);
        let other_tool = self.markup.tool().is_some() && !self.is_linking();
        if self.document.is_none() || self.mouse_in_text().is_some() || self.beside.is_some() || other_tool {
            return;
        }
        let (page, x, y) = self.point_on_page(e.position);
        if let Some(link) = self.link_there(page, (x, y)) {
            window.prevent_default();
            self.focus.focus(window, cx);
            self.finish_markup(cx);
            self.over_link = None;
            self.open_popup(e.position, Subject::Link(page, link.id, matches!(link.target, Target::Address(_))), cx);
        }
    }

    pub(super) fn link_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.message = None;
        let (page, x, y) = self.point_on_page(e.position);
        if let Some(link) = self.link_there(page, (x, y)) {
            return self.edit_link(page, link.id, window, cx);
        }
        let over = self.texts.get(&page).filter(|text| text.is_over(x, y));
        self.linking.action = Some(match over {
            Some(text) if !e.modifiers.shift => Action::Text(page, text.position(x, y)),
            _ => Action::Box(page, (x, y)),
        });
        self.drag = Some(Drag::Markup);
        cx.notify();
    }

    pub(super) fn link_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (page, areas) = match self.linking.action.take() {
            Some(Action::Box(page, from)) => (page, vec![self.dragged_rect(page, from, false)]),
            Some(Action::Text(page, from)) => {
                let range = self.dragged_text(page, from);
                (page, self.texts.get(&page).map(|text| text.rects(range)).unwrap_or_default())
            }
            None => return,
        };
        let areas: Vec<[f32; 4]> = areas.into_iter().filter(|r| r[2] - r[0] >= LEAST && r[3] - r[1] >= LEAST).collect();
        if !areas.is_empty() {
            self.open_linking(vec![(page, areas)], None, String::new(), window, cx);
        }
        cx.notify();
    }

    pub(super) fn link_cursor(&self) -> CursorStyle {
        let (page, x, y) = self.point_on_page(self.mouse);
        match self.links.get(&page) {
            Some(links) if links.iter().any(|l| holds(l.rect, (x, y))) => CursorStyle::PointingHand,
            _ if self.texts.get(&page).is_some_and(|text| text.is_over(x, y)) => self.cursor_of_text(page),
            _ => CursorStyle::Crosshair,
        }
    }

    /// The Escape key. Whether an area was being dragged out.
    pub(super) fn link_release(&mut self, cx: &mut Context<Self>) -> bool {
        let was_busy = self.linking.action.take().is_some();
        if was_busy {
            self.drag = None;
            cx.notify();
        }
        was_busy
    }

    // The panel

    fn open_linking(
        &mut self,
        areas: Vec<(usize, Vec<[f32; 4]>)>,
        own: Option<(usize, usize, Target)>,
        typed: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if areas.is_empty() {
            return;
        }
        let (kind, address, page) = match own.as_ref().map(|o| &o.2) {
            Some(Target::Address(address)) => (Kind::Address, address.clone(), String::new()),
            Some(Target::Page(page, _)) => (Kind::Page, String::new(), (page + 1).to_string()),
            None => (Kind::Address, typed, String::new()),
        };
        let [address, page] = [("https://", address), ("Page number", page)].map(|(name, text)| {
            cx.new(|cx| {
                let mut field = Field::new(name, cx);
                field.set_text(text, cx);
                field
            })
        });
        let subscriptions = [&address, &page].map(|f| cx.subscribe_in(f, window, Self::linking_event));
        self.linking.panel = Some(Panel { areas, own, kind, address, page, problem: None, _subscriptions: subscriptions });
        self.focus_linking(window, cx);
    }

    fn focus_linking(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = &self.linking.panel {
            let field = if panel.kind == Kind::Address { &panel.address } else { &panel.page };
            field.clone().update(cx, |f, cx| f.take_focus(window, cx));
            cx.notify();
        }
    }

    /// Whether the panel was open.
    pub(super) fn close_linking(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.linking.panel.take().is_some();
        if was_open {
            self.focus.focus(window, cx);
            cx.notify();
        }
        was_open
    }

    fn linking_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Changed => {
                if let Some(panel) = &mut self.linking.panel {
                    panel.problem = None;
                }
                cx.notify();
            }
            FieldEvent::Enter { .. } => self.apply_link(window, cx),
            FieldEvent::Escape => {
                self.close_linking(window, cx);
            }
            FieldEvent::Tab { .. } => {}
        }
    }

    /// Where the link should lead, or what is wrong with what was typed.
    fn typed_target(&self, panel: &Panel, cx: &App) -> Result<Target, String> {
        if panel.kind == Kind::Address {
            let address = typed_address(panel.address.read(cx).text());
            return address.map(Target::Address).ok_or("Enter a web or email address.".into());
        }
        let count = self.sizes.len();
        let page = panel.page.read(cx).text().trim().parse::<usize>().ok().filter(|p| (1..=count).contains(p));
        let page = page.ok_or(format!("Enter a page number from 1 to {count}."))? - 1;
        Ok(match &panel.own {
            // The place on it stays.
            Some((_, _, before @ Target::Page(was, _))) if *was == page => before.clone(),
            _ => Target::Page(page, None),
        })
    }

    fn apply_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(panel), Some(document)) = (&self.linking.panel, &self.document) else { return };
        let made = self.typed_target(panel, cx).and_then(|target| {
            let failed = |e: pdfrond::Error| format!("Could not change the link: {}.", e.0);
            match &panel.own {
                Some((_, _, before)) if *before == target => Ok(None),
                Some((page, id, _)) => document.change_link(*page, *id, &target).map(Some).map_err(failed),
                None => {
                    let mut new: Option<Document> = None;
                    for (page, areas) in &panel.areas {
                        new = Some(new.as_ref().unwrap_or(document).add_link(*page, areas, &target).map_err(failed)?);
                    }
                    Ok(new)
                }
            }
        });
        match made {
            Ok(new) => {
                let is_new = self.linking.panel.as_ref().is_some_and(|p| p.own.is_none());
                self.close_linking(window, cx);
                if let Some(new) = new {
                    self.edit(new, if is_new { "add link" } else { "change link" }, cx);
                }
            }
            Err(problem) => {
                if let Some(panel) = &mut self.linking.panel {
                    panel.problem = Some(problem.into());
                }
                cx.notify();
            }
        }
    }

    // What is shown

    /// The areas of a new link, or of the one that is being changed. While the tool is on, all links have a frame.
    pub(super) fn draw_linking(&self, page: usize, t: Theme) -> Vec<AnyElement> {
        let zoom = self.zoom;
        let boxed = |rect: [f32; 4]| {
            let [l, top, r, b] = rect.map(|v| v * zoom);
            let place = div().absolute().left(px(l)).top(px(top)).w(px(r - l)).h(px(b - top));
            place.bg(t.accent.opacity(0.25)).border_1().border_color(t.accent).into_any_element()
        };
        let mut out: Vec<AnyElement> = vec![];
        if self.is_linking() {
            // A click opens the one under the mouse, all parts of which stand out.
            let (on, x, y) = self.point_on_page(self.mouse);
            let free = on == page && self.over_pages && self.drag.is_none();
            let under = if free { self.link_there(page, (x, y)).map(|l| l.id) } else { None };
            out.extend(self.links.get(&page).into_iter().flatten().map(|l| {
                let [left, top, r, b] = l.rect.map(|v| v * zoom);
                let place = div().absolute().left(px(left)).top(px(top)).w(px(r - left)).h(px(b - top)).border_color(t.accent);
                if under == Some(l.id) { place.bg(t.accent.opacity(0.3)).border_2() } else { place.bg(t.accent.opacity(0.1)).border_1() }.into_any_element()
            }));
        }
        match self.linking.action {
            Some(Action::Box(on, from)) if on == page => out.push(boxed(self.dragged_rect(page, from, false))),
            Some(Action::Text(on, from)) if on == page => {
                let rects = self.texts.get(&page).map(|text| text.rects(self.dragged_text(page, from))).unwrap_or_default();
                out.extend(rects.into_iter().map(boxed));
            }
            _ => {}
        }
        let areas = self.linking.panel.iter().flat_map(|p| &p.areas).filter(|a| a.0 == page);
        out.extend(areas.flat_map(|a| a.1.iter().copied()).map(boxed));
        out
    }

    /// Where the link under the mouse leads, or else what to do.
    pub(super) fn link_bar(&self, t: Theme) -> Div {
        let (page, x, y) = self.point_on_page(self.mouse);
        let under = self.links.get(&page).and_then(|links| links.iter().rev().find(|l| holds(l.rect, (x, y))));
        let text = match under.map(|l| &l.target) {
            // A click does not go there.
            Some(Target::Address(address)) => format!("Edit {address}"),
            Some(Target::Page(page, _)) => format!("Edit link to page {}", page + 1),
            None => "Drag over text or an area to add a link, or click one to change it".into(),
        };
        let text = div().px_2().py(px(3.0)).truncate().when(under.is_none(), |d| d.text_color(t.faint)).child(text);
        bar(t).max_w(px((self.view.0 - 16.0).min(560.0))).child(text)
    }

    pub(super) fn linking_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        const KINDS: [(Kind, &str); 2] = [(Kind::Address, "Address"), (Kind::Page, "Page")];
        let panel = self.linking.panel.as_ref()?;
        let this = cx.entity();
        let choose = move |kind, window: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| {
                if let Some(panel) = &mut this.linking.panel {
                    (panel.kind, panel.problem) = (kind, None);
                }
                this.focus_linking(window, cx);
            })
        };
        let own = panel.own.as_ref().map(|o| (o.0, o.1));
        let field = match panel.kind {
            Kind::Address => div().child(boxed(&panel.address, t)),
            Kind::Page => {
                let of = div().text_color(t.faint).child(format!("of {}", self.sizes.len()));
                div().flex().items_center().gap_2().child(boxed(&panel.page, t).w(px(120.0))).child(of)
            }
        };
        let panel = Self::panel(t)
            .w(px(420.0))
            .child(Self::panel_title(if own.is_some() { "Edit link" } else { "Add link" }))
            .child(options(&KINDS, panel.kind, t, choose))
            .child(field)
            .children(panel.problem.clone().map(|p| div().child(p)))
            .child(
                div()
                    .pt_1()
                    .flex()
                    .gap_2()
                    // Where there is no room, they go on below.
                    .flex_wrap()
                    .justify_end()
                    .children(own.map(|(page, id)| {
                        text_button("link-remove", "Remove link", false, t).on_click(cx.listener(move |this, _, window, cx| {
                            this.close_linking(window, cx);
                            this.remove_link(page, id, cx);
                        }))
                    }))
                    .child(div().flex_1())
                    .child(text_button("link-cancel", "Cancel", false, t).on_click(cx.listener(|this, _, window, cx| {
                        this.close_linking(window, cx);
                    })))
                    .child(
                        text_button("link-apply", if own.is_some() { "Change" } else { "Add" }, true, t)
                            .on_click(cx.listener(|this, _, window, cx| this.apply_link(window, cx))),
                    ),
            );
        Some(Self::over_pages().child(panel))
    }
}
