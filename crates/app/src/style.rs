//! Colours, icons and the small controls shared by the whole app.
use crate::field::Field;
use gpui::{prelude::FluentBuilder, *};
use std::borrow::Cow;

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
}

impl Theme {
    pub fn of(window: &Window) -> Theme {
        let c = |v: u32| Hsla::from(rgb(v));
        match window.appearance() {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Theme {
                panel: c(0x2b2c2b),
                desk: c(0x1d1e1d),
                line: c(0x3d3f3d),
                text: c(0xe8e9e7),
                faint: c(0xa3a6a2),
                hover: c(0x3a3c3a),
                pressed: c(0x474a47),
                field: c(0x1f201f),
                accent: c(0x5fa37c),
            },
            _ => Theme {
                panel: c(0xf7f7f5),
                desk: c(0xdfe0dd),
                line: c(0xcfd0cc),
                text: c(0x252725),
                faint: c(0x686b67),
                hover: c(0xe7e8e4),
                pressed: c(0xd9dad5),
                field: c(0xffffff),
                accent: c(0x2f7350),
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
icons!["sidebar", "open", "search", "print", "plus", "minus", "up", "down", "close", "width"];

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(window);
        div().pt_1().child(
            div()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(t.panel)
                .border_1()
                .border_color(t.line)
                .shadow_md()
                .text_size(px(12.0))
                .text_color(t.text)
                .child(self.0.clone()),
        )
    }
}

/// A square button with an icon, and its name in a tooltip.
pub fn icon_button(name: &'static str, tip: &'static str, active: bool, t: Theme) -> Stateful<Div> {
    div()
        .id(tip)
        .flex_none()
        .size(px(30.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .when(active, |d| d.bg(t.pressed))
        .hover(|s| s.bg(t.hover))
        .active(|s| s.bg(t.pressed))
        .tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into())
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

/// A text field with a border around it.
pub fn boxed(field: &Entity<Field>, t: Theme) -> Div {
    div().px_2().py(px(3.0)).rounded(px(5.0)).bg(t.field).border_1().border_color(t.line).child(field.clone())
}

/// A key binding where `secondary-` is Command on a Mac and Ctrl elsewhere, also on the web.
pub fn bind(keys: &str, action: Box<dyn Action>, context: Option<&str>, cx: &App) -> KeyBinding {
    let context = context.map(|c| KeyBindingContextPredicate::parse(c).expect("valid context").into());
    KeyBinding::load(keys, action, context, false, None, cx).expect("valid keys")
}
