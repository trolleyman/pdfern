//! Recognising text in pictures of pages, with the engine `ocrs`.
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use pdfrond_pdf::{Document, Word};

/// What the engine has learned: a model that finds words, and one that reads them.
pub struct Models([Vec<u8>; 2]);

impl Models {
    #[cfg(not(target_family = "wasm"))]
    pub async fn load() -> Option<Models> {
        Some(Models([&include_bytes!("../assets/ocr/text-detection.onnx")[..], include_bytes!("../assets/ocr/text-recognition.onnx")].map(<[u8]>::to_vec)))
    }

    /// On the web they are only fetched when they are needed.
    #[cfg(target_family = "wasm")]
    pub async fn load() -> Option<Models> {
        Some(Models([crate::fetch("ocr/text-detection.onnx").await?, crate::fetch("ocr/text-recognition.onnx").await?]))
    }
}

pub struct Reader(OcrEngine);

impl Reader {
    pub fn new(models: Models) -> Result<Reader, String> {
        let [detection, recognition] = models.0.map(|data| rten::Model::load(data).map_err(|e| e.to_string()));
        let params = OcrEngineParams { detection_model: Some(detection?), recognition_model: Some(recognition?), ..Default::default() };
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
