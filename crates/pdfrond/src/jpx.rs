//! Cuts a part out of a JPEG 2000 picture without decoding it, as the decoder can only read all of one.
//!
//! Such a picture is stored as blocks of coefficients, mostly 64 by 64, for each of its steps from coarse to fine. A part whose corners are
//! where blocks begin on all steps can use them as they are. Only the lists of which block has how many bytes are written anew.
//! This knows what large pictures in PDF files are like: a single tile, without subdivisions that would change the order of the blocks.
use std::ops::Range;

/// Pictures that are larger than this have more than one list for each step.
const PRECINCT: usize = 1 << 15;

/// How far coefficients reach, in blocks of the coarsest step. Within this of its edges, a part would look different from the whole.
const REACH: usize = 8;

struct Header<'a> {
    /// The width and height.
    size: (usize, usize),
    components: usize,
    layers: usize,
    /// Which of layers, steps and components comes first.
    order: u8,
    levels: usize,
    /// The size of blocks, as powers of 2.
    block: (u32, u32),
    /// Whether some or all passes over a block end with bytes of their own.
    bypass: bool,
    ends_each: bool,
    /// The parts of the header that stay as they are, and that with the size.
    before: &'a [u8],
    sizes: &'a [u8],
    after: Vec<&'a [u8]>,
    /// All packets, one after the other.
    body: Vec<u8>,
}

fn short(data: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?) as usize)
}

fn long(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// Where the picture itself is in a file, and where the box around it begins if there is one.
fn stream(data: &[u8]) -> Option<(usize, Range<usize>)> {
    if data.starts_with(&[0xFF, 0x4F, 0xFF, 0x51]) {
        return Some((0, 0..data.len()));
    }
    let mut at = 0;
    loop {
        let (length, kind) = (long(data, at)?, data.get(at + 4..at + 8)?);
        let (start, end) = match length {
            0 => (8, data.len()),
            1 => (16, at.checked_add(long(data, at + 12)?).filter(|_| long(data, at + 8) == Some(0))?),
            n => (8, at.checked_add(n)?),
        };
        if kind == b"jp2c" {
            let range = at + start..end.min(data.len());
            return (range.start < range.end).then_some((at, range));
        }
        if end <= at {
            return None;
        }
        at = end;
    }
}

fn header(data: &[u8]) -> Option<Header<'_>> {
    let mut at = 2;
    let (mut sizes, mut coding, mut after) = (None, None, vec![]);
    while short(data, at)? != 0xFF90 {
        let (marker, length) = (short(data, at)?, short(data, at + 2)?);
        let part = data.get(at..at + 2 + length)?;
        match marker {
            0xFF51 => sizes = Some(part),
            0xFF52 => {
                coding = Some(part);
                after.push(part);
            }
            // How it is made finer or coarser for some components only, and the usual remarks.
            0xFF5C | 0xFF5D | 0xFF5E | 0xFF64 => after.push(part),
            // Where parts are, which will be elsewhere.
            0xFF55 | 0xFF57 => {}
            _ => return None,
        }
        at += 2 + length;
    }
    let (sizes, coding) = (sizes?, coding?);
    let [width, height, left, top, wide, high, from_left, from_top] = [6, 10, 14, 18, 22, 26, 30, 34].map(|i| long(sizes, i));
    let (width, height) = (width?, height?);
    let components = short(sizes, 38)?;
    let is_plain = [left, top, from_left, from_top] == [Some(0); 4]
        && wide? >= width
        && high? >= height
        && (1..=8).contains(&components)
        && width.max(height) <= PRECINCT
        && (0..components).all(|c| sizes.get(41 + 3 * c..43 + 3 * c) == Some(&[1, 1]));
    let &[style, order, _, _, _, levels, block_wide, block_high, passes, _] = coding.get(4..14)? else { return None };
    let layers = short(coding, 6)?;
    // No sizes for the lists, and no markers between them.
    if !is_plain || style != 0 || order > 4 || levels > 10 || layers == 0 {
        return None;
    }
    // A damaged file can name any size, and smaller blocks than usual would be too many of them.
    let is_usual = (3..=8).contains(&block_wide) && (3..=8).contains(&block_high) && layers <= 100;
    if !is_usual || (width >> (block_wide + 2)) * (height >> (block_high + 2)) * components > 1 << 21 {
        return None;
    }
    // What the parts of the only tile have.
    let mut body = vec![];
    while short(data, at) == Some(0xFF90) {
        let (tile, length) = (short(data, at + 4)?, long(data, at + 6)?);
        let end = if length == 0 { data.len() } else { at.checked_add(length)?.min(data.len()) };
        let mut inner = at + 12;
        while short(data, inner)? != 0xFF93 {
            if !matches!(short(data, inner)?, 0xFF58 | 0xFF64) {
                return None;
            }
            inner += 2 + short(data, inner + 2)?;
        }
        if tile != 0 || inner + 2 > end {
            return None;
        }
        body.extend(&data[inner + 2..end]);
        at = end;
    }
    Some(Header {
        size: (width, height),
        components,
        layers,
        order,
        levels: levels as usize,
        block: (block_wide as u32 + 2, block_high as u32 + 2),
        bypass: passes & 1 != 0,
        ends_each: passes & 4 != 0,
        before: &data[..2],
        sizes,
        after,
        body,
    })
}

/// Reads bits, where a byte after 0xFF only has seven.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    left: u32,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        if self.left == 0 {
            let after = self.at > 0 && self.data[self.at - 1] == 0xFF;
            self.left = if after { 7 } else { 8 };
            self.data.get(self.at)?;
            self.at += 1;
        }
        self.left -= 1;
        Some((self.data[self.at - 1] >> self.left) as u32 & 1)
    }

    fn bits(&mut self, count: u32) -> Option<u32> {
        (0..count).try_fold(0u32, |n, _| Some(n << 1 | self.bit()?))
    }

    /// Where the bytes after this begin.
    fn end(&self) -> usize {
        self.at + (self.at > 0 && self.data[self.at - 1] == 0xFF) as usize
    }
}

/// The same for writing.
#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    now: u32,
    count: u32,
}

impl Writer {
    fn bit(&mut self, bit: u32) {
        self.now = self.now << 1 | bit & 1;
        self.count += 1;
        let full = if self.out.last() == Some(&0xFF) { 7 } else { 8 };
        if self.count == full {
            self.out.push(self.now as u8);
            (self.now, self.count) = (0, 0);
        }
    }

    fn bits(&mut self, value: u32, count: u32) {
        (0..count).rev().for_each(|i| self.bit(value >> i));
    }

    fn end(mut self) -> Vec<u8> {
        while self.count > 0 {
            self.bit(0);
        }
        if self.out.last() == Some(&0xFF) {
            self.out.push(0);
        }
        self.out
    }
}

/// Numbers of blocks, each step of which has the least of up to four below it. That is how the lists have them.
struct Tree {
    /// The width of each step from the blocks up, and where it begins.
    steps: Vec<(usize, usize)>,
    /// The number so far, and whether that is all of it.
    nodes: Vec<(u32, bool)>,
    /// For writing, what it is.
    values: Vec<u32>,
}

impl Tree {
    fn new(wide: usize, high: usize) -> Tree {
        let (mut steps, mut count) = (vec![], 0);
        let (mut w, mut h) = (wide, high);
        while w * h > 0 {
            steps.push((w, count));
            count += w * h;
            if w * h == 1 {
                break;
            }
            (w, h) = (w.div_ceil(2), h.div_ceil(2));
        }
        Tree { steps, nodes: vec![(0, false); count], values: vec![] }
    }

    fn with(wide: usize, high: usize, blocks: impl Iterator<Item = u32>) -> Tree {
        let mut tree = Tree::new(wide, high);
        tree.values = vec![u32::MAX; tree.nodes.len()];
        for (i, value) in blocks.enumerate() {
            let path: Vec<usize> = tree.path(i % wide, i / wide).collect();
            for node in path {
                tree.values[node] = tree.values[node].min(value);
            }
        }
        tree
    }

    /// The nodes for a block, from the top.
    fn path(&self, x: usize, y: usize) -> impl Iterator<Item = usize> + use<> {
        let steps = self.steps.clone();
        (0..steps.len()).rev().map(move |i| steps[i].1 + (y >> i) * steps[i].0 + (x >> i))
    }

    /// Reads until the number is known or not below `most`.
    fn read(&mut self, x: usize, y: usize, most: u32, bits: &mut Bits) -> Option<u32> {
        let mut least = 0;
        for node in self.path(x, y) {
            let (now, known) = &mut self.nodes[node];
            *now = (*now).max(least);
            while !*known && *now < most {
                if bits.bit()? == 1 { *known = true } else { *now += 1 }
            }
            least = *now;
        }
        Some(least)
    }

    fn write(&mut self, x: usize, y: usize, most: u32, bits: &mut Writer) {
        let mut least = 0;
        for node in self.path(x, y) {
            let (now, known) = &mut self.nodes[node];
            *now = (*now).max(least);
            while !*known && *now < most {
                if self.values[node] <= *now {
                    *known = true;
                    bits.bit(1);
                } else {
                    *now += 1;
                    bits.bit(0);
                }
            }
            least = *now;
        }
    }
}

/// What a layer has of a block.
struct Share {
    layer: usize,
    passes: u32,
    /// By how much its lengths get more bits.
    more: u32,
    /// Its pieces, with how many passes each is for.
    pieces: Vec<(u32, Range<usize>)>,
}

#[derive(Default)]
struct Block {
    /// Planes of bits at the top that are only zeros.
    empty: u32,
    shares: Vec<Share>,
    passes: u32,
    bits: u32,
}

/// The blocks of one step in one direction.
struct Band {
    wide: usize,
    high: usize,
    blocks: Vec<Block>,
    included: Tree,
    empty: Tree,
}

/// The blocks of a band that are in a part.
struct Cut<'a> {
    blocks: Vec<&'a Block>,
    wide: usize,
    included: Tree,
    empty: Tree,
}

impl Header<'_> {
    /// The bands of a step, as how far they are shrunk, and whether they have the differences across and down.
    fn bands(&self, step: usize) -> Vec<(u32, bool, bool)> {
        let by = (self.levels - step.saturating_sub(1).min(self.levels)) as u32;
        if step == 0 { vec![(self.levels as u32, false, false)] } else { vec![(by, true, false), (by, false, true), (by, true, true)] }
    }

    /// The blocks of a band that a part has, across or down. The part begins where blocks begin.
    fn range(&self, (from, to): (usize, usize), by: u32, fine: bool, size: u32) -> Range<usize> {
        let half = if fine && by > 0 { 1usize << (by - 1) } else { 0 };
        let place = |v: usize| v.saturating_sub(half).div_ceil(1 << by);
        let (from, to) = (place(from), place(to));
        if from >= to { 0..0 } else { from >> size..to.div_ceil(1 << size) }
    }

    /// The step, component and layer of each packet.
    fn packets(&self) -> Vec<(usize, usize, usize)> {
        let (steps, components, layers) = (0..=self.levels, 0..self.components, 0..self.layers);
        let mut out = vec![];
        match self.order {
            0 => layers.for_each(|l| steps.clone().for_each(|s| components.clone().for_each(|c| out.push((s, c, l))))),
            1 => steps.for_each(|s| layers.clone().for_each(|l| components.clone().for_each(|c| out.push((s, c, l))))),
            2 => steps.for_each(|s| components.clone().for_each(|c| layers.clone().for_each(|l| out.push((s, c, l))))),
            _ => components.for_each(|c| steps.clone().for_each(|s| layers.clone().for_each(|l| out.push((s, c, l))))),
        }
        out
    }

    /// Which piece of a block a pass belongs to. `share` is how many layers had some of it before.
    fn piece(&self, pass: u32, share: u32) -> u32 {
        match () {
            _ if self.ends_each => pass,
            _ if self.bypass && pass < 10 => 0,
            _ if self.bypass => 1 + 2 * ((pass - 10) / 3) + ((pass - 10) % 3 == 2) as u32,
            _ => share,
        }
    }

    /// How many passes there are in each piece of the next ones.
    fn pieces(&self, before: u32, passes: u32, share: u32) -> Vec<u32> {
        let mut out: Vec<(u32, u32)> = vec![];
        for pass in before..before + passes {
            let piece = self.piece(pass, share);
            match out.last_mut() {
                Some((last, count)) if *last == piece => *count += 1,
                _ => out.push((piece, 1)),
            }
        }
        out.into_iter().map(|p| p.1).collect()
    }

    /// All blocks, by step and component.
    fn read(&self) -> Option<Vec<Vec<Vec<Band>>>> {
        let (width, height) = self.size;
        let band = |(by, across, down): (u32, bool, bool)| {
            let wide = self.range((0, width), by, across, self.block.0).len();
            let high = self.range((0, height), by, down, self.block.1).len();
            let count = if wide * high == 0 { 0 } else { wide * high };
            let blocks = (0..count).map(|_| Block { bits: 3, ..Default::default() }).collect();
            Band { wide, high, blocks, included: Tree::new(wide, high), empty: Tree::new(wide, high) }
        };
        let step = |s: usize| (0..self.components).map(|_| self.bands(s).into_iter().map(band).collect()).collect();
        let mut all: Vec<Vec<Vec<Band>>> = (0..=self.levels).map(step).collect();
        let mut at = 0;
        for (step, component, layer) in self.packets() {
            // Some files lack the end, and still show.
            if at >= self.body.len() {
                break;
            }
            let mut bits = Bits { data: &self.body[at..], at: 0, left: 0 };
            let bands = &mut all[step][component];
            let mut lengths: Vec<(usize, usize, Vec<(u32, usize)>)> = vec![];
            if bits.bit()? == 1 {
                for (b, band) in bands.iter_mut().enumerate() {
                    for i in 0..band.blocks.len() {
                        let (x, y) = (i % band.wide, i / band.wide);
                        let block = &mut band.blocks[i];
                        let is_first = block.shares.is_empty();
                        let is_there = if is_first {
                            band.included.read(x, y, layer as u32 + 1, &mut bits)? <= layer as u32
                        } else {
                            bits.bit()? == 1
                        };
                        if !is_there {
                            continue;
                        }
                        if is_first {
                            block.empty = band.empty.read(x, y, 64, &mut bits)?;
                        }
                        let passes = read_passes(&mut bits)?;
                        let mut more = 0;
                        while bits.bit()? == 1 {
                            more += 1;
                        }
                        block.bits += more;
                        if block.passes + passes > 200 || block.bits > 24 {
                            return None;
                        }
                        let pieces = self.pieces(block.passes, passes, block.shares.len() as u32);
                        let mut found = vec![];
                        for count in pieces {
                            found.push((count, bits.bits(block.bits + count.ilog2())? as usize));
                        }
                        block.passes += passes;
                        block.shares.push(Share { layer, passes, more, pieces: vec![] });
                        lengths.push((b, i, found));
                    }
                }
            }
            at += bits.end();
            for (b, i, found) in lengths {
                let share = bands[b].blocks[i].shares.last_mut()?;
                for (count, length) in found {
                    let end = at.checked_add(length)?;
                    share.pieces.push((count, at..end.min(self.body.len())));
                    at = end;
                }
            }
        }
        Some(all)
    }

    /// The blocks of a part, with new lists.
    fn cut<'a>(&self, step: usize, bands: &'a [Band], part: [usize; 4]) -> Vec<Cut<'a>> {
        let cut = |(band, (by, across, down)): (&'a Band, (u32, bool, bool))| {
            let xs = self.range((part[0], part[2]), by, across, self.block.0);
            let ys = self.range((part[1], part[3]), by, down, self.block.1);
            let (xs, ys) = (xs.start.min(band.wide)..xs.end.min(band.wide), ys.start.min(band.high)..ys.end.min(band.high));
            let blocks: Vec<&Block> = ys.clone().flat_map(|y| xs.clone().map(move |x| &band.blocks[y * band.wide + x])).collect();
            let first = blocks.iter().map(|b| b.shares.first().map_or(self.layers as u32, |s| s.layer as u32));
            // Those without a number must not count as the least of several.
            let empty = blocks.iter().map(|b| if b.shares.is_empty() { u32::MAX } else { b.empty });
            Cut { wide: xs.len(), included: Tree::with(xs.len(), ys.len(), first), empty: Tree::with(xs.len(), ys.len(), empty), blocks }
        };
        bands.iter().zip(self.bands(step)).map(cut).collect()
    }

    fn write<'a>(&self, all: &'a [Vec<Vec<Band>>], part: [usize; 4]) -> Vec<u8> {
        let cut = |(step, components): (usize, &'a Vec<Vec<Band>>)| components.iter().map(|bands| self.cut(step, bands, part)).collect();
        let mut parts: Vec<Vec<Vec<Cut>>> = all.iter().enumerate().map(cut).collect();
        let mut out = vec![];
        for (step, component, layer) in self.packets() {
            let bands = &mut parts[step][component];
            let share_of = |block: &Block| block.shares.iter().position(|s| s.layer == layer);
            let mut bits = Writer::default();
            let any = bands.iter().any(|b| b.blocks.iter().any(|b| share_of(b).is_some()));
            bits.bit(any as u32);
            if any {
                for Cut { blocks, wide, included, empty } in bands.iter_mut() {
                    for (i, block) in blocks.iter().enumerate() {
                        let (x, y) = (i % *wide, i / *wide);
                        let share = share_of(block);
                        if block.shares.first().is_none_or(|s| s.layer >= layer) {
                            included.write(x, y, layer as u32 + 1, &mut bits);
                        } else {
                            bits.bit(share.is_some() as u32);
                        }
                        let Some(nth) = share else { continue };
                        if nth == 0 {
                            empty.write(x, y, u32::MAX, &mut bits);
                        }
                        let share = &block.shares[nth];
                        write_passes(share.passes, &mut bits);
                        bits.bits((1 << share.more) - 1, share.more);
                        bits.bit(0);
                        let size = 3 + block.shares[..=nth].iter().map(|s| s.more).sum::<u32>();
                        for (count, range) in &share.pieces {
                            bits.bits(range.len() as u32, size + count.ilog2());
                        }
                    }
                }
            }
            out.extend(bits.end());
            for block in bands.iter().flat_map(|b| &b.blocks) {
                let share = share_of(block).map(|nth| &block.shares[nth]);
                share.into_iter().flat_map(|s| &s.pieces).for_each(|(_, range)| out.extend(self.body.get(range.clone()).unwrap_or_default()));
            }
        }
        out
    }
}

/// How many passes a layer has, where small numbers take fewer bits.
fn read_passes(bits: &mut Bits) -> Option<u32> {
    if bits.bit()? == 0 {
        return Some(1);
    }
    if bits.bit()? == 0 {
        return Some(2);
    }
    Some(match bits.bits(2)? {
        3 => match bits.bits(5)? {
            31 => 37 + bits.bits(7)?,
            n => 6 + n,
        },
        n => 3 + n,
    })
}

fn write_passes(passes: u32, bits: &mut Writer) {
    match passes {
        1 => bits.bit(0),
        2 => bits.bits(0b10, 2),
        3..=5 => bits.bits(0b1100 | (passes - 3), 4),
        6..=36 => bits.bits(0b1111 << 5 | (passes - 6), 9),
        _ => bits.bits(0b1_1111_1111 << 7 | (passes - 37), 16),
    }
}

/// The width and height, of pictures that parts can be cut out of.
pub fn size(data: &[u8]) -> Option<(usize, usize)> {
    Some(header(&data[stream(data)?.1])?.size)
}

/// The part of a picture that can be cut out for `wanted`: from the left, the top, to the right and to the bottom, in pixels. It is
/// larger, as it begins and ends with whole blocks, and so that its edges are not seen. None if the picture is stored in another way, or if that
/// would be nearly all of it.
pub fn place(data: &[u8], wanted: [usize; 4]) -> Option<[usize; 4]> {
    let header = header(&data[stream(data)?.1])?;
    let (width, height) = header.size;
    let steps = [header.block.0, header.block.1].map(|b| 1usize.checked_shl(b + header.levels as u32).unwrap_or(usize::MAX));
    let reach = REACH.checked_shl(header.levels as u32)?;
    let from = |v: usize, step: usize| v.saturating_sub(reach) / step * step;
    let to = |v: usize, step: usize, most: usize| (v + reach).div_ceil(step).saturating_mul(step).min(most);
    let place = [from(wanted[0], steps[0]), from(wanted[1], steps[1]), to(wanted[2], steps[0], width), to(wanted[3], steps[1], height)];
    let (wide, high) = (place[2].checked_sub(place[0])?, place[3].checked_sub(place[1])?);
    (wide * high > 0 && wide * high <= width * height / 4 * 3).then_some(place)
}

/// A picture with only a part of another, which `place` has to have given.
pub fn cut(data: &[u8], place: [usize; 4]) -> Option<Vec<u8>> {
    let (outer, range) = stream(data)?;
    let header = header(&data[range])?;
    let (wide, high) = (place[2].checked_sub(place[0])?, place[3].checked_sub(place[1])?);
    let body = header.write(&header.read()?, place);

    let mut sizes = header.sizes.to_vec();
    // The end, the beginning, and the same for the only tile.
    for (at, value) in [(6, place[2]), (10, place[3]), (14, place[0]), (18, place[1]), (22, wide), (26, high), (30, place[0]), (34, place[1])] {
        sizes[at..at + 4].copy_from_slice(&(value as u32).to_be_bytes());
    }
    let mut stream = [header.before, &sizes].concat();
    header.after.iter().for_each(|part| stream.extend(*part));
    stream.extend([0xFF, 0x90, 0, 10, 0, 0]);
    stream.extend((body.len() as u32 + 14).to_be_bytes());
    stream.extend([0, 1, 0xFF, 0x93]);
    stream.extend(body);
    stream.extend([0xFF, 0xD9]);
    if outer == 0 {
        return Some(stream);
    }
    // With what the file says about its colours.
    let mut out = data[..outer].to_vec();
    if let Some(at) = out.windows(4).position(|w| w == b"ihdr").filter(|at| at + 12 <= out.len()) {
        out[at + 4..at + 8].copy_from_slice(&(high as u32).to_be_bytes());
        out[at + 8..at + 12].copy_from_slice(&(wide as u32).to_be_bytes());
    }
    out.extend((stream.len() as u32 + 8).to_be_bytes());
    out.extend(b"jp2c");
    out.extend(stream);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hayro_jpeg2000::{DecodeSettings, Image};

    /// The pixels of a picture that is this many times smaller.
    fn decoded(data: &[u8], smaller: u32) -> (usize, usize, Vec<u8>) {
        let size = |i: &Image| (i.width(), i.height());
        let (w, h) = size(&Image::new(data, &DecodeSettings::default()).unwrap());
        let settings = DecodeSettings { target_resolution: Some((w / smaller, h / smaller)), ..Default::default() };
        let image = Image::new(data, &settings).unwrap();
        let mut context = Default::default();
        let pixels = image.decode(&mut context).unwrap().data_u8().unwrap();
        (image.width() as usize, image.height() as usize, pixels)
    }

    #[test]
    fn numbers_come_back_from_a_tree() {
        let values = [3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9];
        let mut tree = Tree::with(5, 3, values.into_iter());
        let mut bits = Writer::default();
        for most in 1..=10 {
            (0..15).for_each(|i| tree.write(i % 5, i / 5, most, &mut bits));
        }
        let data = bits.end();
        let (mut tree, mut bits) = (Tree::new(5, 3), Bits { data: &data, at: 0, left: 0 });
        for most in 1..=10 {
            for (i, value) in values.iter().enumerate() {
                assert_eq!(tree.read(i % 5, i / 5, most, &mut bits), Some((*value).min(most)));
            }
        }
    }

    #[test]
    fn passes_come_back() {
        let mut bits = Writer::default();
        (1..=164).for_each(|n| write_passes(n, &mut bits));
        let data = bits.end();
        let mut bits = Bits { data: &data, at: 0, left: 0 };
        assert!((1..=164).all(|n| read_passes(&mut bits) == Some(n)));
    }

    /// The largest picture of the corpus with some of its bytes changed. Whatever comes of it, it must not take the app down.
    #[test]
    fn damage_does_no_harm() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/pdfjs/issue19517.pdf");
        let Ok(file) = std::fs::read(file) else { return };
        let start = file.windows(4).position(|w| w == [0xFF, 0x4F, 0xFF, 0x51]).unwrap();
        let data = &file[start..start + (1 << 20)];
        let mut random = 1u32;
        let mut next = |most: usize| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (random >> 8) as usize % most
        };
        for i in 0..300 {
            let mut bad = data.to_vec();
            for _ in 0..1 + next(8) {
                let at = next(if i % 2 == 0 { 200 } else { bad.len() });
                bad[at] = next(256) as u8;
            }
            if let Some(place) = place(&bad, [3000, 3000, 5000, 5000]) {
                let _ = cut(&bad, place);
            }
        }
    }

    /// The largest picture of the corpus, if it is there.
    #[test]
    fn a_part_looks_like_that_part() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/pdfjs/issue19517.pdf");
        let Ok(file) = std::fs::read(file) else { return };
        let start = file.windows(4).position(|w| w == [0xFF, 0x4F, 0xFF, 0x51]).unwrap();
        let end = start + file[start..].windows(9).position(|w| w == b"endstream").unwrap();
        let data = &file[start..end];
        const SMALLER: usize = 8;
        let (width, _, whole) = decoded(data, SMALLER as u32);
        for wanted in [[0, 0, 800, 800], [6000, 8000, 7600, 8800], [12000, 16000, 12608, 16800]] {
            let place = place(data, wanted).unwrap();
            let ([left, top, right, bottom], cut) = (place, cut(data, place).unwrap());
            assert!(left <= wanted[0] && top <= wanted[1] && right >= wanted[2] && bottom >= wanted[3]);
            let (w, h, pixels) = decoded(&cut, SMALLER as u32);
            assert_eq!((w, h), ((right - left).div_ceil(SMALLER), (bottom - top).div_ceil(SMALLER)));
            let row = |all: &[u8], x: usize, y: usize, wide: usize| {
                let at = (y * wide + x) * 4;
                all[at..at + (wanted[2] - wanted[0]) / SMALLER * 4].to_vec()
            };
            let mut seen = 0;
            for y in wanted[1] / SMALLER..wanted[3] / SMALLER {
                let a = row(&whole, wanted[0] / SMALLER, y, width);
                assert_eq!(a, row(&pixels, (wanted[0] - left) / SMALLER, y - top / SMALLER, w), "{wanted:?} {y}");
                seen += a.iter().filter(|v| **v != a[0]).count();
            }
            println!("{wanted:?}: {} bytes, {seen} differ from the first", cut.len());
        }
    }
}
