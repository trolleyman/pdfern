//! Turns PDFs, or Word and PowerPoint files by way of a PDF, into Word files: `to_word <folder> <files>`.
use pdfrond_pdf::Document;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(args.next().expect("a folder for the results"));
    for file in args {
        let start = Instant::now();
        let name = std::path::Path::new(&file).file_name().unwrap_or_default().to_string_lossy().into_owned();
        let made = std::panic::catch_unwind(|| -> Result<(Vec<u8>, usize), String> {
            let mut data = std::fs::read(&file).map_err(|e| e.to_string())?;
            if pdfrond_office::kind(&data).is_some() {
                data = pdfrond_office::to_pdf(&data, &[]).map_err(|e| e.0)?;
                std::fs::write(folder.join(format!("{name}.pdf")), &data).map_err(|e| e.to_string())?;
            }
            let document = Document::open(data).map_err(|e| e.0)?;
            let layout = document.layout();
            Ok((pdfrond_office::write_docx(&layout).map_err(|e| e.0)?, layout.pages))
        });
        let taken = start.elapsed().as_secs_f32();
        match made {
            Ok(Ok((data, pages))) => {
                std::fs::write(folder.join(format!("{name}.docx")), data).expect("the folder can be written to");
                println!("{name}: {pages} pages in {taken:.2} s");
            }
            Ok(Err(e)) => println!("{name}: {e}"),
            Err(_) => println!("{name}: CRASHED after {taken:.2} s"),
        }
    }
}
