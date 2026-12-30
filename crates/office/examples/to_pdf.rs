//! Turns Word, PowerPoint and Markdown files into PDFs: `to_pdf <folder> <files>`.
fn main() {
    let mut args = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(args.next().expect("a folder for the results"));
    for file in args.map(std::path::PathBuf::from) {
        let start = std::time::Instant::now();
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let data = std::fs::read(&file).expect("the file can be read");
        let picture = |name: &str| std::fs::read(file.parent()?.join(name)).ok();
        let is_office = pdfrond_office::kind(&data).is_some();
        match if is_office { pdfrond_office::to_pdf(&data, &[]) } else { pdfrond_office::markdown_to_pdf(&data, &[], &picture) } {
            Ok(pdf) => {
                std::fs::write(folder.join(format!("{name}.pdf")), pdf).expect("the folder can be written to");
                println!("{name}: {:.2} s", start.elapsed().as_secs_f32());
            }
            Err(e) => println!("{name}: {}", e.0),
        }
    }
}
