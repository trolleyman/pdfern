//! Exporting the document to Word.
use super::*;
use pdfrond_pdf::layout::{Layout, Reader};
use std::time::Duration;

/// What could not be taken along, if it matters.
fn remarks(layout: &Layout) -> Option<String> {
    let pages = |n: usize| if n == 1 { "1 page".to_string() } else { format!("{n} pages") };
    if layout.pages > 0 && layout.only_pictures == layout.pages {
        return Some("This PDF only contains images. Recognise text first to get editable text.".into());
    }
    let count = layout.unreadable;
    (count > 0).then(|| format!("Characters on {} have no Unicode mapping, so they were saved as images.", pages(count)))
}

async fn convert(document: Arc<Document>, executor: BackgroundExecutor) -> Result<(Vec<u8>, Option<String>), String> {
    let mut reader = Reader::new(&document);
    while reader.next_page() {
        // On the web this runs between frames, so it has to make room for them.
        if cfg!(target_family = "wasm") {
            executor.timer(Duration::from_millis(1)).await;
        }
    }
    let layout = reader.finish();
    let data = pdfrond_office::write_docx(&layout).map_err(|e| e.0)?;
    Ok((data, remarks(&layout)))
}

impl Viewer {
    /// Asks where to save a Word file with the text and pictures. The open document and its file stay as they are.
    pub(super) fn save_word(&mut self, cx: &mut Context<Self>) {
        if self.has_open_redactions(cx) {
            return;
        }
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let folder = self.path.as_deref().and_then(platform::folder).or_else(|| self.versions.picture.clone().flatten());
        let name = std::path::Path::new(&*self.name).with_extension("docx").to_string_lossy().into_owned();
        let place = platform::choose_place(name, folder, cx);
        cx.spawn(async move |this, cx| {
            let path = match place.await {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| this.say(e, cx));
                    return;
                }
            };
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let _ = this.update(cx, |this, cx| this.say(format!("Saving {name}..."), cx));
            let executor = cx.background_executor().clone();
            let work = executor.clone().spawn(async move {
                let (data, remarks) = convert(document, executor).await?;
                platform::put(&path, &data)?;
                Ok::<_, String>((remarks, path))
            });
            let done = work.await;
            let _ = this.update(cx, |this, cx| match done {
                Ok((remarks, path)) => {
                    let message = [Some(format!("Saved {name}.")), remarks].into_iter().flatten().collect::<Vec<_>>().join(" ");
                    this.say_saved(message, Some(path), cx)
                }
                Err(e) => this.say(format!("Could not save {name}: {e}"), cx),
            });
        })
        .detach();
    }
}
