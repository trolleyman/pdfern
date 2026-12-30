//! Notes at the foot of a page, which go to where their number is in the text.
use super::{Block, Inline, Kind, Layout, Note, Paragraph};

/// The raised number or sign that a note starts with.
fn label(p: &Paragraph) -> Option<String> {
    let Some(Inline::Text(text, style)) = p.content.first() else { return None };
    let text = text.trim();
    let sound = style.raised > 0 && !text.is_empty() && text.chars().count() <= 4 && p.content.len() > 1;
    (sound && p.kind == Kind::Text && p.list.is_none()).then(|| text.to_string())
}

pub(crate) fn notes(out: &mut Layout, heights: &[f32]) {
    let size = out.body.map_or(10.0, |b| b.size as f32 / 2.0);
    let low = |p: &Paragraph| heights.get(p.origin.page).is_some_and(|h| p.origin.rect[1] > 0.5 * h);
    // Each note with the paragraphs that go on with it.
    let mut found: Vec<(String, usize, std::ops::Range<usize>)> = vec![];
    for (s, section) in out.sections.iter().enumerate() {
        let mut open: Option<(usize, f32)> = None;
        for (i, block) in section.blocks.iter().enumerate() {
            let Block::Paragraph(p) = block else {
                open = None;
                continue;
            };
            if let Some(label) = label(p).filter(|_| p.origin.size < 1.02 * size && low(p) && p.origin.rect[3] > 0.0) {
                found.push((label, s, i..i + 1));
                open = Some((p.origin.page, p.origin.size));
            } else if open.is_some_and(|(page, high)| page == p.origin.page && (high - p.origin.size).abs() < 0.3 && high < 0.93 * size)
                && let Some(last) = found.last_mut()
            {
                last.2.end = i + 1;
            } else {
                open = None;
            }
        }
    }
    let mut gone: Vec<(usize, std::ops::Range<usize>)> = vec![];
    // Where each one is mentioned: section, block and place in the paragraph.
    let mut places: Vec<(usize, usize, usize, usize)> = vec![];
    for (n, (label, s, range)) in found.iter().enumerate() {
        let Block::Paragraph(note) = &out.sections[*s].blocks[range.start] else { continue };
        let page = note.origin.page;
        let mention = |p: &Paragraph| {
            p.content.iter().enumerate().skip(1).find(|(_, i)| matches!(i, Inline::Text(t, style) if style.raised > 0 && t.trim() == label)).map(|f| f.0)
        };
        let is_note = |s: usize, i: usize| found.iter().any(|f| f.1 == s && f.2.contains(&i));
        let mut place = None;
        for (t, section) in out.sections.iter().enumerate() {
            for (i, block) in section.blocks.iter().enumerate() {
                // A paragraph can have started on the page before.
                if let Block::Paragraph(p) = block
                    && (p.origin.page == page || p.origin.page + 1 == page && p.origin.lines > 1)
                    && !is_note(t, i)
                    && let Some(at) = mention(p)
                    && !places.iter().any(|o| (o.1, o.2, o.3) == (t, i, at))
                    && (place.is_none() || p.origin.page == page && place.is_some_and(|(_, _, _, on)| on != page))
                {
                    place = Some((t, i, at, p.origin.page));
                }
            }
        }
        if let Some((t, i, at, _)) = place {
            places.push((n, t, i, at));
            gone.push((*s, range.clone()));
        }
    }
    // In the order in which they are read, which is how Word counts them.
    places.sort_by_key(|p| (p.1, p.2, p.3));
    let counts = places.iter().enumerate().all(|(i, p)| found[p.0].0 == (i + 1).to_string());
    for (n, s, i, at) in &places {
        let (label, from, range) = &found[*n];
        let paragraphs = out.sections[*from].blocks[range.clone()].iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(p.clone()) } else { None });
        let mut paragraphs: Vec<Paragraph> = paragraphs.collect();
        paragraphs[0].content.remove(0);
        if let Some(Inline::Text(text, _)) = paragraphs[0].content.first_mut() {
            text.insert_str(0, if text.starts_with(' ') { "" } else { " " });
        }
        paragraphs.iter_mut().for_each(|p| (p.page_break, p.column_break) = (false, false));
        let number = out.notes.len();
        out.notes.push(Note { mark: (!counts).then(|| label.clone()), paragraphs });
        let Block::Paragraph(p) = &mut out.sections[*s].blocks[*i] else { continue };
        let Inline::Text(text, style) = p.content[*at].clone() else { continue };
        p.content[*at] = Inline::Note(number, style);
        if text.ends_with(' ') && !matches!(p.content.get(at + 1), Some(Inline::Text(t, _)) if t.starts_with(' ')) {
            p.content.insert(at + 1, Inline::Text(" ".into(), super::Style { raised: 0, ..style }));
        }
    }
    for (s, section) in out.sections.iter_mut().enumerate() {
        let mut i = 0;
        section.blocks.retain(|_| {
            i += 1;
            !gone.iter().any(|(t, r)| *t == s && r.contains(&(i - 1)))
        });
    }
}
