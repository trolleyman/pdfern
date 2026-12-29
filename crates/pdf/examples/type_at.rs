//! Changes the text at a place of a page, for looking at it: writes the page before and after as raw pictures.
//! Usage: type_at file.pdf page x y 'old=>new' out-prefix [scale]
use pdfrond_pdf::Document;
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize| args[i].parse::<f32>().expect("a number");
    let document = Document::open(std::fs::read(&args[0]).expect("the file")).expect("a document");
    let page = number(1) as usize;
    let scale = args.get(6).map_or(2.0, |s| s.parse().expect("a scale"));
    let items = Arc::new(document.items(page).expect("a page"));
    let mut passage = document.passage(page, &items, (number(2), number(3))).expect("editable text").expect("text");
    println!("{}", passage.describe());
    let was = passage.text().to_string();
    println!("{was}\n---");
    let (old, new) = args[4].split_once("=>").expect("old=>new");
    let at = was.find(old).expect("the old text");
    let started = std::time::Instant::now();
    passage.retype(&document, &was.replacen(old, new, 1).replace("\\n", "\n"), at + new.len());
    println!("{}\n{}", passage.text(), passage.describe());
    println!("borrowed {:?} lacking {:?}", passage.borrowed(), passage.lacking());
    let anew = std::env::var_os("ANEW").is_some();
    let changed = if anew { passage.written_anew(&document) } else { passage.written(&document) }.expect("written");
    println!("typed and written in {:?}", started.elapsed());
    let started = std::time::Instant::now();
    let [l, t, r, b] = passage.rect().map(|v| (v.max(0.0) * scale) as u32);
    let _ = changed.render_area(page, scale, [l, t, r - l, b - t]);
    println!("its part of the page drawn in {:?}", started.elapsed());
    std::fs::write(format!("{}.pdf", args[5]), changed.save()).expect("saved");
    for (name, d) in [("before", &document), ("after", &changed)] {
        let r = d.render(page, scale).expect("a picture");
        std::fs::write(format!("{}-{name}-{}x{}.rgba", args[5], r.width, r.height), &r.rgba).expect("saved");
    }
}
