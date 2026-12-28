//! dump <file.pdf> [object number...]: prints objects, or page 1 without numbers.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let doc = pdfrond_pdf::Document::open(std::fs::read(&args[0]).unwrap()).unwrap();
    if args.len() == 1 {
        println!("{}", doc.dump_page(0));
        println!("warnings: {:?}", doc.render(0, 1.0).map(|r| r.warnings));
    }
    for n in &args[1..] {
        let (object, data) = doc.dump(n.parse().unwrap());
        println!("{object}\n{}", String::from_utf8_lossy(&data[..data.len().min(3000)]));
    }
}
