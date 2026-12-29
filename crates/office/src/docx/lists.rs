//! Numbered lists and those with bullets: the levels, and how far each list has counted.
use super::styles::{Colors, ParaProps, RunProps};
use crate::numbering::Numeral;
use crate::package::{Package, Xml, parse};
use crate::text::Align;
use roxmltree::Node;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct Level {
    start: i32,
    numeral: Numeral,
    bullet: bool,
    /// Such as `%1.%2`.
    text: String,
    /// What is between the number and the text.
    pub gap: &'static str,
    pub align: Align,
    pub para: ParaProps,
    pub run: RunProps,
    /// Starts again after this level or one above it. 0 never does.
    restart: usize,
    /// Shows the numbers of all levels as decimals.
    legal: bool,
    /// The paragraph style that stands for this level.
    style: Option<String>,
}

impl Level {
    fn read(node: Node, index: usize, colors: &Colors) -> Level {
        let kind = node.val("numFmt").unwrap_or("decimal");
        let picture = node.child("lvlPicBulletId").is_some();
        let text = if picture { "\u{2022}" } else { node.val("lvlText").unwrap_or_default() };
        let mut run = RunProps::read(node.child("rPr"), colors);
        if picture {
            run.font = Some("Arial".into());
        }
        Level {
            start: node.child("start").and_then(|n| n.num("val")).unwrap_or(0.0) as i32,
            numeral: Numeral::word(kind),
            bullet: kind == "bullet",
            text: text.chars().take(200).collect(),
            gap: match node.val("suff") {
                Some("nothing") => "",
                Some("space") => " ",
                _ => "\t",
            },
            align: match node.val("lvlJc") {
                Some("center") => Align::Center,
                Some("right" | "end") => Align::Right,
                _ => Align::Left,
            },
            para: ParaProps::read(node.child("pPr"), colors),
            run,
            restart: node.child("lvlRestart").and_then(|n| n.num("val")).map_or(index, |v| (v.max(0.0) as usize).min(index)),
            legal: node.flag("isLgl") == Some(true),
            style: node.val("pStyle").map(str::to_string),
        }
    }
}

#[derive(Default)]
struct Num {
    base: String,
    /// Another start for a level, and another level altogether.
    changes: HashMap<usize, (Option<i32>, Option<Level>)>,
}

type Levels = Vec<Option<Level>>;

#[derive(Default)]
pub struct Lists {
    bases: HashMap<String, Levels>,
    nums: HashMap<String, Num>,
    count: Count,
}

/// How far the lists have counted. Lists with the same base count together.
#[derive(Clone, Default)]
pub struct Count {
    at: HashMap<String, [Option<i32>; 9]>,
    started: HashSet<String>,
}

impl Lists {
    /// `of_style` gives the list that a list style has.
    pub fn read(package: &Package, part: &str, colors: &Colors, of_style: &dyn Fn(&str) -> Option<String>) -> Lists {
        let mut lists = Lists::default();
        let Some(text) = package.text(part) else { return lists };
        let Ok(xml) = parse(&text) else { return lists };
        let index = |n: Node| n.num("ilvl").filter(|v| (0.0..9.0).contains(v)).map(|v| v as usize);
        let mut links = vec![];
        for node in xml.root_element().all("abstractNum") {
            let Some(id) = node.attr("abstractNumId") else { continue };
            let mut levels: Levels = vec![None; 9];
            for level in node.all("lvl") {
                if let Some(i) = index(level) {
                    levels[i] = Some(Level::read(level, i, colors));
                }
            }
            links.extend(node.val("numStyleLink").map(|style| (id.to_string(), style.to_string())));
            lists.bases.insert(id.into(), levels);
        }
        for node in xml.root_element().all("num") {
            let (Some(id), Some(base)) = (node.attr("numId"), node.val("abstractNumId")) else { continue };
            let change = |n: Node| {
                let i = index(n)?;
                let start = n.child("startOverride").and_then(|s| s.num("val")).map(|v| v as i32);
                Some((i, (start, n.child("lvl").map(|l| Level::read(l, i, colors)))))
            };
            lists.nums.insert(id.into(), Num { base: base.into(), changes: node.all("lvlOverride").filter_map(change).collect() });
        }
        // Some only name a style, whose list has the levels.
        for (id, style) in links {
            let levels = of_style(&style).and_then(|num| lists.bases.get(&lists.nums.get(&num)?.base)).cloned();
            if let Some(levels) = levels {
                lists.bases.insert(id, levels);
            }
        }
        lists
    }

    fn at<'l>(&'l self, num: &'l Num, index: usize) -> Option<&'l Level> {
        let changed = num.changes.get(&index).and_then(|c| c.1.as_ref());
        changed.or_else(|| self.bases.get(&num.base)?.get(index)?.as_ref())
    }

    /// Which level a paragraph has. If it does not say so, its style may stand for one.
    fn index(&self, num: &Num, level: Option<usize>, style: Option<&str>) -> usize {
        let of_style = || (0..9).find(|i| style.is_some() && self.at(num, *i).is_some_and(|l| l.style.as_deref() == style));
        level.or_else(of_style).unwrap_or(0).min(8)
    }

    pub fn level(&self, num: &str, level: Option<usize>, style: Option<&str>) -> Option<&Level> {
        let num = self.nums.get(num)?;
        self.at(num, self.index(num, level, style))
    }

    /// Counts one further, and gives the level and the number as text.
    pub fn next(&mut self, id: &str, level: Option<usize>, style: Option<&str>) -> Option<(Level, String)> {
        let num = self.nums.get(id)?;
        let index = self.index(num, level, style);
        let level = self.at(num, index)?.clone();
        let mut at = self.count.at.get(&num.base).copied().unwrap_or_default();
        if self.count.started.insert(id.into()) {
            for (i, (start, _)) in &num.changes {
                if start.is_some() {
                    at[*i] = None;
                }
            }
        }
        let start = |i: usize| num.changes.get(&i).and_then(|c| c.0).or_else(|| self.at(num, i).map(|l| l.start)).unwrap_or(1);
        at[index] = Some(at[index].map_or(start(index), |n| n.saturating_add(1)));
        for i in 0..index {
            at[i] = at[i].or(Some(start(i)));
        }
        for (i, n) in at.iter_mut().enumerate().skip(index + 1) {
            if self.at(num, i).is_none_or(|l| l.restart > index) {
                *n = None;
            }
        }
        let mut text = String::new();
        if level.bullet {
            text = level.text.clone();
        } else {
            let mut signs = level.text.chars().peekable();
            while let Some(c) = signs.next() {
                match signs.peek().and_then(|d| d.to_digit(10)) {
                    Some(d @ 1..=9) if c == '%' => {
                        signs.next();
                        let i = d as usize - 1;
                        let numeral = self.at(num, i).map_or(Numeral::Decimal, |l| l.numeral);
                        let numeral = if level.legal && numeral != Numeral::Nothing { Numeral::Decimal } else { numeral };
                        text += &numeral.write(at[i].unwrap_or_else(|| start(i)));
                    }
                    _ => text.push(c),
                }
            }
        }
        self.count.at.insert(num.base.clone(), at);
        Some((level, text))
    }

    /// For going over something twice, such as to measure it first.
    pub fn count(&self) -> Count {
        self.count.clone()
    }

    pub fn set_count(&mut self, count: Count) {
        self.count = count;
    }
}
