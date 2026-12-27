//! `png`: one page from every renderer, side by side.

use crate::Result;
use crate::engine::Engine;
use crate::image::Image;
use crate::run;
use std::path::Path;

const GAP: usize = 8;

pub fn run(file: &str, page: usize, scale: f32, out: &str) -> Result<()> {
    let index = page.checked_sub(1).ok_or("pages start at 1")?;
    let path = std::fs::canonicalize(file).map_err(|e| format!("{file}: {e}"))?;
    let mut images = vec![];
    for engine in [Engine::Ours, Engine::Hayro] {
        let outcome = run::render(engine, &path, index, 1, scale)?;
        describe(engine.name(), outcome.image.as_ref(), &outcome.message);
        for warning in &outcome.warnings {
            println!("  warning: {warning}");
        }
        images.push(outcome.image);
    }
    let poppler = run::poppler(&path, index, scale);
    describe("poppler", poppler.as_ref().ok(), poppler.as_ref().err().map_or("", |e| e));
    images.push(poppler.ok());

    let Some((width, height)) = images.iter().flatten().map(|i| (i.width, i.height)).next() else {
        return Err("no renderer produced an image".into());
    };
    // A renderer that failed gets a red panel.
    let images: Vec<Image> = images
        .into_iter()
        .map(|image| image.unwrap_or_else(|| Image::filled(width, height, [255, 160, 160])))
        .collect();
    let total = images.iter().map(|i| i.width).sum::<usize>() + GAP * (images.len() - 1);
    let height = images.iter().map(|i| i.height).max().unwrap_or(1);
    let mut sheet = Image::filled(total, height, [96; 3]);
    let mut x = 0;
    for image in &images {
        sheet.paste(image, x);
        x += image.width + GAP;
    }
    sheet.write_png(Path::new(out))
}

fn describe(name: &str, image: Option<&Image>, message: &str) {
    match image {
        Some(image) => println!("{name}: {}x{} {message}", image.width, image.height),
        None => println!("{name}: no image: {message}"),
    }
}
