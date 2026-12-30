//! The layers of the document, in the sidebar. Showing and hiding them is about the view and what is printed, not about the file.
use super::comments::small;
use super::*;
use pdfrond_pdf::Layer;

#[derive(Default)]
pub(super) struct Layers {
    pub(super) list: Vec<Layer>,
    /// The version that they are of.
    of: Option<Arc<Document>>,
    scroll: ScrollHandle,
}

const ROW: f32 = 30.0;
/// How much further in each level is.
const STEP: f32 = 16.0;

impl Layers {
    pub(super) fn scroll(&self) -> ScrollHandle {
        self.scroll.clone()
    }

    /// How many there are, without the headings.
    fn count(&self) -> usize {
        self.list.iter().filter(|l| l.id.is_some()).count()
    }
}

impl Viewer {
    /// Looks for layers again if the document is another one now.
    pub(super) fn follow_layers(&mut self) {
        let same = match (&self.layers.of, &self.document) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if same {
            return;
        }
        self.layers.of = self.document.clone();
        self.has_password = self.document.as_ref().is_some_and(|d| d.has_password());
        self.list_layers();
    }

    fn list_layers(&mut self) {
        self.layers.list = self.document.as_ref().map(|d| d.layers()).unwrap_or_default();
    }

    fn toggle_layer(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(layer) = self.layers.list.get(at).filter(|l| !l.locked) else { return };
        let (Some(id), shown) = (layer.id, layer.shown) else { return };
        // What is chosen may be about to go, and what is typed belongs in the document first.
        self.finish_markup(cx);
        let Some(document) = &self.document else { return };
        document.show_layer(id, !shown);
        self.layers_changed(cx);
    }

    fn reset_layers(&mut self, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = &self.document else { return };
        document.reset_layers();
        self.layers_changed(cx);
    }

    /// Draws and reads all pages again. The old pictures stay until there are new ones.
    fn layers_changed(&mut self, cx: &mut Context<Self>) {
        self.list_layers();
        // Work that has started may be with the layers as they were.
        self.generation += 1;
        self.pending.clear();
        self.failed.clear();
        self.drop_float();
        self.forget_kept();
        self.arrange_release();
        self.arrange.forget();
        self.drop_text();
        self.edits += 1;
        let all: Vec<usize> = (0..self.sizes.len()).collect();
        for page in all.iter().copied() {
            self.edited.insert(page, self.edits);
            self.stale_texts.insert(page);
            self.markup.forget(page);
        }
        self.comments_changed(&all, cx);
        self.selection = None;
        self.over_link = None;
        self.pressed_link = None;
        if self.search.open {
            self.start_search(cx);
        }
        cx.notify();
    }

    pub(super) fn draw_layers(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.layers.list.is_empty() {
            return div().p(px(14.0)).text_color(t.faint).child("No layers").into_any_element();
        }
        let row = |(i, layer): (usize, &Layer)| {
            let row = div()
                .id(("layer", i))
                .h(px(ROW))
                .flex_none()
                .pl(px(10.0 + STEP * layer.level.min(8) as f32))
                .pr(px(SCROLLBAR + 2.0))
                .flex()
                .items_center()
                .gap_2();
            let name = div().flex_1().min_w_0().truncate().child(layer.name.clone());
            if layer.id.is_none() {
                return row.text_color(t.faint).child(name);
            }
            let icon = svg().path(if layer.shown { "eye" } else { "eye-off" }).size(px(18.0)).flex_none().text_color(t.faint);
            let hint = if layer.locked { format!("{}\nThe document does not let this one be changed", layer.name) } else { layer.name.clone() };
            row.when(!layer.shown, |d| d.text_color(t.faint))
                .child(icon.when(layer.locked, |d| d.opacity(0.4)))
                .child(name)
                .tooltip(tip(hint))
                .when(!layer.locked, |d| d.hover(|s| s.bg(t.hover)).on_click(cx.listener(move |this, _, _, cx| this.toggle_layer(i, cx))))
        };
        let rows: Vec<_> = self.layers.list.iter().enumerate().map(row).collect();
        div().id("layers").size_full().py(px(4.0)).overflow_y_scroll().track_scroll(&self.layers.scroll).flex().flex_col().children(rows).into_any_element()
    }

    pub(super) fn draw_layer_bar(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let count = self.layers.count();
        let text = if count == 1 { "1 layer".into() } else { format!("{count} layers") };
        let changed = self.document.as_ref().is_some_and(|d| d.has_changed_layers());
        let reset = changed.then(|| small("reset-layers", "undo", "Show them as they were", false, t).on_click(cx.listener(|this, _, _, cx| this.reset_layers(cx))));
        let row = div().flex_none().h(px(30.0)).pl(px(14.0)).pr(px(6.0)).flex().items_center().border_t_1().border_color(t.line);
        row.text_size(px(12.0)).child(div().flex_1().min_w_0().truncate().text_color(t.faint).child(text)).children(reset)
    }
}
