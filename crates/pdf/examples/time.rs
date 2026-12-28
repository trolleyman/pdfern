//! time <scale> <file.pdf>...: milliseconds per page, slowest first.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let scale = args[0].parse().unwrap();
    for path in &args[1..] {
        let Ok(doc) = pdfrond_pdf::Document::open(std::fs::read(path).unwrap()) else { continue };
        let mut times: Vec<_> = (0..doc.page_count().min(20))
            .map(|i| {
                let start = std::time::Instant::now();
                let _ = doc.render(i, scale);
                (start.elapsed().as_secs_f32() * 1000.0, i + 1)
            })
            .collect();
        times.sort_by(|a, b| b.0.total_cmp(&a.0));
        println!("{path}: {:?}", &times[..times.len().min(4)]);
    }
}
