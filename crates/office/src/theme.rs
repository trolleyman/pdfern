//! The colours and fonts of a theme, and colours as drawings write them. Word and PowerPoint share these.
use crate::package::{Package, Xml, parse};
use roxmltree::Node;
use std::collections::HashMap;

pub type Rgb = [u8; 3];

#[derive(Clone, Default)]
pub struct Theme {
    /// By name, such as `dk1` and `accent2`.
    pub colors: HashMap<String, Rgb>,
    /// For headings, and for all other text.
    pub major: String,
    pub minor: String,
}

pub fn hex(text: &str) -> Option<Rgb> {
    let v = u32::from_str_radix(text.trim_start_matches('#').get(..6)?, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

impl Theme {
    pub fn read(package: &Package, part: &str) -> Theme {
        let mut theme = Theme::default();
        let Some(text) = package.text(part) else { return theme };
        let Ok(xml) = parse(&text) else { return theme };
        let Some(elements) = xml.root_element().child("themeElements") else { return theme };
        for entry in elements.child("clrScheme").iter().flat_map(|s| s.children()).filter(|n| n.is_element()) {
            let color = entry.children().find_map(|c| hex(if c.is("sysClr") { c.attr("lastClr")? } else { c.attr("val")? }));
            theme.colors.extend(color.map(|c| (entry.tag_name().name().to_string(), c)));
        }
        let font = |which| elements.child("fontScheme")?.child(which)?.child("latin")?.attr("typeface");
        theme.major = font("majorFont").unwrap_or_default().into();
        theme.minor = font("minorFont").unwrap_or_default().into();
        theme
    }

    /// The font for a name such as `+mn-lt`, which stands for one of the theme's.
    pub fn font<'a>(&'a self, name: &'a str) -> &'a str {
        match name {
            _ if name.starts_with("+mj") => &self.major,
            _ if name.starts_with("+mn") => &self.minor,
            _ => name,
        }
    }

    /// The colour in an element such as `solidFill`, with how opaque it is. `map` gives the theme's name for names like `tx1` and
    /// `bg1`, which a slide master can change, and `placeholder` is what `phClr` stands for.
    pub fn color(&self, parent: Node, map: &dyn Fn(&str) -> String, placeholder: Option<Rgb>) -> Option<(Rgb, f32)> {
        let node = parent.children().find(|n| n.is_element() && n.tag_name().name().ends_with("Clr"))?;
        let part = |name: &str| (node.num(name).unwrap_or(0.0) / 100_000.0 * 255.0).round() as u8;
        let mut color = match node.tag_name().name() {
            "srgbClr" => hex(node.attr("val")?)?,
            "sysClr" => node.attr("lastClr").and_then(hex).unwrap_or(if node.attr("val") == Some("window") { [255; 3] } else { [0; 3] }),
            "schemeClr" if node.attr("val") == Some("phClr") => placeholder?,
            "schemeClr" => *self.colors.get(&map(node.attr("val")?))?,
            "scrgbClr" => [part("r"), part("g"), part("b")],
            "prstClr" => preset(node.attr("val")?),
            "hslClr" => from_hsl([node.num("hue")? / 21_600_000.0, node.num("sat")? / 100_000.0, node.num("lum")? / 100_000.0]),
            _ => return None,
        };
        let mut alpha = 1.0;
        for change in node.children().filter(|n| n.is_element()) {
            let v = change.num("val").unwrap_or(100_000.0) / 100_000.0;
            let [h, s, l] = to_hsl(color);
            let mix = |to: f32| color.map(|c| (c as f32 * v + to * (1.0 - v)).round() as u8);
            match change.tag_name().name() {
                "alpha" => alpha = v.clamp(0.0, 1.0),
                "lumMod" => color = from_hsl([h, s, l * v]),
                "lumOff" => color = from_hsl([h, s, l + v]),
                "satMod" => color = from_hsl([h, s * v, l]),
                "shade" => color = mix(0.0),
                "tint" => color = mix(255.0),
                _ => {}
            }
        }
        Some((color, alpha))
    }
}

fn preset(name: &str) -> Rgb {
    match name {
        "white" => [255; 3],
        "red" => [255, 0, 0],
        "green" => [0, 128, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "orange" => [255, 165, 0],
        "purple" => [128, 0, 128],
        "gray" | "grey" => [128; 3],
        _ => [0; 3],
    }
}

fn to_hsl(c: Rgb) -> [f32; 3] {
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((most + least) / 2.0, most - least);
    if d == 0.0 {
        return [0.0, 0.0, l];
    }
    let h = if most == r { ((g - b) / d).rem_euclid(6.0) } else if most == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    [h / 6.0, d / (1.0 - (2.0 * l - 1.0).abs()), l]
}

fn from_hsl([h, s, l]: [f32; 3]) -> Rgb {
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let part = |n: f32| {
        let k = (n + h * 12.0).rem_euclid(12.0);
        l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [part(0.0), part(8.0), part(4.0)].map(|v| (v * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_change() {
        for c in [[255, 0, 0], [18, 52, 86], [200, 200, 200], [0, 0, 0]] {
            assert_eq!(from_hsl(to_hsl(c)), c);
        }
        let theme = Theme { colors: [("accent1".to_string(), [68, 114, 196])].into(), ..Default::default() };
        let read = |text: &str| theme.color(parse(text).unwrap().root_element(), &|n| n.into(), None);
        assert_eq!(read(r#"<f><srgbClr val="00FF7f"><alpha val="50000"/></srgbClr></f>"#), Some(([0, 255, 127], 0.5)));
        // As PowerPoint shows "Accent 1, Darker 25%".
        let ([r, g, b], _) = read(r#"<f><schemeClr val="accent1"><lumMod val="75000"/></schemeClr></f>"#).unwrap();
        assert!(r.abs_diff(47) < 3 && g.abs_diff(84) < 3 && b.abs_diff(150) < 3, "{r} {g} {b}");
    }
}
