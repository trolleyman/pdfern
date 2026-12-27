//! RGB images, PPM and PNG files, and the page comparison.

use crate::Result;
use hayro::vello_cpu::Pixmap;
use hayro::vello_cpu::color::PremulRgba8;
use std::path::Path;

pub struct Image {
    pub width: usize,
    pub height: usize,
    /// Three bytes per pixel.
    pub rgb: Vec<u8>,
}

impl Image {
    pub fn filled(width: usize, height: usize, color: [u8; 3]) -> Image {
        Image { width, height, rgb: color.repeat(width * height) }
    }

    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Image {
        let rgb = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        Image { width: width as usize, height: height as usize, rgb }
    }

    pub fn write_ppm(&self, path: &Path) -> Result<()> {
        let mut data = format!("P6\n{} {}\n255\n", self.width, self.height).into_bytes();
        data.extend_from_slice(&self.rgb);
        std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Read a binary PPM as written by `write_ppm` or pdftoppm. `None` if missing or incomplete.
    pub fn read_ppm(path: &Path) -> Option<Image> {
        let mut data = std::fs::read(path).ok()?;
        let mut pos = 0;
        let mut field = || {
            let start = pos;
            while !data.get(pos)?.is_ascii_whitespace() {
                pos += 1;
            }
            pos += 1;
            std::str::from_utf8(&data[start..pos - 1]).ok()
        };
        if field()? != "P6" {
            return None;
        }
        let width = field()?.parse().ok()?;
        let height = field()?.parse().ok()?;
        if field()? != "255" {
            return None;
        }
        let rgb = data.split_off(pos);
        (width > 0 && height > 0 && rgb.len() == width * height * 3)
            .then_some(Image { width, height, rgb })
    }

    pub fn write_png(&self, path: &Path) -> Result<()> {
        let (Ok(width), Ok(height)) = (self.width.try_into(), self.height.try_into()) else {
            return Err(format!("{}x{} is too large for a PNG here", self.width, self.height));
        };
        let mut pixmap = Pixmap::new(width, height);
        for (to, p) in pixmap.data_mut().iter_mut().zip(self.rgb.chunks_exact(3)) {
            *to = PremulRgba8 { r: p[0], g: p[1], b: p[2], a: 255 };
        }
        let png = pixmap.into_png().map_err(|e| e.to_string())?;
        std::fs::write(path, png).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Copy `from` into this image with its top left corner at (`x`, 0). It must fit.
    pub fn paste(&mut self, from: &Image, x: usize) {
        for (row, source) in from.rgb.chunks_exact(from.width * 3).enumerate() {
            let start = (row * self.width + x) * 3;
            self.rgb[start..start + source.len()].copy_from_slice(source);
        }
    }

    /// Renderers round page sizes up, down or to nearest, so allow one pixel.
    pub fn same_size(&self, other: &Image) -> bool {
        self.width.abs_diff(other.width) <= 1 && self.height.abs_diff(other.height) <= 1
    }
}

/// A greyscale image after a small blur, which hides differences in anti-aliasing and hinting.
pub struct Grey {
    width: usize,
    height: usize,
    data: Vec<f32>,
}

impl Grey {
    pub fn new(image: &Image) -> Grey {
        let luma = |p: &[u8]| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
        let (width, height) = (image.width, image.height);
        let mut data: Vec<f32> = image.rgb.chunks_exact(3).map(luma).collect();
        // Two passes of a 3x3 box, edges repeated.
        for _ in 0..2 {
            let across = |i: usize| {
                let (x, row) = (i % width, i - i % width);
                (data[row + x.saturating_sub(1)] + data[i] + data[row + (x + 1).min(width - 1)]) / 3.0
            };
            let rows: Vec<f32> = (0..data.len()).map(across).collect();
            let down = |i: usize| {
                let (x, y) = (i % width, i / width);
                let (above, below) = (y.saturating_sub(1), (y + 1).min(height - 1));
                (rows[above * width + x] + rows[i] + rows[below * width + x]) / 3.0
            };
            data = (0..data.len()).map(down).collect();
        }
        Grey { width, height, data }
    }

    /// Mean absolute difference, 0 to 255, over the area both images cover.
    pub fn difference(&self, other: &Grey) -> f64 {
        let (width, height) = (self.width.min(other.width), self.height.min(other.height));
        let mut sum = 0.0;
        for y in 0..height {
            let a = &self.data[y * self.width..][..width];
            let b = &other.data[y * other.width..][..width];
            sum += a.iter().zip(b).map(|(a, b)| (a - b).abs() as f64).sum::<f64>();
        }
        sum / (width * height) as f64
    }

    /// Mean distance from white, 0 to 255: how much there is on the page.
    pub fn ink(&self) -> f64 {
        self.data.iter().map(|v| (255.0 - v).max(0.0) as f64).sum::<f64>() / self.data.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difference_ignores_a_one_pixel_size_change_and_sees_ink() {
        let white = Grey::new(&Image::filled(10, 10, [255; 3]));
        let black = Grey::new(&Image::filled(11, 10, [0; 3]));
        assert!((white.difference(&black) - 255.0).abs() < 0.01);
        assert!(white.difference(&white) == 0.0);
        assert!(white.ink() < 0.01 && (black.ink() - 255.0).abs() < 0.01);
    }
}
