//! Tries typing in the text of many files, and compares the pages before and after.
//! Usage: cargo run --profile fast -p pdfrond-pdf --example type_over -- [--pages N] [--lines N] file-or-folder...
use pdfrond_pdf::{Document, ItemKind, Rendered};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const SCALE: f32 = 1.5;

#[derive(Default)]
struct Counts(BTreeMap<String, (usize, Vec<String>)>);

impl Counts {
    fn add(&mut self, what: String, place: &str) {
        let one = self.0.entry(what).or_default();
        one.0 += 1;
        if one.1.len() < 12 {
            one.1.push(place.into());
        }
    }
}

/// How many pixels outside of an area look different.
fn different(a: &Rendered, b: &Rendered, area: Option<[f32; 4]>) -> usize {
    let mut count = 0;
    for (i, (p, q)) in a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)).enumerate() {
        if p != q && p.iter().zip(q).any(|(p, q)| p.abs_diff(*q) > 24) {
            let (x, y) = ((i as u32 % a.width) as f32 / SCALE, (i as u32 / a.width) as f32 / SCALE);
            count += area.is_none_or(|r| x < r[0] || x > r[2] || y < r[1] || y > r[3]) as usize;
        }
    }
    count
}

fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn try_file(path: &Path, pages: usize, lines: usize, add: &mut dyn FnMut(String, String)) {
    let Ok(data) = std::fs::read(path) else { return };
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let Ok(document) = Document::open(data) else { return };
    let count = document.page_count();
    let step = (count / pages.max(1)).max(1);
    for page in (0..count).step_by(step).take(pages) {
        let Ok(items) = document.items(page).map(Arc::new) else { continue };
        let all: Vec<[f32; 4]> = items.list.iter().filter(|i| i.kind == ItemKind::Text).flat_map(|i| i.lines.iter().map(|l| l.0)).collect();
        if all.is_empty() {
            continue;
        }
        let Ok(before) = document.render(page, SCALE) else { continue };
        for line in all.iter().step_by((all.len() / lines).max(1)).take(lines) {
            let at = ((line[0] + line[2]) / 2.0, (line[1] + line[3]) / 2.0);
            let place = format!("{name}:{page}@{:.0},{:.0}", at.0, at.1);
            let started = std::time::Instant::now();
            let mut passage = match document.passage(page, &items, at) {
                Ok(Some(p)) => p,
                Ok(None) => {
                    add("refused: nothing found".into(), place);
                    continue;
                }
                Err(e) => {
                    add(format!("refused: {}", e.0), place);
                    continue;
                }
            };
            // Nothing changed, but everything written anew.
            match passage.written_anew(&document).and_then(|d| d.render(page, SCALE)) {
                Ok(after) => {
                    let n = different(&before, &after, None);
                    add(if n > 6 { "anew: looks different" } else { "anew: same" }.into(), format!("{place} ({n})"));
                }
                Err(e) => add(format!("anew: {}", e.0), place.clone()),
            }
            let was = passage.text().to_string();
            let rows_were = passage.rows().len();
            let words: Vec<(usize, &str)> = was.split_word_bounds_simple();
            let Some((from, word)) = words.get(words.len() / 2).copied() else { continue };
            let letter = word.chars().next().unwrap_or('a');
            let other = if letter == 'e' { 'a' } else { 'e' };
            let edits = [
                ("letter", from..from + letter.len_utf8(), other.to_string()),
                ("delete", from..(from + word.len() + 1).min(was.len()), String::new()),
                ("insert", from..from, "again ".to_string()),
            ];
            for (what, part, new) in edits {
                if !was.is_char_boundary(part.end) {
                    continue;
                }
                let text = format!("{}{new}{}", &was[..part.start], &was[part.end..]);
                passage.retype(&document, &text, part.start + new.len());
                let written = passage.written(&document).and_then(|d| Document::open(d.save()));
                let area = passage.rect();
                let borrowed = passage.borrowed().len() + passage.lacking().len() > 0;
                let new_text = new;
                let new = match written {
                    Ok(new) => new,
                    Err(e) => {
                        add(format!("{what}: not written: {}", e.0), place.clone());
                        continue;
                    }
                };
                let Ok(after) = new.render(page, SCALE) else { continue };
                let n = different(&before, &after, Some(area));
                if n > 0 {
                    add(format!("{what}: something else looks different"), format!("{place} ({n})"));
                }
                // The text as the page has it now.
                let read = plain(&new.text(page).unwrap_or_default().iter().map(|c| c.text.as_str()).collect::<String>());
                let rows = passage.rows().len();
                if rows != rows_were {
                    add(format!("{what}: {} rows", if rows > rows_were { "more" } else { "fewer" }), format!("{place} {rows_were}->{rows}"));
                }
                let found = {
                    let wanted: Vec<String> = text.split('\n').map(plain).collect();
                    wanted.iter().all(|w| read.contains(w.as_str()))
                };
                // The same letters in another order: what is on a line was not drawn from left to right.
                let sorted = |text: &str| {
                    let mut chars: Vec<char> = plain(text).chars().collect();
                    chars.sort_unstable();
                    chars
                };
                let read_before = plain(&document.text(page).unwrap_or_default().iter().map(|c| c.text.as_str()).collect::<String>());
                let (gone, came) = (plain(&was[part.start..part.end]), plain(&new_text));
                let same = sorted(&format!("{read_before}{came}")) == sorted(&format!("{read}{gone}"));
                let mark = if borrowed { ", similar font" } else { "" };
                add(format!("{what}: {}{mark}", if found { "right" } else if same { "right letters, drawn in another order" } else { "reads differently" }), format!("{place} rows {rows}"));
                passage.retype(&document, &was, 0);
                if passage.is_changed() {
                    add("undone, but still changed".into(), place.clone());
                }
            }
            if started.elapsed().as_secs_f32() > 5.0 {
                add("slow".into(), place);
                return;
            }
        }
    }
}

trait Words {
    fn split_word_bounds_simple(&self) -> Vec<(usize, &str)>;
}

impl Words for str {
    fn split_word_bounds_simple(&self) -> Vec<(usize, &str)> {
        let mut out = vec![];
        let mut from = None;
        for (i, c) in self.char_indices().chain([(self.len(), ' ')]) {
            if c.is_whitespace() {
                out.extend(from.take().map(|f| (f, &self[f..i])));
            } else if from.is_none() {
                from = Some(i);
            }
        }
        out
    }
}

fn main() {
    let (mut pages, mut lines, mut files) = (3, 4, vec![]);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pages" => pages = args.next().and_then(|n| n.parse().ok()).unwrap_or(pages),
            "--lines" => lines = args.next().and_then(|n| n.parse().ok()).unwrap_or(lines),
            _ => {
                let path = PathBuf::from(arg);
                match std::fs::read_dir(&path) {
                    Ok(all) => files.extend(all.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf"))),
                    Err(_) => files.push(path),
                }
            }
        }
    }
    files.sort();
    std::panic::set_hook(Box::new(|_| {}));
    let (counts, next) = (Mutex::new(Counts::default()), AtomicUsize::new(0));
    let busy = Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for thread in 0..2 {
            let (counts, next, files, busy) = (&counts, &next, &files, &busy);
            let work = move || {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    busy.lock().unwrap().insert(thread, file.display().to_string());
                    if std::env::var_os("SHOW").is_some() {
                        eprintln!("{}", file.display());
                    }
                    let mut add = |what: String, place: String| counts.lock().unwrap_or_else(|e| e.into_inner()).add(what, &place);
                    if catch_unwind(AssertUnwindSafe(|| try_file(file, pages, lines, &mut add))).is_err() {
                        counts.lock().unwrap_or_else(|e| e.into_inner()).add("crashed".into(), &file.display().to_string());
                    }
                }
            };
            std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, work).expect("a thread");
        }
    });
    for (what, (count, places)) in counts.into_inner().unwrap_or_else(|e| e.into_inner()).0 {
        println!("{count:6}  {what}\n        {}", places.join("  "));
    }
}
