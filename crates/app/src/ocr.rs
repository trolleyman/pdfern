//! Recognising text in pictures of pages. The engine `ocrs` finds the words and lines, and a model of PaddleOCR reads the lines.
use ocrs::{ImageSource, OcrEngine, OcrEngineParams};
use pdfrond_pdf::{Document, Rendered, Word};
use rayon::prelude::*;
use rten_imageproc::{PointF, RotatedRect, Vec2};
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;
use std::ops::Range;

/// The characters that the model for reading knows, one on each line.
const CHARACTERS: &str = include_str!("../assets/ocr/characters.txt");
/// How high the model for reading wants a line, in pixels.
const HEIGHT: usize = 48;
/// How long a line can be then. Longer ones are squeezed.
const MOST: f32 = 3200.0;
/// Lines that the model is less sure about are mostly not text.
const SURE: f32 = 0.6;

/// What the engine has learned: a model that finds words, and one that reads them.
pub struct Models([Vec<u8>; 2]);

impl Models {
    #[cfg(not(target_family = "wasm"))]
    pub async fn load() -> Option<Models> {
        Some(Models::included())
    }

    #[cfg(not(target_family = "wasm"))]
    fn included() -> Models {
        let detection = &include_bytes!("../assets/ocr/text-detection.onnx")[..];
        Models([detection, include_bytes!("../assets/ocr/text-recognition.onnx")].map(<[u8]>::to_vec))
    }

    /// On the web they are only fetched when they are needed.
    #[cfg(target_family = "wasm")]
    pub async fn load() -> Option<Models> {
        Some(Models([crate::fetch("ocr/text-detection.onnx").await?, crate::fetch("ocr/text-recognition.onnx").await?]))
    }
}

pub struct Reader {
    finder: OcrEngine,
    model: rten::Model,
    characters: Vec<char>,
}

impl Reader {
    pub fn new(models: Models) -> Result<Reader, String> {
        let [detection, recognition] = models.0.map(|data| rten::Model::load(data).map_err(|e| e.to_string()));
        let params = OcrEngineParams { detection_model: Some(detection?), ..Default::default() };
        let finder = OcrEngine::new(params).map_err(|e| e.to_string())?;
        // The model has a space after all others.
        let characters = CHARACTERS.lines().filter_map(|l| l.chars().next()).chain([' ']).collect();
        Ok(Reader { finder, model: recognition?, characters })
    }

    /// The lines that can be seen on a page.
    pub fn find(&self, document: &Document, page: usize) -> Result<Lines, String> {
        // Fine enough for small print, without taking much memory for posters.
        let (w, h) = document.page_size(page);
        let scale = (200.0_f32 / 72.0).min(4000.0 / w.max(h).max(1.0));
        let picture = document.render(page, scale).map_err(|e| e.0)?;
        let source = ImageSource::from_bytes(&picture.rgba, (picture.width, picture.height)).map_err(|e| e.to_string())?;
        let input = self.finder.prepare_input(source).map_err(|e| e.to_string())?;
        let found = self.finder.detect_words(&input).map_err(|e| e.to_string())?;
        // A scan that is a little askew would mix up lines, so they are looked for as if it was level.
        let turn = askew(&found);
        let level: Vec<_> = found.iter().map(|word| turned(word, -turn)).collect();
        let lines = self.finder.find_text_lines(&input, &level);
        let places = lines.iter().filter_map(|line| {
            let corners: Vec<_> = line.iter().map(|word| turned(word, turn).corners().map(|p| [p.x, p.y])).collect();
            Place::around(&corners)
        });
        Ok(Lines { places: places.collect(), picture, scale })
    }

    /// The words of some of the lines.
    pub fn read(&self, lines: &Lines, some: Range<usize>) -> Result<Vec<Word>, String> {
        // Several lines at a time, in the threads that the models use.
        let words: Result<Vec<_>, String> = rten::thread_pool().run(|| {
            let words = lines.places[some].par_iter().map(|place| {
                let strip = Strip::cut(&lines.picture, place);
                let words = self.read_line(&strip)?.into_iter().map(|(text, from, to)| {
                    let [from, to] = [from, to].map(|x| x / strip.scale - place.margin[0]);
                    Word { text, rect: place.rect(from, to).map(|v| v / lines.scale) }
                });
                Ok(words.collect::<Vec<_>>())
            });
            words.collect()
        });
        Ok(words?.concat())
    }

    /// The words of a line, and where they start and end in its picture.
    fn read_line(&self, strip: &Strip) -> Result<Vec<(String, f32, f32)>, String> {
        let input = NdTensor::from_data([1, 3, HEIGHT, strip.width], strip.values());
        let output = self.model.run_one(input.view().into(), None).map_err(|e| e.to_string())?;
        let output: NdTensor<f32, 3> = output.try_into().map_err(|_| "unexpected result".to_string())?;
        let [_, steps, classes] = output.shape();
        if classes != self.characters.len() + 1 {
            return Err("the recognition data does not fit".into());
        }
        let output = output.to_vec();
        let step = strip.width as f32 / steps as f32;
        let read = decode(&output, classes);
        if read.is_empty() || read.iter().map(|r| r.1).sum::<f32>() / (read.len() as f32) < SURE {
            return Ok(vec![]);
        }
        let mut words: Vec<(String, f32, f32)> = vec![];
        let mut apart = true;
        for (class, _, at) in read {
            let (c, x) = (self.characters[class - 1], (at + 0.5) * step);
            if c.is_whitespace() {
                apart = true;
                continue;
            }
            match words.last_mut() {
                Some(word) if !apart => {
                    word.0.push(c);
                    word.2 = x;
                }
                _ => words.push((c.to_string(), x, x)),
            }
            apart = false;
        }
        strip.widen(&mut words);
        Ok(words)
    }
}

/// The angle that most words are at. 0 if it is so large that it is not from scanning.
fn askew(words: &[RotatedRect]) -> f32 {
    let mut angles: Vec<(f32, f32)> = vec![];
    for word in words {
        let (long, high) = (word.width().max(word.height()), word.width().min(word.height()));
        // Short words say little.
        if long > high * 3.0 {
            let up = word.up_axis();
            let angle = if word.width() > word.height() { (-up.x).atan2(up.y) } else { up.y.atan2(up.x) };
            // Which end is up does not matter here.
            let half = std::f32::consts::PI;
            angles.push((angle - (angle / half).round() * half, long));
        }
    }
    angles.sort_by(|a, b| a.0.total_cmp(&b.0));
    let all: f32 = angles.iter().map(|a| a.1).sum();
    let mut sum = 0.0;
    let middle = angles.iter().find(|a| {
        sum += a.1;
        sum >= all / 2.0
    });
    middle.map(|a| a.0).filter(|a| a.abs() < 0.2).unwrap_or(0.0)
}

/// A word on the page turned around the page's corner.
fn turned(word: &RotatedRect, angle: f32) -> RotatedRect {
    let (sin, cos) = angle.sin_cos();
    let (center, up) = (word.center(), word.up_axis());
    let center = PointF::from_yx(center.x * sin + center.y * cos, center.x * cos - center.y * sin);
    let up = Vec2::from_yx(up.x * sin + up.y * cos, up.x * cos - up.y * sin);
    RotatedRect::new(center, up, word.width(), word.height())
}

/// The characters of a line, with how sure the model is and the step at which each is. Class 0 is none, and a character
/// that goes on over several steps is there once.
fn decode(output: &[f32], classes: usize) -> Vec<(usize, f32, f32)> {
    let mut read: Vec<(usize, f32, f32)> = vec![];
    let mut before = 0;
    let mut first = 0;
    for (at, step) in output.chunks_exact(classes).enumerate() {
        let (class, sure) = step.iter().copied().enumerate().fold((0, 0.0), |best, now| if now.1 > best.1 { now } else { best });
        if class != before {
            first = at;
        }
        match read.last_mut() {
            Some(last) if class != 0 && class == before => (last.1, last.2) = (last.1.max(sure), (first + at) as f32 / 2.0),
            _ if class != 0 => read.push((class, sure, at as f32)),
            _ => {}
        }
        before = class;
    }
    read
}

/// The lines of a page, which are not read yet.
pub struct Lines {
    places: Vec<Place>,
    picture: Rendered,
    /// How much larger the picture is than the page.
    scale: f32,
}

impl Lines {
    pub fn count(&self) -> usize {
        self.places.len()
    }
}

/// Where a line is in the picture of a page.
struct Place {
    /// The left end of its upper edge.
    start: [f32; 2],
    /// The direction it goes in, of length 1.
    along: [f32; 2],
    /// How long and how high it is.
    size: [f32; 2],
    /// How much is cut out around it, to the sides and up and down. The engine misses full stops at the end and some accents.
    margin: [f32; 2],
}

impl Place {
    /// Around words on a line, of which there are the corners.
    fn around(words: &[[[f32; 2]; 4]]) -> Option<Place> {
        // Sometimes the engine takes words of two lines for one. Its height does not count then.
        let side = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        let sides = |c: &[[f32; 2]; 4]| (side(c[0], c[1]), side(c[1], c[2]));
        let mut heights: Vec<_> = words.iter().map(sides).map(|(a, b)| (a.min(b), a.max(b))).collect();
        heights.sort_by(|a, b| a.0.total_cmp(&b.0));
        let all: f32 = heights.iter().map(|h| h.1).sum();
        let mut sum = 0.0;
        let usual = heights.iter().find(|h| {
            sum += h.1;
            sum >= all / 2.0
        })?;
        let fits = |c: &&[[f32; 2]; 4]| sides(c).0.min(sides(c).1) <= usual.0 * 1.5;
        // The middles of the left and right ends of the words, with how much each counts, for a straight line through them.
        let mut ends = vec![];
        for corners in words.iter().filter(fits) {
            let mut sorted = *corners;
            sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let middle = |a: [f32; 2], b: [f32; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            let (left, right) = (middle(sorted[0], sorted[1]), middle(sorted[2], sorted[3]));
            let weight = (right[0] - left[0]).max(0.1);
            ends.extend([(left, weight), (right, weight)]);
        }
        let all: f32 = ends.iter().map(|e| e.1).sum();
        let mean = [0, 1].map(|i| ends.iter().map(|(p, weight)| p[i] * weight).sum::<f32>() / all);
        let (mut rise, mut run) = (0.0, 0.0);
        for (p, weight) in &ends {
            let (x, y) = (p[0] - mean[0], p[1] - mean[1]);
            (rise, run) = (rise + x * y * weight, run + x * x * weight);
        }
        let mut slope = rise / run.max(1e-3);
        let spread = |slope: f32| {
            let length = slope.hypot(1.0);
            let along = [1.0 / length, slope / length];
            let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for p in words.iter().flatten() {
                let at = p[0] * along[0] + p[1] * along[1];
                (bounds[0], bounds[2]) = (bounds[0].min(at), bounds[2].max(at));
            }
            for p in words.iter().filter(fits).flatten() {
                let at = p[1] * along[0] - p[0] * along[1];
                (bounds[1], bounds[3]) = (bounds[1].min(at), bounds[3].max(at));
            }
            (along, bounds)
        };
        let (_, [left, top, right, bottom]) = spread(0.0);
        // As good as level, so that selecting looks even.
        if slope.abs() * (right - left) < (bottom - top) * 0.15 {
            slope = 0.0;
        }
        let (along, [left, top, right, bottom]) = spread(slope);
        let size = [right - left, bottom - top];
        let start = [left * along[0] - top * along[1], left * along[1] + top * along[0]];
        let margin = [size[1] * 0.4, size[1] * 0.1];
        (size[0] >= 1.0 && size[1] >= 1.0).then_some(Place { start, along, size, margin })
    }

    fn point(&self, x: f32, y: f32) -> [f32; 2] {
        [self.start[0] + x * self.along[0] - y * self.along[1], self.start[1] + x * self.along[1] + y * self.along[0]]
    }

    /// Around the part of the line between two places.
    fn rect(&self, from: f32, to: f32) -> [f32; 4] {
        let corners = [self.point(from, 0.0), self.point(to, 0.0), self.point(from, self.size[1]), self.point(to, self.size[1])];
        let edge = |i: usize, f: fn(f32, f32) -> f32| corners.iter().map(|c| c[i]).reduce(f).unwrap_or(0.0);
        [edge(0, f32::min), edge(1, f32::min), edge(0, f32::max), edge(1, f32::max)]
    }
}

/// The picture of a line, level and in the size that the model wants.
struct Strip {
    /// Blue, green and red from 0 to 1.
    pixels: Vec<[f32; 3]>,
    width: usize,
    /// How much larger it is than in the picture of the page, from left to right.
    scale: f32,
}

impl Strip {
    fn cut(picture: &Rendered, place: &Place) -> Strip {
        let [long, high] = [0, 1].map(|i| place.size[i] + 2.0 * place.margin[i]);
        let down = high / HEIGHT as f32;
        let width = (long / down).clamp(HEIGHT as f32, MOST).round();
        let across = (long / width).max(long.min(high) / HEIGHT as f32);
        let (w, h) = (picture.width as usize, picture.height as usize);
        let pixel = |x: f32, y: f32| {
            let (x, y) = ((x - 0.5).clamp(0.0, w as f32 - 1.0), (y - 0.5).clamp(0.0, h as f32 - 1.0));
            let (left, top) = (x as usize, y as usize);
            let (right, below) = ((left + 1).min(w - 1), (top + 1).min(h - 1));
            let (fx, fy) = (x - left as f32, y - top as f32);
            [2, 1, 0].map(|c| {
                let get = |x: usize, y: usize| picture.rgba[(y * w + x) * 4 + c] as f32 / 255.0;
                let row = |y: usize| get(left, y) * (1.0 - fx) + get(right, y) * fx;
                row(top) * (1.0 - fy) + row(below) * fy
            })
        };
        // The mean of several, where a pixel of the strip is larger than one of the page.
        let (nx, ny) = ((across.ceil() as usize).clamp(1, 8), (down.ceil() as usize).clamp(1, 8));
        let mut pixels = Vec::with_capacity(HEIGHT * width as usize);
        for y in 0..HEIGHT {
            for x in 0..width as usize {
                let mut sum = [0.0; 3];
                for i in 0..nx * ny {
                    let (dx, dy) = (((i % nx) as f32 + 0.5) / nx as f32, ((i / nx) as f32 + 0.5) / ny as f32);
                    let at = [(x as f32 + dx) * across, (y as f32 + dy) * down];
                    let [px, py] = place.point(at[0] - place.margin[0], at[1] - place.margin[1]);
                    let p = pixel(px, py);
                    sum = [0, 1, 2].map(|c| sum[c] + p[c]);
                }
                pixels.push(sum.map(|v| v / (nx * ny) as f32));
            }
        }
        Strip { pixels, width: width as usize, scale: 1.0 / across }
    }

    /// From -1 to 1, all of one colour after the other.
    fn values(&self) -> Vec<f32> {
        (0..3).flat_map(|c| self.pixels.iter().map(move |p| p[c] * 2.0 - 1.0)).collect()
    }

    /// Words go from the middle of their first character to the middle of the last. This makes them end at the gaps between them.
    fn widen(&self, words: &mut [(String, f32, f32)]) {
        // How much there is to see in each column. The upper and lower edge may show other lines.
        let ink: Vec<f32> = (0..self.width)
            .map(|x| {
                let column = (HEIGHT / 6..HEIGHT * 5 / 6).map(|y| self.pixels[y * self.width + x][1]);
                let (low, high) = column.fold((1.0_f32, 0.0_f32), |(low, high), v| (low.min(v), high.max(v)));
                high - low
            })
            .collect();
        let empty = ink.iter().copied().fold(0.0, f32::max) * 0.35;
        let count = words.len();
        for i in 1..count {
            let (from, to) = (words[i - 1].2 as usize, (words[i].1 as usize).min(self.width));
            // The widest gap.
            let mut best = (0, (from + to) / 2);
            let mut start = from;
            for x in from..=to {
                if x == to || ink[x] > empty {
                    if x - start > best.0 {
                        best = (x - start, start);
                    }
                    start = x + 1;
                }
            }
            words[i - 1].2 = best.1 as f32;
            words[i].1 = (best.1 + best.0) as f32;
        }
        // The first and the last end where there is nothing more.
        if let Some(first) = words.first_mut() {
            first.1 = ink.iter().position(|v| *v > empty).map_or(0.0, |x| first.1.min(x as f32));
        }
        if let Some(last) = words.last_mut() {
            last.2 = ink.iter().rposition(|v| *v > empty).map_or(self.width as f32, |x| last.2.max(x as f32 + 1.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfrond_pdf::Picture;

    #[test]
    fn characters_that_go_on_are_there_once() {
        // Class 0 is none. The second 1 is another character, as there is a 0 before it.
        let steps = [0, 1, 1, 0, 1, 2, 2, 2].map(|class| [0, 1, 2].map(|c| if c == class { 0.8 } else { 0.1 }));
        assert_eq!(decode(steps.as_flattened(), 3), [(1, 0.8, 1.5), (1, 0.8, 4.0), (2, 0.8, 6.0)]);
    }

    #[test]
    fn a_line_askew_is_found() {
        let word = |x: f32, y: f32, high: f32| {
            let left = x - high / 10.0;
            [[x, y], [x + 50.0, y + 5.0], [left + 50.0, y + 5.0 + high], [left, y + high]]
        };
        // The last is the words of two lines.
        let words = [word(10.0, 10.0, 10.0), word(70.0, 16.0, 10.0), word(130.0, 22.0, 10.0), word(190.0, 28.0, 30.0)];
        let place = Place::around(&words).unwrap();
        assert!((place.along[1] / place.along[0] - 0.1).abs() < 0.01, "{:?}", place.along);
        assert!((place.size[1] - 10.0).abs() < 0.5, "{:?}", place.size);
        assert!((place.size[0] - 230.0).abs() < 5.0, "{:?}", place.size);
    }

    #[test]
    fn words_with_accents_are_read() {
        let reader = Reader::new(Models::included()).unwrap();
        // Three lines, about one degree askew.
        let picture = Picture::from_jpeg(include_bytes!("../tests/scan.jpg").to_vec()).unwrap();
        let document = Document::from_picture(&picture).unwrap();
        let lines = reader.find(&document, 0).unwrap();
        assert_eq!(lines.count(), 3);
        let words = reader.read(&lines, 0..3).unwrap();
        let text: Vec<_> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(text.join(" "), "Größere Straßen für 5,00 € Où est le garçon français ? Żółte liście i dębowe półki");
        // Words on a line are beside each other, and lines below each other.
        for pair in words.windows(2) {
            let (a, b) = (pair[0].rect, pair[1].rect);
            assert!(b[0] >= a[2] - 1.0 || b[1] > a[1] + 10.0, "{pair:?}");
        }
        let (width, height) = document.page_size(0);
        assert!(words.iter().all(|w| w.rect[0] > 0.0 && w.rect[1] > 0.0 && w.rect[2] < width && w.rect[3] < height));
    }
}
