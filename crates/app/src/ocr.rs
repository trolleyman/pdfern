//! Recognising text in pictures of pages with the engine `ocrs`. Its models are downloaded once, when they are first needed.
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use pdfern_pdf::{Document, Word};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;

struct Model {
    file: &'static str,
    size: u64,
    /// So that nothing else can take its place.
    hash: &'static str,
}

const FROM: &str = "https://ocrs-models.s3-accelerate.amazonaws.com/";
const MODELS: [Model; 2] = [
    Model { file: "text-detection.onnx", size: 2499479, hash: "a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe" },
    Model { file: "text-recognition.onnx", size: 9713177, hash: "86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5" },
];

fn folder() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = if cfg!(target_os = "windows") {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| Some(var("HOME")?.join(".local/share")))
    };
    Some(base?.join("pdfern/ocr"))
}

/// Whether everything needed is here. The contents are checked when they are used.
pub fn is_ready() -> bool {
    let Some(folder) = folder() else { return false };
    MODELS.iter().all(|m| std::fs::metadata(folder.join(m.file)).is_ok_and(|d| d.len() == m.size))
}

/// Fetches what is missing. `progress` gets the part that is done, and says whether to go on.
pub fn download(progress: impl Fn(f32) -> bool) -> Result<(), String> {
    let folder = folder().ok_or("there is no folder for it")?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .build()
        .new_agent();
    let whole: u64 = MODELS.iter().map(|m| m.size).sum();
    let mut done = 0;
    for model in &MODELS {
        let place = folder.join(model.file);
        if std::fs::metadata(&place).is_ok_and(|d| d.len() == model.size) {
            done += model.size;
            continue;
        }
        let mut answer = agent.get(format!("{FROM}{}", model.file)).call().map_err(|e| e.to_string())?;
        let mut from = answer.body_mut().as_reader().take(model.size + 1);
        // It only gets its name once it is complete.
        let mut to = tempfile::NamedTempFile::new_in(&folder).map_err(|e| e.to_string())?;
        let (mut hash, mut part) = (Sha256::new(), vec![0; 64 * 1024]);
        loop {
            let read = from.read(&mut part).map_err(|e| e.to_string())?;
            if read == 0 {
                break;
            }
            hash.update(&part[..read]);
            to.write_all(&part[..read]).map_err(|e| e.to_string())?;
            done += read as u64;
            if !progress(done as f32 / whole as f32) {
                return Ok(());
            }
        }
        if hex(&hash.finalize()) != model.hash {
            return Err("what arrived is not what was expected".into());
        }
        to.persist(place).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub struct Reader(OcrEngine);

impl Reader {
    pub fn new() -> Result<Reader, String> {
        let folder = folder().ok_or("there is no folder for it")?;
        let load = |model: &Model| -> Result<rten::Model, String> {
            let data = std::fs::read(folder.join(model.file)).map_err(|e| e.to_string())?;
            if hex(&Sha256::digest(&data)) != model.hash {
                // It is downloaded again next time.
                let _ = std::fs::remove_file(folder.join(model.file));
                return Err("the downloaded files are damaged. Try again to download them anew".into());
            }
            rten::Model::load(data).map_err(|e| e.to_string())
        };
        let [detection, recognition] = &MODELS;
        let params = OcrEngineParams {
            detection_model: Some(load(detection)?),
            recognition_model: Some(load(recognition)?),
            ..Default::default()
        };
        OcrEngine::new(params).map(Reader).map_err(|e| e.to_string())
    }

    /// The words that can be seen on a page.
    pub fn read(&self, document: &Document, page: usize) -> Result<Vec<Word>, String> {
        // Fine enough for small print, without taking much memory for posters.
        let (w, h) = document.page_size(page);
        let scale = (200.0_f32 / 72.0).min(4000.0 / w.max(h).max(1.0));
        let picture = document.render(page, scale).map_err(|e| e.0)?;
        let rgb: Vec<u8> = picture.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let source = ImageSource::from_bytes(&rgb, (picture.width, picture.height)).map_err(|e| e.to_string())?;
        let input = self.0.prepare_input(source).map_err(|e| e.to_string())?;
        let words = self.0.detect_words(&input).map_err(|e| e.to_string())?;
        let lines = self.0.find_text_lines(&input, &words);
        let lines = self.0.recognize_text(&input, &lines).map_err(|e| e.to_string())?;
        let mut out = vec![];
        for line in lines.iter().flatten() {
            // Words on a line share its height, so that selecting looks even.
            let all = line.bounding_rect();
            let level = all.height() < all.width();
            for word in line.words() {
                let own = word.bounding_rect();
                let (top, bottom) = if level && own.height() * 2 > all.height() { (all.top(), all.bottom()) } else { (own.top(), own.bottom()) };
                let rect = [own.left(), top, own.right(), bottom].map(|v| v as f32 / scale);
                out.push(Word { text: word.to_string(), rect });
            }
        }
        Ok(out)
    }
}
