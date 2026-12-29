use super::*;
use crate::text::Writer;
use pdfrond_pdf::Document;
use std::io::Write;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];

fn longs(numbers: &[i32]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

fn shorts(numbers: &[i16]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

/// A record of EMF.
fn long(kind: i32, numbers: &[i32]) -> Vec<u8> {
    longs(&[&[kind, 8 + numbers.len() as i32 * 4], numbers].concat())
}

/// An EMF file with a picture of 100 by 100, where one is a millimetre and also a pixel.
fn emf(records: &[Vec<u8>]) -> Vec<u8> {
    let mut all = longs(&[1, 88, 0, 0, 99, 99, 0, 0, 10_000, 10_000]);
    all.extend(b" EMF");
    all.resize(72, 0);
    all.extend(longs(&[1000, 1000, 1000, 1000]));
    all.extend(records.concat());
    all.extend(long(14, &[0, 0, 20]));
    all
}

/// A record of WMF.
fn short(kind: i16, numbers: &[i16]) -> Vec<u8> {
    [longs(&[3 + numbers.len() as i32]), shorts(&[kind]), shorts(numbers)].concat()
}

/// A WMF file that says that it is as large as a hundred points.
fn wmf(records: &[Vec<u8>]) -> Vec<u8> {
    let mut all = 0x9ac6_cdd7u32.to_le_bytes().to_vec();
    all.extend(shorts(&[0, 0, 0, 100, 100, 72, 0, 0, 0]));
    all.extend(shorts(&[1, 9, 0x300, 0, 0, 10, 0, 0, 0]));
    all.extend(records.concat());
    all.extend(short(0, &[]));
    all
}

/// The picture on a page of 100 by 100 points.
fn shown(data: &[u8]) -> Document {
    let file = read(data).expect("it can be read");
    let mut writer = Writer::new(&[]);
    writer.page(100.0, 100.0, |page| file.draw(page, [0.0, 0.0, 100.0, 100.0])).unwrap();
    Document::open(writer.finish().unwrap()).unwrap()
}

/// The colours at some places of the picture.
fn colors<const N: usize>(data: &[u8], places: [(u32, u32); N]) -> [[u8; 3]; N] {
    let page = shown(data).render(0, 1.0).unwrap();
    places.map(|(x, y)| {
        let at = ((y * page.width + x) * 4) as usize;
        [page.rgba[at], page.rgba[at + 1], page.rgba[at + 2]]
    })
}

/// Makes a brush with a colour and uses it, and the pen that draws nothing.
fn brush(number: i32, color: i32) -> Vec<u8> {
    [long(39, &[number, 0, color, 0]), long(37, &[number]), long(37, &[0x8000_0008u32 as i32])].concat()
}

/// The header and colours of a bitmap.
fn bitmap_info(width: i32, height: i32, depth: i32, kind: i32, colors: &[i32]) -> Vec<u8> {
    longs(&[&[40, width, height, 1 | depth << 16, kind, 0, 0, 0, colors.len() as i32, 0], colors].concat())
}

/// A record that puts a bitmap into a rectangle.
fn stretched(to: [i32; 4], from: [i32; 4], rop: i32, info: &[u8], bits: &[u8]) -> Vec<u8> {
    let (head, body) = (80, info.len() as i32);
    let size = (head + body + bits.len() as i32 + 3) & !3;
    let [x, y, w, h] = to;
    let [left, top, wide, high] = from;
    let mut all = longs(&[81, size, 0, 0, 0, 0, x, y, left, top, wide, high, head, body, head + body, bits.len() as i32, 0, rop, w, h]);
    all.extend(info);
    all.extend(bits);
    all.resize(size as usize, 0);
    all
}

#[test]
fn wmf_shapes_are_drawn() {
    // The numbers grow upwards, and ten are a point.
    let window = [short(0x020b, &[1000, 0]), short(0x020c, &[-1000, 1000])].concat();
    let made = [
        short(0x02fa, &[5, 0, 0, 0, 0]),
        short(0x02fc, &[0, 255, 0, 0]),
        short(0x02fc, &[0, 0, 255, 0]),
        short(0x012d, &[0]),
        short(0x012d, &[1]),
    ];
    let file = wmf(&[
        window,
        made.concat(),
        short(0x0324, &[4, 0, 1000, 200, 1000, 200, 800, 0, 800]),
        // Two squares in each other leave a hole.
        short(0x0538, &[2, 4, 4, 400, 1000, 900, 1000, 900, 500, 400, 500, 550, 850, 750, 850, 750, 650, 550, 650]),
        // The number of what was deleted is used again.
        short(0x01f0, &[1]),
        short(0x02fc, &[0, -256, 0, 0]),
        short(0x012d, &[1]),
        short(0x001e, &[]),
        short(0x012d, &[2]),
        short(0x0416, &[0, 200, 200, 0]),
        short(0x041b, &[0, 400, 400, 0]),
        short(0x0127, &[-1]),
        short(0x0418, &[0, 1000, 400, 600]),
        short(0x7777, &[1, 2, 3]),
    ]);
    let places = [(10, 10), (30, 10), (45, 25), (65, 25), (10, 90), (30, 90), (80, 80), (62, 98)];
    assert_eq!(colors(&file, places), [RED, WHITE, RED, WHITE, BLUE, WHITE, GREEN, WHITE]);
    assert_eq!(read(&file).unwrap().size, [100.0; 2]);
}

#[test]
fn wmf_without_a_size_shows_everything() {
    let all = wmf(&[short(0x02fc, &[0, 255, 0, 0]), short(0x012d, &[0]), short(0x041b, &[700, 900, 500, 700])]);
    let [middle] = colors(&all[22..], [(50, 50)]);
    assert_eq!(middle, RED);
}

#[test]
fn emf_shapes_and_states_are_drawn() {
    let float = |v: f32| v.to_bits() as i32;
    let square = |x: i32, y: i32| long(43, &[x, y, x + 20, y + 20]);
    let file = emf(&[
        brush(1, 0xff),
        square(0, 0),
        long(33, &[]),
        // Twice as large and moved, and then turned by a quarter before that.
        long(35, &[float(2.0), 0, 0, float(2.0), float(40.0), 0]),
        long(36, &[0, float(1.0), float(-1.0), 0, float(20.0), 0, 2]),
        brush(2, 0xff00),
        long(43, &[0, 0, 10, 20]),
        long(34, &[-1]),
        square(0, 40),
        // A window that is a tenth of what it was.
        long(17, &[8]),
        long(9, &[1000, 1000]),
        long(11, &[100, 100]),
        brush(3, 0xff0000),
        long(43, &[400, 400, 600, 600]),
    ]);
    let places = [(10, 10), (45, 10), (75, 10), (45, 30), (10, 50), (50, 50), (30, 50)];
    assert_eq!(colors(&file, places), [RED, GREEN, GREEN, WHITE, RED, BLUE, WHITE]);
}

#[test]
fn paths_are_filled_and_clip() {
    let around = |x: i32| [long(27, &[x, 0]), long(54, &[x + 40, 0]), long(54, &[x + 40, 40]), long(54, &[x, 40]), long(61, &[])].concat();
    let points = |all: &[(i16, i16)]| all.iter().map(|(x, y)| *x as u16 as i32 | (*y as i32) << 16).collect::<Vec<i32>>();
    let curves = points(&[(0, 60), (0, 50), (40, 50), (40, 60), (40, 100), (0, 100), (0, 60)]);
    let file = emf(&[
        brush(1, 0xff),
        long(59, &[]),
        around(0),
        long(60, &[]),
        long(62, &[0; 4]),
        long(59, &[]),
        around(50),
        long(60, &[]),
        long(67, &[5]),
        long(29, &[60, 10, 70, 20]),
        long(43, &[45, 5, 100, 100]),
        // No clipping any more.
        long(75, &[0, 5]),
        long(85, &[&[0, 0, 0, 0, 7], &curves[..]].concat()),
        long(59, &[]),
        long(85, &[&[0, 0, 0, 0, 7], &curves[..]].concat()),
        long(60, &[]),
        long(63, &[0; 4]),
    ]);
    let places = [(20, 20), (47, 20), (55, 20), (65, 15), (85, 30), (85, 60), (20, 70), (3, 95)];
    assert_eq!(colors(&file, places), [RED, WHITE, RED, WHITE, RED, WHITE, RED, WHITE]);
}

#[test]
fn round_shapes_are_drawn() {
    let file = emf(&[
        brush(1, 0xff),
        // The quarter at the top right, against the clock.
        long(47, &[0, 0, 40, 40, 40, 20, 20, 0]),
        long(44, &[50, 0, 90, 40, 30, 30]),
        // The lower half, as arcs go with the clock now.
        long(57, &[2]),
        long(46, &[0, 50, 40, 90, 40, 70, 0, 70]),
        long(37, &[0x8000_0007u32 as i32]),
        long(38, &[2, 0, 4, 0, 0xff0000]),
        long(37, &[2]),
        long(45, &[50, 50, 90, 90, 50, 70, 90, 70]),
    ]);
    let places = [(28, 12), (12, 12), (28, 28), (70, 20), (51, 1), (20, 80), (20, 60), (70, 50), (70, 89), (70, 70)];
    assert_eq!(colors(&file, places), [RED, WHITE, WHITE, RED, WHITE, RED, WHITE, BLUE, WHITE, WHITE]);
}

#[test]
fn lines_have_width_and_gaps() {
    let pen = |number: i32, style: i32, color: i32| [long(38, &[number, style, 4, 0, color]), long(37, &[number])].concat();
    let line = |y: i32| [long(27, &[0, y]), long(54, &[100, y])].concat();
    let own = [long(95, &[3, 0, 0, 0, 0, 0x10207, 4, 0, 0xff0000, 0, 2, 20, 30]), long(37, &[3])].concat();
    let file = emf(&[pen(1, 0, 0xff), line(10), pen(2, 1, 0xff00), line(30), own, line(50), long(37, &[0x8000_0008u32 as i32]), line(70)]);
    let places = [(50, 9), (50, 11), (50, 14), (5, 30), (14, 30), (20, 30), (10, 50), (35, 50), (60, 50), (50, 70)];
    assert_eq!(colors(&file, places), [RED, RED, WHITE, GREEN, WHITE, GREEN, BLUE, WHITE, BLUE, WHITE]);
}

#[test]
fn patterns_and_gradients_are_filled() {
    // Each corner has its place, and then red with green and blue with alpha, of 16 bits each.
    let gradient = long(118, &[0, 0, 0, 0, 2, 1, 0, 0, 0, 0xff00, 0, 100, 40, 0, 0xff00, 0, 1]);
    let file = emf(&[
        gradient,
        long(25, &[0xffff]),
        long(39, &[1, 2, 0, 0]),
        long(37, &[1]),
        long(37, &[0x8000_0008u32 as i32]),
        long(43, &[0, 50, 100, 100]),
    ]);
    let [left, right] = colors(&file, [(2, 20), (97, 20)]);
    assert!(left[0] > 230 && left[2] < 25 && right[0] < 25 && right[2] > 230, "{left:?} {right:?}");
    let column: [[u8; 3]; 12] = colors(&file, std::array::from_fn(|i| (50, 60 + i as u32)));
    let dark = column.iter().filter(|c| c[0] < 180).count();
    assert!((2..=4).contains(&dark) && column.contains(&[255, 255, 0]), "{column:?}");
}

#[test]
fn bitmaps_are_read() {
    // Two by two, with the lowest row first: blue and green below red and white.
    let bits = [255, 0, 0, 0, 255, 0, 0, 0, 0, 0, 255, 255, 255, 255, 0, 0];
    let info = bitmap_info(2, 2, 24, 0, &[]);
    let copy = 0x00cc_0020;
    let file = emf(&[stretched([0, 0, 40, 40], [0, 0, 2, 2], copy, &info, &bits), stretched([50, 0, 40, 40], [0, 0, 1, 1], copy, &info, &bits)]);
    assert_eq!(colors(&file, [(10, 10), (10, 30), (30, 30), (70, 20)]), [RED, BLUE, GREEN, BLUE]);

    let mut left = 100;
    let mut pixels = |info: &[u8], bits: &[u8]| {
        let dib = dib::read(info, Some(bits), &[], &mut left)?;
        Some(dib.pixels.data.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>())
    };
    let table = [0xff0000, 0xff00, 0xff];
    // One bit each with rows from the top, runs with an end of a line, and five bits for each colour.
    assert_eq!(pixels(&bitmap_info(3, -1, 1, 0, &table[..2]), &[0b0100_0000, 0, 0, 0]).unwrap(), [RED, GREEN, RED]);
    assert_eq!(pixels(&bitmap_info(3, 2, 8, 1, &table), &[3, 2, 0, 0, 0, 3, 0, 1, 2, 0, 0, 1]).unwrap(), [RED, GREEN, BLUE, BLUE, BLUE, BLUE]);
    assert_eq!(pixels(&bitmap_info(2, 1, 16, 0, &[]), &[0, 0x7c, 0x1f, 0]).unwrap(), [RED, BLUE]);
    // Nothing that says it is far larger than it is, or for which there is no room any more.
    assert!(pixels(&bitmap_info(30_000, 30_000, 24, 0, &[]), &[0; 64]).is_none());
    assert!(pixels(&bitmap_info(5, 5, 24, 0, &[]), &[0; 4]).is_none() && pixels(&bitmap_info(10, 10, 8, 0, &table), &[0; 200]).is_none());

    let mut file = b"BM".to_vec();
    file.extend(longs(&[70, 0, 54]));
    file.extend([info, bits.to_vec()].concat());
    assert_eq!(bitmap(&file).unwrap().size(), (2, 2));
}

#[test]
fn pictures_can_have_holes() {
    let (mask, colors_of) = (bitmap_info(2, 1, 1, 0, &[0, 0xffffff]), bitmap_info(2, 1, 24, 0, &[]));
    let to = [0, 0, 80, 40];
    let file = emf(&[
        brush(1, 0xff),
        long(43, &[0, 0, 100, 100]),
        // White where what is there stays, and then the picture, which is black there.
        stretched(to, [0, 0, 2, 1], 0x0088_00c6, &mask, &[0b0100_0000, 0, 0, 0]),
        stretched(to, [0, 0, 2, 1], 0x0066_0046, &colors_of, &[255, 0, 0, 0, 0, 0, 0, 0]),
    ]);
    assert_eq!(colors(&file, [(20, 20), (60, 20), (90, 90)]), [BLUE, RED, RED]);
    assert_eq!(read(&file).unwrap().items.len(), 2);
}

/// The text of a page, and where a word starts.
fn found(document: &Document, word: &str) -> (f32, f32) {
    let characters = document.text(0).unwrap();
    let all: String = characters.iter().map(|c| c.text.as_str()).collect();
    let at = all.find(word).unwrap_or_else(|| panic!("no {word} in {all}"));
    let mut passed = 0;
    let found = characters.iter().find(|c| {
        passed += c.text.len();
        passed > at
    });
    found.map(|c| (c.x, c.y)).unwrap()
}

/// A font of EMF, and a text at a place with distances between its characters.
fn font_record(number: i32, height: i32, turn: i32) -> Vec<u8> {
    let mut all = long(82, &[number, height, 0, turn, 0, 400, 0, 0]);
    all.extend("Arial".encode_utf16().chain([0; 27]).flat_map(u16::to_le_bytes));
    all[4] = all.len() as u8;
    [all, long(37, &[number])].concat()
}

fn text_record(x: i32, y: i32, text: &str, advance: i32) -> Vec<u8> {
    let count = text.len() as i32;
    let mut letters: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    letters.resize(letters.len().next_multiple_of(4), 0);
    let after = 76 + letters.len() as i32;
    let mut all = longs(&[84, after + count * 4, 0, 0, 0, 0, 1, 0, 0, x, y, count, 76, 0, 0, 0, 0, 0, after]);
    all.extend(letters);
    all.extend(longs(&vec![advance; count as usize]));
    all
}

#[test]
fn text_has_its_place_and_colour() {
    let file = emf(&[
        long(18, &[1]),
        font_record(1, -10, 0),
        text_record(10, 0, "wide", 20),
        // To the left of the place and above it.
        long(22, &[2 | 24]),
        text_record(90, 60, "right", 5),
        // Upwards.
        long(22, &[24]),
        font_record(2, -10, 900),
        text_record(20, 95, "up", 10),
    ]);
    let document = shown(&file);
    let near = |a: (f32, f32), x: f32| (a.0 - x).abs() < 1.5;
    assert!(near(found(&document, "wide"), 10.0) && near(found(&document, "ide"), 30.0) && near(found(&document, "e"), 70.0));
    assert!(near(found(&document, "right"), 65.0) && near(found(&document, "t"), 85.0));
    let (u, p) = (found(&document, "up"), found(&document, "p"));
    assert!((u.1 - p.1 - 10.0).abs() < 1.5 && (u.0 - p.0).abs() < 1.5, "{u:?} {p:?}");

    // WMF has bytes, and a colour behind the text unless it says otherwise.
    let mut font = short(0x02fb, &[-20, 0, 0, 0, 400, 0, 0, 0]);
    font.extend(b"Arial\0");
    font[0] += 3;
    let records = [
        short(0x020c, &[100, 100]),
        font,
        short(0x012d, &[0]),
        short(0x0201, &[0, 255]),
        short(0x0521, &[3, i16::from_le_bytes([b'n', 0xe4]), i16::from_le_bytes([b'h', 0]), 10, 10]),
    ];
    let file = wmf(&records);
    assert_eq!(shown(&file).page_text(0).slice(0..usize::MAX).trim(), "n\u{e4}h");
    assert_eq!(colors(&file, [(11, 12), (80, 80)]), [BLUE, WHITE]);
    assert_eq!(player::decode(b"\x80\xcf", 204), "\u{20ac}\u{41f}");
}

#[test]
fn packed_files_are_read() {
    let plain = emf(&[brush(1, 0xff), long(43, &[0, 0, 100, 100])]);
    let mut packed = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
    packed.write_all(&plain).unwrap();
    assert_eq!(colors(&packed.finish().unwrap(), [(50, 50)]), [RED]);
}

#[test]
fn only_what_is_inside_is_drawn() {
    let file = read(&emf(&[brush(1, 0), long(43, &[-500, -500, 500, 500])])).unwrap();
    let mut writer = Writer::new(&[]);
    writer.page(100.0, 100.0, |page| file.draw(page, [40.0, 40.0, 20.0, 20.0])).unwrap();
    let page = Document::open(writer.finish().unwrap()).unwrap().render(0, 1.0).unwrap();
    let dark = |x: u32, y: u32| page.rgba[((y * page.width + x) * 4) as usize] < 128;
    assert!(dark(50, 50) && dark(41, 41) && !dark(35, 50) && !dark(50, 65));
}

#[test]
fn damaged_files_do_no_harm() {
    let info = bitmap_info(4, 2, 8, 1, &[0xff, 0xff00]);
    let float = |v: f32| v.to_bits() as i32;
    let large = emf(&[
        brush(1, 0xff),
        font_record(2, 12, 450),
        text_record(10, 10, "some text", 7),
        stretched([0, 0, 50, 50], [0, 0, 4, 2], 0x0088_00c6, &info, &[4, 1, 0, 0, 4, 0, 0, 1]),
        long(36, &[float(2.0), 0, 0, float(2.0), 0, 0, 2]),
        long(33, &[]),
        long(59, &[]),
        long(8, &[0, 0, 0, 0, 2, 6, 3, 3, 0, 0, 9, 0, 9, 9, 1, 1, 5, 1, 5, 5]),
        long(60, &[]),
        long(67, &[3]),
        long(75, &[48, 1, 32, 1, 1, 16, 0, 0, 9, 9, 0, 0, 9, 9]),
        long(47, &[0, 0, 40, 40, 40, 20, 20, 0]),
        long(118, &[0, 0, 0, 0, 2, 1, 0, 0, 0, 0xff00, 0, 100, 40, 0, 0xff00, 0, 1]),
        long(34, &[-1]),
        long(41, &[50, 50, 10, 0, float(270.0)]),
    ]);
    let small = wmf(&[
        short(0x020c, &[100, 100]),
        short(0x06ff, &[0, 6, 0, 0, 24, 1, 2, 0, 0, 9, 9, 2, 0, 9, 1, 8, 2]),
        short(0x012c, &[0]),
        short(0x00f7, &[0x300, 1, 5, 5]),
        short(0x02fc, &[2, 255, 0, 3]),
        short(0x012d, &[2]),
        short(0x0538, &[2, 3, 3, 0, 0, 90, 0, 90, 90, 10, 10, 50, 10, 50, 50]),
        short(0x0a32, &[10, 10, 3, 4, 0, 0, 90, 90, 0x4141, 0x41, 5, 5, 5]),
        short(0x061d, &[0x21, 0xf0, 50, 50, 0, 0]),
    ]);
    let mut writer = Writer::new(&[]);
    let mut try_it = |data: &[u8]| {
        if let Some(file) = read(data) {
            writer.page(100.0, 100.0, |page| file.draw(page, [0.0, 0.0, 100.0, 100.0])).unwrap();
        }
    };
    // The same numbers each time, so that a failure can be found again.
    let mut state = 1u32;
    let mut random = move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize
    };
    for file in [large, small] {
        try_it(&file);
        (0..file.len()).step_by(3).for_each(|end| try_it(&file[..end]));
        for _ in 0..1500 {
            let mut changed = file.clone();
            for _ in 0..=random() % 4 {
                let at = random() % changed.len();
                changed[at] = [0, 1, 0x7f, 0x80, 0xff, random() as u8][random() % 6];
            }
            try_it(&changed);
        }
    }
    try_it(&[]);
    writer.page(10.0, 10.0, |_| {}).unwrap();
    writer.finish().unwrap();
}
