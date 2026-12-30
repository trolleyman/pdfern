//! The title, author and so on in the document details, and removing what tells about people.
use super::about::About;
use super::certificate::written_date;
use super::*;
use pdfrond_pdf::Details;

/// The fields while the panel is open.
pub(super) struct Detailing {
    fields: [Entity<Field>; 4],
    _subscriptions: [Subscription; 4],
}

const NAMES: [&str; 4] = ["Title", "Author", "Subject", "Keywords"];

impl Viewer {
    pub(super) fn start_details(&mut self, cx: &mut Context<Self>, window: &mut Window) {
        let Some(document) = &self.document else { return };
        let Details { title, author, subject, keywords } = document.details();
        let fields = [title, author, subject, keywords].map(|text| {
            cx.new(|cx| {
                let mut field = Field::new("None", cx);
                field.set_text(text, cx);
                field
            })
        });
        let subscriptions = std::array::from_fn(|i| cx.subscribe_in(&fields[i], window, Self::details_event));
        self.detailing = Some(Detailing { fields, _subscriptions: subscriptions });
    }

    fn details_event(&mut self, from: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.detailing else { return };
        match event {
            FieldEvent::Changed => cx.notify(),
            FieldEvent::Enter { .. } => self.show_about(None, window, cx),
            FieldEvent::Escape => {
                self.detailing = None;
                self.show_about(None, window, cx);
            }
            FieldEvent::Tab { back } => {
                let at = panel.fields.iter().position(|f| f == from).unwrap_or(0);
                let next = panel.fields[(at + if *back { 3 } else { 1 }) % 4].clone();
                next.update(cx, |f, cx| f.take_focus(window, cx));
            }
        }
    }

    /// What was typed, if it is something else than before.
    pub(super) fn typed_details(&self, cx: &App) -> Option<Details> {
        let [title, author, subject, keywords] = self.detailing.as_ref()?.fields.each_ref().map(|f| f.read(cx).text().trim().to_string());
        let typed = Details { title, author, subject, keywords };
        (self.document.as_ref()?.details() != typed).then_some(typed)
    }

    /// Puts what was typed in the document.
    pub(super) fn keep_details(&mut self, cx: &mut Context<Self>) {
        if let (Some(typed), Some(document)) = (self.typed_details(cx), self.document.clone()) {
            match document.with_details(&typed) {
                Ok(new) => {
                    self.edit(new, "change details", cx);
                }
                Err(e) => self.say(format!("Could not change the details: {}", e.0), cx),
            }
        }
    }

    fn remove_personal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_about(None, window, cx);
        let Some(document) = self.document.clone() else { return };
        let old = document.clone();
        let work = cx.background_executor().spawn(async move { document.without_personal() });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            let _ = this.update(cx, |this, cx| {
                if !this.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, &old)) {
                    return this.say("The document has changed. Remove personal information again.", cx);
                }
                match done {
                    Ok(Some(new)) => {
                        this.edit(new, "remove personal information", cx);
                        this.say("Removed the author, dates, names on comments and photo metadata. It becomes permanent when you save.", cx);
                    }
                    Ok(None) => this.say("There is no personal information in the document properties, comments or photos.", cx),
                    Err(e) => this.say(format!("Nothing was removed: {}", e.0), cx),
                }
            });
        })
        .detach();
    }

    /// The fields, and below them what can not be changed.
    pub(super) fn draw_details(&self, label: impl Fn(&'static str) -> Div, t: Theme) -> Option<Div> {
        let fields = &self.detailing.as_ref()?.fields;
        let rows = NAMES.into_iter().zip(fields).map(|(name, field)| div().flex().items_center().gap_3().child(label(name)).child(boxed(field, t).flex_1().min_w_0()));
        Some(div().flex().flex_col().gap_1().children(rows))
    }

    /// When and with what the file was made.
    pub(super) fn origin_facts(&self) -> [(&'static str, Option<SharedString>); 4] {
        let origin = self.document.as_ref().map(|d| d.origin()).unwrap_or_default();
        let date = |d: Option<String>| d.and_then(|d| written_date(&d)).map(SharedString::from);
        // Often there is only one program.
        let producer = origin.producer.filter(|p| Some(p) != origin.application.as_ref());
        [
            ("Created", date(origin.created)),
            ("Modified", date(origin.modified)),
            ("Application", origin.application.map(SharedString::from)),
            ("PDF producer", producer.map(SharedString::from)),
        ]
    }

    pub(super) fn personal_button(&self, t: Theme, cx: &Context<Self>) -> Stateful<Div> {
        text_button("personal", "Remove personal information", false, t).on_click(cx.listener(|this, _, window, cx| this.remove_personal(window, cx)))
    }

    /// Whether the fields are open for the document details.
    pub(super) fn end_details(&mut self, to: Option<About>, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_details(cx);
        self.detailing = None;
        if to == Some(About::Document) {
            self.start_details(cx, window);
        }
    }
}
