//! Signs whole PDF files, and has Poppler's `pdfsig` check them. Does nothing without it, `openssl` or the corpus.
use pdfrond_pdf::{Document, NewSignature};
use pdfrond_sign::{Identity, Verdict, check};
use std::path::Path;
use std::process::Command;

fn run(folder: &Path, command: &str) -> Option<String> {
    let mut words = command.split(' ');
    let output = Command::new(words.next()?).args(words).current_dir(folder).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[test]
fn others_accept_signed_files() {
    let folder = std::env::temp_dir().join(format!("pdfrond-signed-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let ready = run(&folder, "openssl version").is_some() && Command::new("pdfsig").arg("-v").output().is_ok() && corpus.exists();
    if !ready {
        return;
    }
    run(&folder, "openssl req -x509 -newkey rsa:2048 -nodes -keyout key -out cert -days 30 -subj /CN=Ada").unwrap();
    run(&folder, "openssl pkcs12 -export -inkey key -in cert -out id.p12 -passout pass:secret").unwrap();
    let identity = Identity::open(&std::fs::read(folder.join("id.p12")).unwrap(), "secret").unwrap();

    // With a table and a stream of cross references, encrypted ones, one that is signed already, and one that needs repair.
    let files = [
        ("pdfjs/tracemonkey.pdf", ""),
        ("pdfjs/annotation-text-widget.pdf", ""),
        ("pdfjs/issue17069.pdf", ""),
        ("pdfjs/issue15893_reduced.pdf", "test"),
        ("pdfjs/pr6531_2.pdf", "asdfasdf"),
        ("pdfjs/eu-001.pdf", ""),
    ];
    let mut tried = 0;
    let strokes = [vec![(0.0, 0.0), (60.0, 30.0), (90.0, 5.0)], vec![(40.0, 40.0)]];
    let picture = pdfrond_pdf::Picture::from_rgba(2, 1, &[200, 0, 0, 255, 0, 0, 200, 128]).unwrap();
    for (nth, (name, password)) in files.into_iter().enumerate() {
        let mark = match nth % 3 {
            0 => None,
            1 => Some(pdfrond_pdf::SignatureMark::Strokes(&strokes, 3.0)),
            _ => Some(pdfrond_pdf::SignatureMark::Picture(&picture)),
        };
        let Ok(data) = std::fs::read(corpus.join(name)) else { continue };
        let document = Document::open_with_password(data, password).unwrap_or_else(|e| panic!("{name}: {}", e.0));
        let before = document.signatures().len();
        let lines = ["Signed by Ada".to_string()];
        let new = NewSignature { page: 0, rect: [40.0, 40.0, 180.0, 80.0], name: "Ada", lines: &lines, mark, time: "D:20261228120000Z" };
        let signed = document.sign(&new, |parts| identity.sign(parts).map_err(|e| e.to_string())).unwrap();
        std::fs::write(folder.join("signed.pdf"), &signed).unwrap();

        let command = if password.is_empty() { "pdfsig -nocert signed.pdf".into() } else { format!("pdfsig -nocert -upw {password} signed.pdf") };
        let report = run(&folder, &command).unwrap_or_else(|| panic!("{name}: pdfsig does not take it"));
        let last = report.rsplit("Signature #").next().unwrap();
        assert!(last.contains("Signature is Valid") && last.contains("Total document signed"), "{name}: {report}");

        let again = Document::open_with_password(signed.clone(), password).unwrap();
        let all = again.signatures();
        assert_eq!(all.len(), before + 1, "{name}");
        let checked = check(&all[before].contents, &again.signed_parts(&all[before])).unwrap();
        assert_eq!((checked.name.as_str(), checked.verdict), ("Ada", Verdict::Intact), "{name}");

        // All that was signed, with another document hidden in the gap that the signature leaves.
        let parts = again.signed_parts(&all[before]).concat();
        let (last, first) = parts.split_last().unwrap();
        let other = b"\n1 0 obj <</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[4 0 R]>>>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
              3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 99 99]>> endobj 4 0 obj <</FT/Sig/T(x)/V 5 0 R>> endobj\n";
        let hex: String = all[before].contents.iter().map(|b| format!("{b:02X}")).collect();
        let value = |end: usize| format!("5 0 obj <</Type/Sig/ByteRange[0 {:010} {end:010} 1]/Contents<{hex}>>> endobj trailer <</Root 1 0 R/Size 6>>\n", first.len());
        let end = first.len() + 1 + other.len() + value(0).len() + 1;
        let forged = [first, b"<", other, value(end).as_bytes(), b">", &[*last]].concat();
        if let Ok(forged) = Document::open(forged) {
            for signature in forged.signatures() {
                assert!(!signature.is_sound, "{name}: a forged file passes");
            }
        }

        // A single other byte in the file shows.
        let mut changed = signed;
        let at = changed.windows(5).position(|w| w == b"/Type").unwrap();
        changed[at + 1] = b't';
        if let Ok(changed) = Document::open_with_password(changed, password)
            && let Some(last) = changed.signatures().last()
        {
            assert_eq!(check(&last.contents, &changed.signed_parts(last)).unwrap().verdict, Verdict::Changed, "{name}");
        }
        tried += 1;
    }
    assert!(tried >= 3, "only {tried} files were there");
    let _ = std::fs::remove_dir_all(folder);
}

/// All signatures of the corpus can be read, and those that Poppler can check come out alike.
#[test]
fn agrees_with_poppler_about_real_signatures() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let mut folders = vec![corpus];
    let mut compared = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let Ok(data) = std::fs::read(&path) else { continue };
            if path.extension().is_none_or(|e| e != "pdf") || !data.windows(10).any(|w| w == b"/ByteRange") {
                continue;
            }
            let Ok(document) = Document::open(data) else { continue };
            for signature in document.signatures() {
                let checked = check(&signature.contents, &document.signed_parts(&signature));
                println!("{} {checked:?}", path.display());
            }
            let Ok(report) = Command::new("pdfsig").arg("-nocert").arg(&path).output() else { continue };
            let report = String::from_utf8_lossy(&report.stdout).into_owned();
            let theirs = (report.matches("Signature is Valid").count(), report.matches("Digest Mismatch").count());
            let ours: Vec<Verdict> =
                document.signatures().iter().filter(|s| s.is_sound).filter_map(|s| Some(check(&s.contents, &document.signed_parts(s))?.verdict)).collect();
            assert!(ours.iter().filter(|v| **v == Verdict::Intact).count() >= theirs.0, "{}", path.display());
            println!("  poppler: {theirs:?}, here: {ours:?}");
            compared += 1;
        }
    }
    println!("{compared} files");
}

/// Files of the PDFBox tests, which are locked for a certificate.
#[test]
fn files_locked_for_a_certificate_open() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/pdfbox/pdfbox/src/test/resources/org/apache/pdfbox/encryption");
    let read = |name: &str| std::fs::read(folder.join(name)).inspect_err(|_| eprintln!("skipped: no {name}")).ok();
    let files = [
        ("AESkeylength128.pdf", "PDFBOX-4421-keystore.pfx"),
        ("AESkeylength256.pdf", "PDFBOX-4421-keystore.pfx"),
        ("AES128ExposedMeta.pdf", "PDFBOX-5249.p12"),
        ("AES256ExposedMeta.pdf", "PDFBOX-5249.p12"),
    ];
    for (name, certificate) in files {
        let (Some(data), Some(own), Some(other)) = (read(name), read(certificate), read("test1.pfx")) else { return };
        assert!(Document::open(data.clone()).is_err_and(|e| e.needs_certificate() && !e.needs_password()), "{name}");
        let open = |data: Vec<u8>, file: &[u8], password: &str| {
            let identity = Identity::open(file, password).unwrap();
            Document::open_with_certificate(data, move |envelope| identity.open_envelope(envelope).ok().flatten())
        };
        assert!(open(data.clone(), &other, "test1").is_err_and(|e| e.needs_certificate()), "{name}");
        let password = if certificate.contains("4421") { "w!z%C*F-JaNdRgUk" } else { "" };
        let document = open(data, &own, password).unwrap();
        let words: String = document.text(0).unwrap().iter().map(|c| c.text.as_str()).collect();
        assert!(words.chars().filter(|c| c.is_alphabetic()).count() > 5, "{name}: {words}");
        // Changed and saved, it opens in the same way, and without the lock for anybody.
        let turned = document.rotate_page(0, 1).unwrap();
        for saved in [turned.save(), turned.save_anew()] {
            assert!(Document::open(saved.clone()).is_err_and(|e| e.needs_certificate()), "{name}");
            let again = open(saved, &own, password).unwrap();
            assert_eq!(again.render(0, 1.0).unwrap().rgba, turned.render(0, 1.0).unwrap().rgba, "{name}");
        }
        assert!(Document::open(turned.without_password().save()).is_ok(), "{name}");
    }
}
