//! Exporting pages as PNG and JPEG images.
use super::beside::{WHICH, Which, labelled, read_number, read_pages, written_pages};
use super::*;
use image::codecs::jpeg::{JpegEncoder, PixelDensity};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};
use std::path::Path;
use std::time::Duration;

/// The panel while it is open.
pub(super) struct Imaging {
    document: Arc<Document>,
    /// The current page when it was opened.
    page: usize,
    /// For a single page, from the start.
    single: bool,
    format: Format,
    /// None for the one in the field.
    dpi: Option<u32>,
    quality: u8,
    which: Which,
    custom: Entity<Field>,
    range: Entity<Field>,
    problem: Option<SharedString>,
    _subscriptions: [Subscription; 2],
}

/// How far an export is.
pub(super) struct Exporting {
    /// Such as "Saving image", before which one it is.
    what: &'static str,
    done: usize,
    count: usize,
    stopping: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Format {
    Png,
    Jpeg,
}

/// Where the images go.
pub(super) enum Place {
    File(PathBuf),
    Folder(PathBuf),
    /// On the web, where each file would be a download of its own.
    Zip(PathBuf, pdfrond::office::Zip),
}

impl Exporting {
    pub(super) fn new(what: &'static str, count: usize) -> Exporting {
        Exporting { what, done: 0, count, stopping: false }
    }
}

impl Place {
    /// Saves one of the files.
    pub(super) fn put(&mut self, name: &str, data: &[u8]) -> Result<(), String> {
        match self {
            Place::File(path) => platform::put(path, data),
            Place::Folder(folder) => platform::put(&folder.join(name), data),
            Place::Zip(_, zip) => zip.add(name, data).map_err(|e| e.0),
        }
    }

    /// Once all of them are.
    pub(super) fn finish(self) -> Result<(), String> {
        match self {
            Place::Zip(path, zip) => zip.finish().map_err(|e| e.0).and_then(|data| platform::put(&path, &data)),
            _ => Ok(()),
        }
    }
}

const FORMATS: [(Format, &str); 2] = [(Format::Png, "PNG"), (Format::Jpeg, "JPEG")];
const RESOLUTIONS: [(Option<u32>, &str); 4] = [(Some(72), "72 dpi"), (Some(150), "150 dpi"), (Some(300), "300 dpi"), (None, "Custom")];
const QUALITIES: [(u8, &str); 4] = [(40, "Low"), (65, "Medium"), (85, "High"), (95, "Maximum")];
/// The highest resolution. The web version has less memory.
const MOST: u32 = if cfg!(target_family = "wasm") { 600 } else { 1200 };
/// No side of an image is longer than this many pixels, as in `Document::render`.
const LONGEST: f32 = 16384.0;

/// The pixels per point for a resolution. Very large pages get fewer.
fn scale_of((w, h): (f32, f32), dpi: u32) -> f32 {
    (dpi as f32 / 72.0).min(LONGEST / w.max(h))
}

/// The name for the image of a page. All have as many digits, so that they sort well.
fn image_name(base: &str, page: usize, count: usize, format: Format) -> String {
    let ending = if format == Format::Png { "png" } else { "jpg" };
    match count {
        1 => format!("{base}.{ending}"),
        _ => format!("{base} - page {:0wide$}.{ending}", page + 1, wide = count.to_string().len()),
    }
}

/// What the names start with, so that none of them is taken.
pub(super) fn free_base(base: &str, names: impl Fn(&str) -> Vec<String>, is_taken: impl Fn(&str) -> bool) -> String {
    let mut free = base.to_string();
    for n in 2.. {
        if !names(&free).iter().any(|name| is_taken(name)) {
            break;
        }
        free = format!("{base} ({n})");
    }
    free
}

/// Puts the resolution in a PNG file, which the encoder can't. It goes after the header, which always has the same length.
fn with_resolution(mut png: Vec<u8>, dpi: f32) -> Vec<u8> {
    const HEADER: usize = 8 + 25;
    let per_metre = ((dpi / 0.0254).round() as u32).to_be_bytes();
    let content = [&b"pHYs"[..], &per_metre, &per_metre, &[1]].concat();
    let mut sum = u32::MAX;
    for byte in &content {
        sum ^= *byte as u32;
        for _ in 0..8 {
            sum = (sum >> 1) ^ (0xEDB8_8320 * (sum & 1));
        }
    }
    let chunk = [&9u32.to_be_bytes()[..], &content, &(!sum).to_be_bytes()].concat();
    png.splice(HEADER..HEADER, chunk);
    png
}

/// The image file of a page.
fn image_of(document: &Document, page: usize, format: Format, dpi: u32, quality: u8) -> Result<Vec<u8>, String> {
    let scale = scale_of(document.page_size(page), dpi);
    let picture = document.render(page, scale).map_err(|e| e.0)?;
    let (width, height, mut rgb) = (picture.width, picture.height, picture.rgba);
    // Pages are opaque. In place, as a second copy of a large picture would take much memory.
    let count = rgb.len() / 4;
    for i in 0..count {
        rgb.copy_within(i * 4..i * 4 + 3, i * 3);
    }
    rgb.truncate(count * 3);
    let mut out = vec![];
    match format {
        Format::Png => {
            // A third of the size that the default gives, for a little more time.
            let encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive);
            encoder.write_image(&rgb, width, height, ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
            Ok(with_resolution(out, scale * 72.0))
        }
        Format::Jpeg => {
            let mut encoder = JpegEncoder::new_with_quality(&mut out, quality);
            encoder.set_pixel_density(PixelDensity::dpi((scale * 72.0).round().max(1.0) as u16));
            encoder.encode(&rgb, width, height, ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
            Ok(out)
        }
    }
}

fn images(count: usize) -> String {
    if count == 1 { "1 image".into() } else { format!("{count} images") }
}

impl Imaging {
    fn resolution(&self, cx: &App) -> Result<u32, SharedString> {
        let read = || read_number(self.custom.read(cx).text(), "dpi", 10.0..=MOST as f32).map(|v| v.round() as u32);
        self.dpi.or_else(read).ok_or_else(|| format!("Enter a resolution from 10 to {MOST} dpi.").into())
    }

    fn pages(&self, cx: &App) -> Result<Vec<usize>, SharedString> {
        let count = self.document.page_count();
        match self.which {
            Which::All => Ok((0..count).collect()),
            Which::Current => Ok(vec![self.page]),
            Which::Range => read_pages(self.range.read(cx).text(), count).ok_or("Enter pages such as 2-10.".into()),
        }
    }

    /// How many images there will be, and how large.
    fn summary(&self, cx: &App) -> Result<String, SharedString> {
        let (pages, dpi) = (self.pages(cx)?, self.resolution(cx)?);
        let pixels = |page: &usize| {
            let (w, h) = self.document.page_size(*page);
            let scale = scale_of((w, h), dpi);
            [w, h].map(|side| (side * scale).round().max(1.0) as u32)
        };
        let sizes: BTreeSet<[u32; 2]> = pages.iter().map(pixels).collect();
        let [w, h] = sizes.iter().copied().max_by_key(|[w, h]| *w as u64 * *h as u64).unwrap_or_default();
        let up_to = if sizes.len() > 1 { "up to " } else { "" };
        Ok(format!("{}, {up_to}{w} x {h} pixels", images(pages.len())))
    }
}

impl Viewer {
    /// For some pages, or for all if none are given.
    pub(super) fn open_imaging(&mut self, pages: Vec<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if self.exporting.is_some() {
            return self.say("Files are already being saved.", cx);
        }
        if self.has_open_redactions(cx) {
            return;
        }
        self.finish_markup(cx);
        // A panel beside the pages shows what is not applied yet.
        let Some(document) = (if self.beside.is_some() { self.base() } else { self.document.clone() }) else { return };
        // The Delete key is not for the pages while this is open.
        self.picked.active = false;
        self.marking.choose(None);
        let [custom, range] = [("dpi", "200".to_string()), ("2-10", written_pages(&pages))].map(|(name, text)| {
            cx.new(|cx| {
                let mut field = Field::new(name, cx);
                field.set_text(text, cx);
                field
            })
        });
        let subscriptions = [&custom, &range].map(|f| cx.subscribe_in(f, window, Self::imaging_event));
        self.imaging = Some(Imaging {
            page: self.current_page().min(document.page_count().saturating_sub(1)),
            single: document.page_count() == 1 || pages.len() == 1,
            document,
            format: Format::Png,
            dpi: Some(150),
            quality: 85,
            which: if pages.is_empty() { Which::All } else { Which::Range },
            custom,
            range,
            problem: None,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    /// Whether the panel was open.
    pub(super) fn close_imaging(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.imaging.take().is_some();
        if was_open {
            self.focus.focus(window, cx);
            cx.notify();
        }
        was_open
    }

    fn imaging_event(&mut self, from: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.imaging else { return };
        match event {
            FieldEvent::Changed => {
                panel.problem = None;
                cx.notify();
            }
            FieldEvent::Enter { .. } => self.export_images(window, cx),
            FieldEvent::Escape => {
                self.close_imaging(window, cx);
            }
            FieldEvent::Tab { .. } => {
                if panel.dpi.is_none() && panel.which == Which::Range {
                    let other = if *from == panel.custom { &panel.range } else { &panel.custom };
                    other.clone().update(cx, |f, cx| f.take_focus(window, cx));
                }
            }
        }
    }

    /// Asks where to save the images, and makes them in the background. The open document and its file stay as they are.
    pub(super) fn export_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.imaging else { return };
        let (pages, dpi) = match panel.pages(cx).and_then(|pages| Ok((pages, panel.resolution(cx)?))) {
            Ok(both) => both,
            Err(problem) => {
                panel.problem = Some(problem);
                return cx.notify();
            }
        };
        let (document, format, quality) = (panel.document.clone(), panel.format, panel.quality);
        self.close_imaging(window, cx);
        let folder = self.path.as_deref().and_then(platform::folder).or_else(|| self.versions.picture.clone().flatten());
        let mut base = Path::new(&*self.name).with_extension("").to_string_lossy().into_owned();
        let (all, count) = (document.page_count(), pages.len());
        let place = if count == 1 {
            platform::choose_place(image_name(&base, pages[0], all, format), folder, cx)
        } else if cfg!(target_family = "wasm") {
            platform::choose_place(format!("{base}.zip"), None, cx)
        } else {
            platform::choose_folder(cx)
        };
        cx.spawn(async move |this, cx| {
            let path = match place.await {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
            };
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
            let saved_at = path.clone();
            let executor = cx.background_executor().clone();
            let mut place = if count == 1 {
                Place::File(path)
            } else if cfg!(target_family = "wasm") {
                Place::Zip(path, pdfrond::office::Zip::new(&comments::today().1))
            } else {
                Place::Folder(path)
            };
            let mut kept = "";
            if let Place::Folder(folder) = &place {
                let (folder, was, pages) = (folder.clone(), base.clone(), pages.clone());
                let names = move |base: &str| pages.iter().map(|p| image_name(base, *p, all, format)).collect();
                let free = executor.spawn(async move { free_base(&was, names, |name| folder.join(name).exists()) }).await;
                if free != base {
                    (base, kept) = (free, " Existing files were kept.");
                }
            }
            let started = this.update(cx, |this, cx| {
                // One that was started while this one asked where to save.
                if this.exporting.is_some() {
                    this.say("Files are already being saved.", cx);
                    return false;
                }
                this.message = None;
                this.exporting = Some(Exporting::new("Saving image", count));
                true
            });
            if !started.unwrap_or(false) {
                return;
            }
            let (mut done, mut problem) = (0, None);
            for page in pages {
                match this.update(cx, |this, cx| this.export_goes_on(done, cx)) {
                    Ok(true) => {}
                    Ok(false) => break,
                    // The tab or the window was closed.
                    Err(_) => return,
                }
                // On the web this runs between frames, so it has to make room for them.
                if cfg!(target_family = "wasm") {
                    executor.timer(Duration::from_millis(20)).await;
                }
                let (document, own) = (document.clone(), image_name(&base, page, all, format));
                let work = executor.spawn(async move {
                    let made = image_of(&document, page, format, dpi, quality).and_then(|data| place.put(&own, &data));
                    (place, made)
                });
                let made;
                (place, made) = work.await;
                if let Err(e) = made {
                    problem = Some(format!("Could not save page {}: {e}.", page + 1));
                    break;
                }
                done += 1;
            }
            let is_zip = matches!(place, Place::Zip(..));
            if done == count {
                problem = place.finish().err();
            }
            let message = match problem {
                None if done == count && count == 1 => format!("Saved {name}."),
                None if done == count => format!("Saved {} to {name}.{kept}", images(done)),
                // What was made before that is there, except on the web.
                stopped => {
                    let stopped = stopped.unwrap_or("Cancelled.".into());
                    if done == 0 || is_zip { stopped } else { format!("{stopped} {} saved to {name}.", images(done)) }
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.exporting = None;
                this.say_saved(message, (done > 0 && !is_zip).then_some(saved_at), cx);
            });
        })
        .detach();
    }

    /// Shows how many files are done. Whether it was not cancelled.
    pub(super) fn export_goes_on(&mut self, done: usize, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.exporting.as_mut().is_some_and(|e| {
            e.done = done;
            !e.stopping
        })
    }

    pub(super) fn draw_exporting(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let export = self.exporting.as_ref()?;
        let text = match export.count {
            _ if export.stopping => "Cancelling...".into(),
            1 => export.what.into(),
            count => format!("{} {} of {count}", export.what, (export.done + 1).min(count)),
        };
        let cancel = text_button("stop-exporting", "Cancel", false, t).when(export.stopping, |d| d.opacity(0.4));
        let cancel = cancel.on_click(cx.listener(|this, _, _, cx| {
            this.exporting.iter_mut().for_each(|e| e.stopping = true);
            cx.notify();
        }));
        // Above the one for recognising text.
        let above = if self.recognition.is_some() { 64.0 } else { 0.0 };
        Some(self.progress_card(text, export.done as f32 / export.count.max(1) as f32, cancel, above, t, cx))
    }

    pub(super) fn imaging_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let panel = self.imaging.as_ref()?;
        let this = cx.weak_entity();
        let set = move |change: &dyn Fn(&mut Imaging), cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                if let Some(panel) = &mut this.imaging {
                    change(panel);
                    panel.problem = None;
                }
                cx.notify();
            });
        };
        let choose_format = {
            let set = set.clone();
            move |format: Format, _: &mut Window, cx: &mut App| set(&|p| p.format = format, cx)
        };
        let choose_quality = {
            let set = set.clone();
            move |quality: u8, _: &mut Window, cx: &mut App| set(&|p| p.quality = quality, cx)
        };
        let choose_dpi = {
            let (set, field) = (set.clone(), panel.custom.clone());
            move |dpi: Option<u32>, window: &mut Window, cx: &mut App| {
                set(&|p| p.dpi = dpi, cx);
                if dpi.is_none() {
                    field.update(cx, |f, cx| f.take_focus(window, cx));
                }
            }
        };
        let choose_pages = {
            let field = panel.range.clone();
            move |which: Which, window: &mut Window, cx: &mut App| {
                set(&|p| p.which = which, cx);
                if which == Which::Range {
                    field.update(cx, |f, cx| f.take_focus(window, cx));
                }
            }
        };
        let summary = panel.summary(cx);
        let can = summary.is_ok();
        let row = |name: &'static str, choice: Div| labelled(name, t).child(div().id(name).flex_1().child(choice));
        let field = |field: &Entity<Field>| labelled("", t).child(boxed(field, t).flex_1().min_w_0());
        let several = panel.document.page_count() > 1;
        let buttons = div()
            .pt_1()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(text_button("images-cancel", "Cancel", false, t).on_click(cx.listener(|this, _, window, cx| {
                this.close_imaging(window, cx);
            })))
            .child(
                text_button("images-export", if cfg!(target_family = "wasm") { "Download" } else { "Save..." }, true, t)
                    .when(!can, |d| d.opacity(0.4))
                    .on_click(cx.listener(|this, _, window, cx| this.export_images(window, cx))),
            );
        let content = Self::panel(t)
            .w(px(420.0))
            .child(Self::panel_title(match (cfg!(target_family = "wasm"), panel.single) {
                (false, true) => "Save as image",
                (false, false) => "Save as images",
                (true, true) => "Download as image",
                (true, false) => "Download as images",
            }))
            .child(row("Format", options(&FORMATS, panel.format, t, choose_format)))
            .when(panel.format == Format::Jpeg, |d| d.child(row("Quality", options(&QUALITIES, panel.quality, t, choose_quality))))
            .child(row("Resolution", options(&RESOLUTIONS, panel.dpi, t, choose_dpi)))
            .when(panel.dpi.is_none(), |d| d.child(field(&panel.custom).child(div().text_color(t.faint).child("dpi"))))
            .when(several, |d| d.child(row("Pages", options(&WHICH, panel.which, t, choose_pages))))
            .when(several && panel.which == Which::Range, |d| d.child(field(&panel.range)))
            .child(match (&panel.problem, summary) {
                (Some(problem), _) => div().child(problem.clone()),
                (None, Ok(text)) => div().text_color(t.faint).child(text),
                (None, Err(problem)) => div().text_color(t.faint).child(problem),
            })
            .child(buttons);
        Some(Self::over_pages().child(content))
    }
}

#[cfg(test)]
mod tests {
    use super::{Format, free_base, image_name, image_of, scale_of, with_resolution};
    use pdfrond::Document;

    #[test]
    fn names_sort_by_page() {
        assert_eq!(image_name("Report", 2, 12, Format::Png), "Report - page 03.png");
        assert_eq!(image_name("Report", 2, 9, Format::Jpeg), "Report - page 3.jpg");
        assert_eq!(image_name("Report", 99, 100, Format::Png), "Report - page 100.png");
        assert_eq!(image_name("Report v1.2", 0, 1, Format::Png), "Report v1.2.png");
    }

    #[test]
    fn existing_files_are_kept() {
        let names = |base: &str| [0, 4].map(|p| image_name(base, p, 9, Format::Png)).to_vec();
        assert_eq!(free_base("A", names, |_| false), "A");
        // Of a page that is not exported.
        assert_eq!(free_base("A", names, |n| n == "A - page 2.png"), "A");
        assert_eq!(free_base("A", names, |n| ["A - page 5.png", "A (2) - page 1.png"].contains(&n)), "A (3)");
    }

    #[test]
    fn files_have_their_resolution() {
        let document = Document::blank(144.0, 72.0).unwrap();
        let png = image_of(&document, 0, Format::Png, 300, 85).unwrap();
        // 11811 pixels per metre, with the checksum that others write for it.
        assert_eq!(&png[33..54], b"\0\0\0\x09pHYs\0\0\x2e\x23\0\0\x2e\x23\x01\x78\xa5\x3f\x76");
        let jpeg = image_of(&document, 0, Format::Jpeg, 300, 85).unwrap();
        // Per inch, in both directions.
        assert_eq!(&jpeg[6..18], b"JFIF\0\x01\x02\x01\x01\x2c\x01\x2c");
        for file in [png, jpeg] {
            let read = image::load_from_memory(&file).unwrap().to_rgb8();
            assert_eq!(read.dimensions(), (600, 300));
            assert!(read.pixels().all(|p| p.0 == [255; 3]));
        }
    }

    #[test]
    fn very_large_pages_get_a_lower_resolution() {
        assert_eq!(scale_of((595.0, 842.0), 144), 2.0);
        assert_eq!(scale_of((14400.0, 100.0), 300) * 14400.0, 16384.0);
        // Which is what the file says then.
        let png = with_resolution(vec![0; 40], 81.92);
        assert_eq!(png[41..45], 3225u32.to_be_bytes());
    }
}
