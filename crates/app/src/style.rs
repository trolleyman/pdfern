//! Colours, icons and the small controls shared by the whole app.
use crate::field::Field;
use crate::settings::{Appearance, Settings};
use gpui::{prelude::FluentBuilder, *};
use std::borrow::Cow;

/// The pointer for a corner that moves between the top left and the bottom right, or else between the other two.
pub fn corner_cursor(from_top_left: bool) -> CursorStyle {
    // GPUI has them the wrong way around in browsers.
    if from_top_left != cfg!(target_family = "wasm") { CursorStyle::ResizeUpLeftDownRight } else { CursorStyle::ResizeUpRightDownLeft }
}

#[derive(Clone, Copy)]
pub struct Theme {
    /// Toolbars and panels.
    pub panel: Hsla,
    /// Behind the pages.
    pub desk: Hsla,
    pub line: Hsla,
    pub text: Hsla,
    pub faint: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub field: Hsla,
    pub accent: Hsla,
    /// What went wrong.
    pub bad: Hsla,
}

impl Theme {
    pub fn of(window: &Window, cx: &App) -> Theme {
        let c = |v: u32| Hsla::from(rgb(v));
        let dark = match Settings::of(cx).appearance {
            Appearance::System => matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
            chosen => chosen == Appearance::Dark,
        };
        match dark {
            true => Theme {
                panel: c(0x2b2c2b),
                desk: c(0x1d1e1d),
                line: c(0x3d3f3d),
                text: c(0xe8e9e7),
                faint: c(0xa3a6a2),
                hover: c(0x3a3c3a),
                pressed: c(0x474a47),
                field: c(0x1f201f),
                accent: c(0x5fa37c),
                bad: c(0xef8a80),
            },
            false => Theme {
                panel: c(0xf7f7f5),
                desk: c(0xdfe0dd),
                line: c(0xcfd0cc),
                text: c(0x252725),
                faint: c(0x686b67),
                hover: c(0xe7e8e4),
                pressed: c(0xd9dad5),
                field: c(0xffffff),
                accent: c(0x2f7350),
                bad: c(0xb3261e),
            },
        }
    }
}

pub struct Assets;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        impl AssetSource for Assets {
            fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
                Ok(match path {
                    $($name => Some(Cow::Borrowed(include_bytes!(concat!("../assets/icons/", $name, ".svg")))),)*
                    _ => None,
                })
            }
            fn list(&self, _: &str) -> Result<Vec<SharedString>> {
                Ok(vec![$($name.into()),*])
            }
        }
    };
}
icons![
    "sidebar", "open", "search", "scan", "corner", "reopen-tab", "open-recent", "print", "plus", "minus", "up", "down", "menu", "certificate", "copy",
    "paste", "select-all", "page", "licence", "source", "page-before", "page-after", "rotate-left", "left", "right", "info", "lock", "compress", "split",
    "attachment", "eye", "eye-off", "replace", "stamp", "eraser", "edit-text", "redact", "close", "width", "minimize", "maximize", "restore", "settings",
    "save", "save-as", "save-clean", "save-word", "download", "pointer", "split-lines", "edit", "join", "unjoin", "undo", "redo", "rotate", "turn",
    "markup", "highlight", "underline", "strike", "comment", "text", "pen", "picture", "sign", "crop", "page-number", "header-footer", "watermark",
    "delete", "layers", "shapes", "select", "box", "oval", "triangle", "line", "arrow", "fit-page", "columns-1", "columns-2", "columns-3", "columns-4",
    "check", "two-windows", "page-add", "page-count", "date", "file-name", "resize", "opacity", "more", "to-top", "to-up", "to-down", "to-bottom",
    "line-solid", "line-dashed", "line-dotted", "end-none", "end-arrow", "end-open", "end-circle", "end-square", "end-bar", "dropper", "form",
    "field-text", "field-tick", "field-list", "field-radio", "key-command", "key-shift", "key-option", "key-control", "key-enter", "key-erase",
    "key-left", "key-right", "bookmark", "link", "send",
];

#[cfg(test)]
pub fn has_icon(name: &str) -> bool {
    Assets.load(name).is_ok_and(|i| i.is_some())
}

pub struct Tip(pub SharedString);

/// The keys at the end of a tip, such as `Save (Ctrl+S)`, and what is before them.
fn split_keys(text: &str) -> (&str, Vec<&str>) {
    const NAMED: [&str; 13] =
        ["Ctrl", "Cmd", "Shift", "Alt", "Option", "Enter", "Escape", "Delete", "Del", "Left", "Right", "Home", "End"];
    let keys = || {
        let (name, keys) = text.strip_suffix(')')?.rsplit_once(" (")?;
        // The key itself can be a plus.
        let mut keys: Vec<&str> = match keys.strip_suffix("++") {
            Some(first) => first.split('+').chain(["+"]).collect(),
            None => keys.split('+').collect(),
        };
        let last = keys.pop()?;
        let is_key = NAMED.contains(&last) || last.chars().count() == 1 || last.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok());
        (is_key && keys.iter().all(|k| NAMED[..5].contains(k))).then(|| (name, keys.into_iter().chain([last]).collect()))
    };
    keys().unwrap_or((text, vec![]))
}

/// What is on a key. Those of a Mac have symbols, which are icons here, as many fonts do not have them.
fn on_key(key: &str, mac: bool, color: Hsla) -> AnyElement {
    let icon = match key {
        _ if !mac => None,
        "Cmd" => Some("key-command"),
        "Shift" => Some("key-shift"),
        "Alt" | "Option" => Some("key-option"),
        "Ctrl" => Some("key-control"),
        "Enter" => Some("key-enter"),
        "Delete" => Some("key-erase"),
        "Left" => Some("key-left"),
        "Right" => Some("key-right"),
        _ => None,
    };
    match icon {
        Some(icon) => svg().path(icon).size(px(13.0)).text_color(color).into_any_element(),
        None => div().child(if mac && key == "Escape" { "esc".to_string() } else { key.to_string() }).into_any_element(),
    }
}

/// The order in which a Mac shows them.
fn in_order(mut keys: Vec<&str>, mac: bool) -> Vec<&str> {
    if mac {
        keys.sort_by_key(|k| ["Ctrl", "Alt", "Option", "Shift", "Cmd"].iter().position(|o| o == k).unwrap_or(9));
    }
    keys
}

/// The keys of a menu entry, such as `Ctrl+S`. On a Mac there is nothing between them.
pub fn keys(text: &str, color: Hsla, cx: &App) -> Div {
    let whole = format!(" ({text})");
    let keys = split_keys(&whole).1;
    if !Modifiers::secondary_key(cx).platform || keys.is_empty() {
        return div().text_color(color).child(text.to_string());
    }
    div().flex().items_center().gap(px(2.0)).text_color(color).children(in_order(keys, true).into_iter().map(|key| on_key(key, true, color)))
}

impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(window, cx);
        let mac = Modifiers::secondary_key(cx).platform;
        let (name, keys) = split_keys(&self.0);
        let keys = in_order(keys, mac);
        let cap = |key: &str| {
            div()
                .min_w(px(18.0))
                .h(px(18.0))
                .px(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .bg(t.hover)
                .border_1()
                // Thicker below, as a key seen from the front.
                .border_b_2()
                .border_color(t.line)
                .text_size(px(11.0))
                .line_height(px(14.0))
                .child(on_key(key, mac, t.text.into()))
        };
        let keys = (!keys.is_empty()).then(|| div().flex().items_center().gap(px(3.0)).children(keys.into_iter().map(cap)));
        div().pt_1().child(
            div()
                .px_2()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .bg(t.panel)
                .border_1()
                .border_color(t.line)
                .shadow_md()
                .text_size(px(12.0))
                .text_color(t.text)
                .child(SharedString::from(name.to_string()))
                .children(keys),
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Normal,
    /// What it shows is open.
    On,
    /// Greyed out. The click handler has to do nothing.
    Disabled,
}

/// Text to show while the mouse rests on something.
pub fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |_, cx| {
        let text = keys_here(&text, Modifiers::secondary_key(cx).platform);
        cx.new(|_| Tip(text.into())).into()
    }
}

/// Text with the keys as they are on a Mac, if this is one. Also on the web.
fn keys_here(text: &str, mac: bool) -> String {
    if !mac {
        return text.into();
    }
    text.replace("Ctrl+", "Cmd+").replace("Cmd+H", "Ctrl+Cmd+H").replace("(Del)", "(Delete)")
}

/// A square button with an icon, and its name in a tooltip.
pub fn icon_button(name: &'static str, tip: &'static str, look: Look, t: Theme) -> Stateful<Div> {
    icon_button_for(name, tip, tip.into(), look, t)
}

/// The same with a name that can change, and so needs an id.
pub fn icon_button_for(name: &'static str, id: &'static str, tip: String, look: Look, t: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(30.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .when(look == Look::On, |d| d.bg(t.pressed))
        .map(|d| match look {
            Look::Disabled => d.opacity(0.4),
            _ => d.hover(|s| s.bg(t.hover)).active(|s| s.bg(t.pressed)),
        })
        // The toolbar can also be the title bar, and must not move the window from here.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // None while what it opened is there, which it would cover.
        .when(!tip.is_empty(), |d| d.tooltip(self::tip(tip)))
        .child(svg().path(name).size(px(20.0)).text_color(t.text))
}

pub fn text_button(id: &'static str, label: &'static str, strong: bool, t: Theme) -> Stateful<Div> {
    let button = div().id(id).flex_none().px_4().py(px(6.0)).rounded(px(6.0)).child(label);
    if strong {
        button.bg(t.accent).text_color(white()).shadow_sm().hover(|s| s.opacity(0.92))
    } else {
        button.bg(t.field).border_1().border_color(t.line).hover(|s| s.bg(t.hover))
    }
}

/// A row of options of which one is chosen.
pub fn options<T: Copy + PartialEq + 'static>(
    all: &'static [(T, &'static str)],
    chosen: T,
    t: Theme,
    choose: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let option = |(value, label): &(T, &'static str)| {
        let (value, choose) = (*value, choose.clone());
        div()
            .id(*label)
            .flex_1()
            .py(px(3.0))
            .text_center()
            .rounded(px(5.0))
            .map(|d| if value == chosen { d.bg(t.pressed) } else { d.text_color(t.faint).hover(|s| s.bg(t.hover)) })
            .child(*label)
            .on_click(move |_, window, cx| choose(value, window, cx))
    };
    div().p(px(2.0)).flex().gap(px(2.0)).rounded(px(7.0)).bg(t.field).border_1().border_color(t.line).children(all.iter().map(option))
}

/// A text field with a border around it.
pub fn boxed(field: &Entity<Field>, t: Theme) -> Div {
    div().px_2().py(px(3.0)).rounded(px(5.0)).bg(t.field).border_1().border_color(t.line).child(field.clone())
}

/// A key binding where `secondary-` is Command on a Mac and Ctrl elsewhere, also on the web.
pub fn bind(keys: &str, action: Box<dyn Action>, context: Option<&str>, cx: &App) -> KeyBinding {
    let context = context.map(|c| KeyBindingContextPredicate::parse(c).expect("valid context").into());
    KeyBinding::load(keys, action, context, false, None, cx).expect("valid keys")
}

#[cfg(test)]
mod tests {
    use super::{keys_here, split_keys};

    #[test]
    fn keys_at_the_end_of_tips() {
        assert_eq!(split_keys("Save as (Ctrl+Shift+S)"), ("Save as", vec!["Ctrl", "Shift", "S"]));
        assert_eq!(split_keys("Zoom out (Ctrl+-)"), ("Zoom out", vec!["Ctrl", "-"]));
        assert_eq!(split_keys("Zoom in (Ctrl++)"), ("Zoom in", vec!["Ctrl", "+"]));
        assert_eq!(split_keys("Sidebar (F4)"), ("Sidebar", vec!["F4"]));
        for other in ["Draw", "/home/a/report (final).pdf", "/home/a/report (copy)", "Notes (Ctrl+Alt)x"] {
            assert_eq!(split_keys(other), (other, vec![]));
        }
    }

    #[test]
    fn keys_of_a_mac() {
        assert_eq!(keys_here("Save as (Ctrl+Shift+S)", true), "Save as (Cmd+Shift+S)");
        assert_eq!(keys_here("Highlight text (Ctrl+H)", true), "Highlight text (Ctrl+Cmd+H)");
        assert_eq!(keys_here("Delete (Del)", true), "Delete (Delete)");
        assert_eq!(keys_here("Save (Ctrl+S)", false), "Save (Ctrl+S)");
    }
}

/// The cursor over text that runs at an angle, in degrees: the one for vertical text if it goes more up or down than sideways. Windows has
/// none of those, and shows the usual one.
pub fn text_cursor(angle: f32) -> gpui::CursorStyle {
    let (up, along) = angle.to_radians().sin_cos();
    if up.abs() > along.abs() + 1e-3 { gpui::CursorStyle::IBeamCursorForVerticalLayout } else { gpui::CursorStyle::IBeam }
}
