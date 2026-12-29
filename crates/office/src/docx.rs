//! Word files.
//!
//! The document is read into pieces, which are lines, rows of tables and the like, and these are then put on pages. Only when all
//! pages are known are they drawn, since headers can say how many there are.
mod draw;
mod lists;
mod pages;
mod pieces;
mod read;
mod styles;
mod tables;
#[cfg(test)]
mod tests;

use crate::drawing::Pictures;
use crate::numbering::Numeral;
use crate::package::{Package, Xml, parse};
use crate::text::Writer;
use crate::theme::Theme;
use crate::{Error, Result};
use lists::Lists;
use pages::{Pager, Section};
use pieces::{Break, Piece, What};
use read::{Element, Flow, Part, Reader, Settings, flatten};
use roxmltree::Document;
use std::collections::HashMap;
use styles::{Colors, Styles, length};

pub fn write(package: &Package, writer: &mut Writer) -> Result<()> {
    let main = package.main().ok_or(Error("the file is damaged".into()))?;
    let relations = package.relations(&main);
    let find = |kind: &str| relations.values().find(|r| r.kind == kind && !r.external).map(|r| r.target.clone());
    let theme = find("theme").map(|p| Theme::read(package, &p)).unwrap_or_default();
    let settings = find("settings").and_then(|p| package.text(&p));
    let settings = settings.as_deref().and_then(|t| parse(t).ok());
    let settings = settings.as_ref().map(|d| d.root_element());
    let map = settings.and_then(|s| s.child("clrSchemeMapping"));
    let map = map.iter().flat_map(|m| m.attributes()).map(|a| (a.name().to_string(), a.value().to_string())).collect();
    let colors = Colors { theme: &theme, map };
    let styles = find("styles").map(|p| Styles::read(package, &p, &colors)).unwrap_or_default();
    let of_style = |id: &str| styles.chain(Some(id)).last().and_then(|s| s.para.list.clone());
    let lists = find("numbering").map(|p| Lists::read(package, &p, &colors, &of_style)).unwrap_or_default();

    // The parts with text. All of them live as long as the reading takes.
    let kinds = ["header", "footer", "footnotes", "endnotes"];
    let mut names: Vec<&String> = relations.values().filter(|r| !r.external && kinds.contains(&r.kind.as_str())).map(|r| &r.target).collect();
    names.push(&main);
    names.sort();
    names.dedup();
    let texts: Vec<(&String, String)> = names.into_iter().filter_map(|n| Some((n, package.text(n)?))).collect();
    let documents: Vec<(&String, Document)> = texts.iter().filter_map(|(n, t)| Some((*n, parse(t).ok()?))).collect();
    let mut parts = HashMap::new();
    for (name, document) in &documents {
        parts.insert(name.to_string(), Part { root: document.root_element(), relations: package.relations(name) });
    }
    let parts = parts;
    let document = parts.get(&main).ok_or(Error("the file is damaged".into()))?;

    let numeral = |name: &str, usual| settings.and_then(|s| s.child(name)?.val("numFmt")).map_or(usual, Numeral::word);
    let version = settings.and_then(|s| s.child("compat")).and_then(|c| c.all("compatSetting").find(|n| n.attr("name") == Some("compatibilityMode"))?.num("val"));
    let settings = Settings {
        even_and_odd: settings.and_then(|s| s.flag("evenAndOddHeaders")) == Some(true),
        default_tab: settings.and_then(|s| length(s.child("defaultTabStop")?, "val")).filter(|v| *v >= 1.0).unwrap_or(36.0),
        loose_breaks: settings.and_then(|s| s.child("compat")?.flag("doNotExpandShiftReturn")) == Some(true),
        version: version.unwrap_or(12.0),
        numerals: [numeral("footnotePr", Numeral::Decimal), numeral("endnotePr", Numeral::LowerRoman)],
    };
    let pictures = Pictures::default();
    let mut reader = Reader::new(writer, package, &colors, &styles, lists, &pictures, settings);
    for (i, kind) in ["footnotes", "endnotes"].iter().enumerate() {
        let part = find(kind).and_then(|p| parts.get(&p));
        reader.note_parts[i] = part;
        // The special ones are the lines above the notes.
        let notes = part.iter().flat_map(|p| p.root.children()).filter(|n| n.is_element() && n.attr("type").is_none_or(|t| t == "normal"));
        reader.notes[i] = notes.filter_map(|n| Some((n.attr("id")?.to_string(), n))).collect();
    }

    let mut blocks = vec![];
    document.root.child("body").into_iter().for_each(|b| flatten(b, 0, &mut blocks));
    let mut pager = Pager::new();
    let sections = split(&blocks);
    let count = sections.len();
    let continues = |i: usize| sections.get(i + 1).and_then(|s: &(Vec<Element>, _)| s.1).is_some_and(|n: Element| n.val("type") == Some("continuous"));
    for (i, (blocks, node)) in sections.iter().enumerate() {
        if pager.is_full() {
            break;
        }
        let section = Section::read(*node, pager.last(), &reader, document, &parts);
        let mut flow = Flow::default();
        let mut column = 0;
        for block in blocks {
            // The columns can differ in width, and then those that breaks lead to are known here.
            let around = section.around(column, document);
            let from = flow.pieces.len();
            reader.blocks(std::slice::from_ref(block), &around, &mut flow);
            column += flow.pieces[from..].iter().filter(|p| p.start == Break::Column).count();
        }
        let around = section.around(0, document);
        pager.begin(section, &mut reader);
        let last = i + 1 == count;
        if last && !reader.ends.is_empty() {
            for (j, (id, number)) in std::mem::take(&mut reader.ends).into_iter().enumerate() {
                let stack = reader.note(1, &id, number, around.sheet, around.width);
                if j == 0 {
                    flow.push(Piece { before: 12.0, height: 8.0, keep: true, what: What::Nothing, ..Default::default() });
                }
                stack.0.into_iter().for_each(|p| flow.push(p));
            }
        }
        pager.fill(flow.pieces, &mut reader, continues(i), last);
    }
    pager.finish_notes(&mut reader);
    pager.draw(&mut reader)
}

/// The blocks of each section, with the element that describes it, which comes at its end.
fn split<'a>(blocks: &[Element<'a>]) -> Vec<(Vec<Element<'a>>, Option<Element<'a>>)> {
    let mut all = vec![];
    let mut here = vec![];
    for block in blocks {
        if block.is("sectPr") {
            all.push((std::mem::take(&mut here), Some(*block)));
            continue;
        }
        here.push(*block);
        if let Some(node) = block.child("pPr").and_then(|p| p.child("sectPr")) {
            all.push((std::mem::take(&mut here), Some(node)));
        }
    }
    if !here.is_empty() || all.is_empty() {
        all.push((here, None));
    }
    all
}
