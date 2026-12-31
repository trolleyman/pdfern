//! The menu that opens with the right mouse button on a bookmark or a link.
use super::*;

/// What a menu is for.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Subject {
    /// With its id.
    Bookmark(u32),
    /// With its page and id, and whether it leads to an address.
    Link(usize, usize, bool),
    /// By its place in the list.
    Attachment(usize),
}

/// An open menu, at this window position.
pub(super) struct Popup {
    pub(super) at: Point<Pixels>,
    pub(super) subject: Subject,
}

type Action = Box<dyn Fn(&mut Viewer, &mut Window, &mut Context<Viewer>)>;

const WIDTH: f32 = 240.0;
const ROW: f32 = 28.0;
/// The height of the line between groups, with its margins.
const LINE: f32 = 9.0;

impl Viewer {
    pub(super) fn open_popup(&mut self, at: Point<Pixels>, subject: Subject, cx: &mut Context<Self>) {
        self.popup = Some(Popup { at, subject });
        cx.notify();
    }

    /// Whether it was open.
    pub(super) fn close_popup(&mut self) -> bool {
        self.popup.take().is_some()
    }

    pub(super) fn draw_popup(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let popup = self.popup.as_ref()?;
        let row = |icon: &'static str, name: &str, action: Action| {
            let name = SharedString::from(name.to_string());
            div()
                .id(name.clone())
                .px_2()
                .h(px(ROW))
                .flex()
                .items_center()
                .gap_3()
                .rounded(px(5.0))
                .hover(|s| s.bg(t.hover))
                .child(svg().path(icon).size(px(18.0)).flex_none().text_color(t.text))
                .child(name)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_popup();
                    action(this, window, cx);
                    cx.notify();
                }))
        };
        // What removes something comes last, below a line.
        let (rows, last) = match popup.subject {
            Subject::Bookmark(id) => {
                let count = self.chosen_bookmarks().len();
                let mut rows = vec![row("plus", "New bookmark", Box::new(move |this, window, cx| this.new_bookmark(Some(id), window, cx)))];
                if count < 2 {
                    rows.push(row("pen", "Rename", Box::new(move |this, window, cx| this.start_naming(id, window, cx))));
                    rows.push(row("bookmark", "Set destination to current view", Box::new(move |this, _, cx| this.retarget_bookmark(id, cx))));
                }
                let delete = if count < 2 { "Delete".into() } else { format!("Delete {count} bookmarks") };
                (rows, row("delete", &delete, Box::new(move |this, _, cx| this.delete_bookmarks(cx))))
            }
            Subject::Attachment(at) => {
                let open = self.can_open_attachment(at).then(|| row("open", "Open", Box::new(move |this, window, cx| this.open_attachment(at, window, cx))));
                let mut rows: Vec<_> = open.into_iter().collect();
                rows.push(row("save-as", if cfg!(target_family = "wasm") { "Download" } else { "Save as..." }, Box::new(move |this, window, cx| this.save_attachment(at, window, cx))));
                rows.push(row("pen", "Rename", Box::new(move |this, window, cx| this.name_attachment(at, window, cx))));
                (rows, row("delete", "Delete", Box::new(move |this, _, cx| this.delete_attachment(at, cx))))
            }
            Subject::Link(page, id, has_address) => {
                let mut rows = vec![row("link", "Edit link...", Box::new(move |this, window, cx| this.edit_link(page, id, window, cx)))];
                if has_address {
                    rows.push(row("copy", "Copy address", Box::new(move |this, _, cx| this.copy_address(page, id, cx))));
                }
                (rows, row("delete", "Remove link", Box::new(move |this, _, cx| this.remove_link(page, id, cx))))
            }
        };
        let high = (rows.len() + 1) as f32 * ROW + LINE + 12.0;
        let x = (f32::from(popup.at.x) - self.corner.0).min(self.content.0 - WIDTH - 8.0).max(4.0);
        let y = (f32::from(popup.at.y) - self.corner.1).min(self.content.1 - high - 8.0).max(4.0);
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(WIDTH))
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
                    this.close_popup();
                    cx.notify();
                }))
                .children(rows)
                .child(div().h(px(1.0)).mx_2().my(px(4.0)).flex_none().bg(t.line))
                .child(last),
        )
    }
}
