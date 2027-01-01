//! A picture without what nobody sees in it: where and when a photo was taken, with which camera, who made it, comments, and smaller pictures inside.
//!
//! A copy goes to others, and whoever copies a note does not think of that. The picture looks the same: what draws it is taken over byte by byte, with its
//! colours, its transparency and how it moves, and so is the side that is up. For that, there is a block with nothing but this in place of the one of the camera.
//!
//! **Only what is known stays**, so a new kind of block is gone before anybody knows of it. A picture is none here if it cannot be read
//! for sure, from the first to the last byte that counts. What is behind its end is gone too.
//!
//! **Not found:** what is in the picture itself, such as a watermark, and what somebody hides in the data that draws it. A colour profile stays as it is.

use std::ops::Range;

/// `kind` is that of [`picture`](super::picture). None if it cannot be read for sure. The result can be longer by some bytes.
pub(super) fn without_details(kind: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    match kind {
        "image/jpeg" => jpeg(bytes),
        "image/png" => png(bytes),
        "image/gif" => gif(bytes),
        "image/webp" => webp(bytes),
        "image/bmp" => bmp(bytes),
        "image/avif" => avif(bytes),
        _ => None,
    }
}

/// What is still to be read.
#[derive(Clone, Copy)]
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn byte(&mut self) -> Option<u8> {
        self.array().map(|[it]| it)
    }

    fn two(&mut self) -> Option<usize> {
        self.array().map(|it| usize::from(u16::from_be_bytes(it)))
    }

    fn four(&mut self) -> Option<usize> {
        usize::try_from(u32::from_be_bytes(self.array()?)).ok()
    }

    /// The same, with the last byte first.
    fn four_little(&mut self) -> Option<usize> {
        usize::try_from(u32::from_le_bytes(self.array()?)).ok()
    }

    fn two_little(&mut self) -> Option<usize> {
        self.array().map(|it| usize::from(u16::from_le_bytes(it)))
    }

    /// A number of so many bytes, up to 8.
    fn number(&mut self, length: usize) -> Option<usize> {
        let bytes = self.take(length)?;
        let all = bytes.iter().fold(0, |all, it| all << 8 | u64::from(*it));
        usize::try_from(all).ok()
    }
}

// What a camera says.

/// Which side is up, as a number up to 8. With 1, or if a browser would not find it, the picture is as it is.
///
/// None if it is there twice with different numbers, as nobody can say then which one counts.
fn orientation(tiff: &[u8]) -> Option<u8> {
    let find = || -> Option<Vec<u8>> {
        let mut head = Bytes(tiff);
        let is_little = match head.array()? {
            [b'I', b'I', 42, 0] => true,
            [b'M', b'M', 0, 42] => false,
            _ => return None,
        };
        let two = |it: &mut Bytes| if is_little { it.two_little() } else { it.two() };
        let four = |it: &mut Bytes| {
            if is_little {
                it.four_little()
            } else {
                it.four()
            }
        };
        let mut list = Bytes(tiff.get(four(&mut head)?..)?);
        let mut found = Vec::new();
        for _ in 0..two(&mut list)? {
            let Some(entry) = list.take(12) else { break };
            let mut entry = Bytes(entry);
            let is_it = (two(&mut entry), two(&mut entry), four(&mut entry))
                == (Some(0x112), Some(3), Some(1));
            let number = two(&mut entry).and_then(|it| u8::try_from(it).ok());
            found.extend(number.filter(|it| is_it && (1..=8).contains(it)));
        }
        Some(found)
    };
    let found = find().unwrap_or_default();
    let first = found.first().copied().unwrap_or(1);
    found.iter().all(|it| *it == first).then_some(first)
}

/// A block of a camera that says nothing else.
fn only_orientation(orientation: u8) -> [u8; 26] {
    let mut block = *b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\0\0\0\0\0\0\0";
    if let Some(it) = block.get_mut(19) {
        *it = orientation;
    }
    block
}

/// What a file says of the side that is up, in one or more blocks.
#[derive(Default)]
struct Up(Option<u8>);

impl Up {
    /// What is to be written in place of the block, if anything. None if it says something else than one before it.
    fn read(&mut self, tiff: &[u8]) -> Option<Option<[u8; 26]>> {
        let is_first = self.0.is_none();
        let it = orientation(tiff)?;
        if *self.0.get_or_insert(it) != it {
            return None;
        }
        Some((is_first && it != 1).then(|| only_orientation(it)))
    }
}

/// The colour profile, without what is behind its end. Nothing if it is none, as no browser takes it then.
fn profile(bytes: &[u8]) -> Option<&[u8]> {
    let length = Bytes(bytes).four()?;
    let is_one = length >= 132 && bytes.get(36..40) == Some(b"acsp");
    bytes.get(..length).filter(|_| is_one)
}

// JPEG

const EXIF: &[u8] = b"Exif\0\0";
const PROFILE: &[u8] = b"ICC_PROFILE\0";

fn jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut rest = Bytes(bytes.strip_prefix(b"\xff\xd8")?);
    let mut bare = Vec::with_capacity(bytes.len());
    bare.extend(b"\xff\xd8");
    let mut up = Up::default();
    // The parts of the profile with their numbers, and where the first of them was.
    let mut parts: Vec<(u8, u8, &[u8])> = Vec::new();
    let mut place = 0;
    let (mut has_frame, mut has_scan) = (false, false);
    // Browsers show one without an end too.
    while !has_scan || !rest.0.is_empty() {
        if rest.byte()? != 0xff {
            return None;
        }
        let mut marker = rest.byte()?;
        while marker == 0xff {
            marker = rest.byte()?;
        }
        if marker == 0xd9 {
            break;
        }
        let length = rest.two()?.checked_sub(2)?;
        let content = rest.take(length)?;
        let mut keep = |content: &[u8]| {
            bare.extend([0xff, marker]);
            // None is longer than the one that it was made from, but for one of 34 bytes.
            bare.extend(
                u16::try_from(content.len() + 2)
                    .unwrap_or_default()
                    .to_be_bytes(),
            );
            bare.extend(content);
        };
        match marker {
            // Browsers know no other ways to draw.
            0xc0..=0xc2 => {
                let parts = usize::from(*content.get(5)?);
                if has_frame || content.len() != 6 + 3 * parts {
                    return None;
                }
                has_frame = true;
                keep(content);
            }
            0xc4 | 0xdb => keep(content),
            0xdd if content.len() == 2 => keep(content),
            0xda => {
                let parts = usize::from(*content.first()?);
                if !has_frame || content.len() != 4 + 2 * parts {
                    return None;
                }
                has_scan = true;
                keep(content);
                bare.extend(rest.take(length_of_scan(rest.0))?);
            }
            // The last two numbers are for a small picture behind them.
            0xe0 => {
                if let Some(head) = content.get(..12).filter(|it| it.starts_with(b"JFIF\0")) {
                    keep(&[head, &[0, 0]].concat());
                }
            }
            0xe1 => {
                if let Some(tiff) = content.strip_prefix(EXIF) {
                    if let Some(block) = up.read(tiff)? {
                        keep(&[EXIF, &block].concat());
                    }
                }
            }
            0xe2 => {
                if let Some([number, count, part @ ..]) = content.strip_prefix(PROFILE) {
                    if parts.is_empty() {
                        place = bare.len();
                    }
                    parts.push((*number, *count, part));
                }
            }
            // It says which colours the numbers mean.
            0xee => {
                if let Some(head) = content.get(..12).filter(|it| it.starts_with(b"Adobe")) {
                    keep(head);
                }
            }
            0xe3..=0xef | 0xfe => {}
            _ => return None,
        }
    }
    if !has_scan {
        return None;
    }
    bare.extend(b"\xff\xd9");
    if let Some(whole) = profile_of(parts) {
        let parts = whole.chunks(65_000);
        let count = u8::try_from(parts.len()).ok()?;
        let mut segments = Vec::with_capacity(whole.len() + 20 * parts.len());
        for (number, part) in (1..=count).zip(parts) {
            let length = u16::try_from(2 + PROFILE.len() + 2 + part.len()).ok()?;
            segments.extend(b"\xff\xe2");
            segments.extend(length.to_be_bytes());
            segments.extend(PROFILE);
            segments.extend([number, count]);
            segments.extend(part);
        }
        bare.splice(place..place, segments);
    }
    Some(bare)
}

/// Nothing if a part is missing or there twice.
fn profile_of(mut parts: Vec<(u8, u8, &[u8])>) -> Option<Vec<u8>> {
    parts.sort_by_key(|(number, _, _)| *number);
    let is_whole = (1..=parts.len())
        .zip(&parts)
        .all(|(at, (number, count, _))| {
            usize::from(*number) == at && usize::from(*count) == parts.len()
        });
    let whole = parts.iter().flat_map(|(_, _, part)| *part).copied();
    let whole: Vec<u8> = whole.collect();
    profile(&whole).filter(|_| is_whole).map(<[u8]>::to_vec)
}

/// Up to the next marker that is not one of the data itself, or all.
fn length_of_scan(bytes: &[u8]) -> usize {
    let is_end = |two: &[u8]| matches!(two, [0xff, 1..=0xcf | 0xd8..=0xfe]);
    bytes.windows(2).position(is_end).unwrap_or(bytes.len())
}

// PNG

fn png(bytes: &[u8]) -> Option<Vec<u8>> {
    const START: &[u8] = b"\x89PNG\r\n\x1a\n";
    let mut rest = Bytes(bytes.strip_prefix(START)?);
    let mut bare = Vec::with_capacity(bytes.len());
    bare.extend(START);
    let mut up = Up::default();
    let (mut is_first, mut has_data) = (true, false);
    loop {
        let whole = rest.0;
        let length = rest.four()?;
        let kind: [u8; 4] = rest.array()?;
        let content = rest.take(length)?;
        // A browser leaves out what is broken, but for the picture itself.
        let is_right = u32::from_be_bytes(rest.array()?) == sum([&kind[..], content]);
        if is_first != (&kind == b"IHDR") {
            return None;
        }
        is_first = false;
        let is_known = match &kind {
            b"IHDR" => length == 13,
            b"PLTE" | b"tRNS" => length <= 768,
            b"IDAT" => {
                has_data = true;
                true
            }
            b"IEND" => length == 0,
            b"gAMA" | b"sBIT" | b"bKGD" => length <= 6,
            b"cHRM" => length == 32,
            b"sRGB" => length == 1,
            b"cICP" => length == 4,
            b"mDCV" => length == 24,
            b"cLLI" | b"acTL" => length == 8,
            b"pHYs" => length == 9,
            b"fcTL" => length == 26,
            b"fdAT" => length >= 4,
            b"iCCP" => {
                // It has a name, which can be anything.
                let name = content.iter().take(80).position(|it| *it == 0);
                let packed = name.and_then(|it| content.get(it + 1..));
                if let Some(packed) = packed.filter(|_| is_right) {
                    push_chunk(&mut bare, kind, &[b"ICC profile\0", packed].concat())?;
                }
                continue;
            }
            b"eXIf" => {
                if is_right && let Some(block) = up.read(content)? {
                    push_chunk(&mut bare, kind, &block)?;
                }
                continue;
            }
            // The first letter is small if a browser can draw the picture without it.
            [first, ..] if first.is_ascii_lowercase() => continue,
            _ => false,
        };
        if !is_known {
            return None;
        }
        bare.extend(whole.get(..length + 12)?);
        if &kind == b"IEND" {
            return has_data.then_some(bare);
        }
    }
}

fn push_chunk(bare: &mut Vec<u8>, kind: [u8; 4], content: &[u8]) -> Option<()> {
    bare.extend(u32::try_from(content.len()).ok()?.to_be_bytes());
    bare.extend(kind);
    bare.extend(content);
    bare.extend(sum([&kind[..], content]).to_be_bytes());
    Some(())
}

/// The CRC-32 of a PNG.
fn sum(parts: [&[u8]; 2]) -> u32 {
    let bytes = parts.into_iter().flatten();
    !bytes.fold(!0, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 * (sum & 1))
        })
    })
}

// GIF

fn gif(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut rest = Bytes(bytes);
    let mut bare = Vec::with_capacity(bytes.len());
    let head = rest.take(13)?;
    bare.extend(head);
    bare.extend(rest.take(colours_of(*head.get(10)?))?);
    let mut has_picture = false;
    loop {
        let whole = rest.0;
        match rest.byte() {
            // Browsers show one without an end too.
            None | Some(0x3b) if has_picture => {
                bare.push(0x3b);
                return Some(bare);
            }
            Some(0x2c) => {
                let place = rest.take(9)?;
                rest.take(colours_of(*place.get(8)?))?;
                rest.byte()?;
                blocks(&mut rest)?;
                bare.extend(whole.get(..whole.len() - rest.0.len())?);
                has_picture = true;
            }
            Some(0x21) => match rest.byte()? {
                // How long it is shown, and what is transparent.
                0xf9 => {
                    if blocks(&mut rest)?.len() != 6 {
                        return None;
                    }
                    bare.extend(whole.get(..8)?);
                }
                // How often it runs. All others are for some program only.
                0xff => {
                    let all = blocks(&mut rest)?;
                    let name = all.get(1..12)?;
                    let is_known = name == b"NETSCAPE2.0" || name == b"ANIMEXTS1.0";
                    if let Some([3, 1, low, high]) = all.get(12..16).filter(|_| is_known) {
                        bare.extend(b"\x21\xff\x0b");
                        bare.extend(name);
                        bare.extend([3, 1, *low, *high, 0]);
                    }
                }
                // Text that is drawn over it, which no browser does.
                0x01 => return None,
                _ => {
                    blocks(&mut rest)?;
                }
            },
            _ => return None,
        }
    }
}

/// How long the list of colours is, by the byte that says so.
fn colours_of(flags: u8) -> usize {
    match flags & 0x80 {
        0 => 0,
        _ => 6 << (flags & 7),
    }
}

/// Up to the one that is empty.
fn blocks<'a>(rest: &mut Bytes<'a>) -> Option<&'a [u8]> {
    let whole = rest.0;
    loop {
        let length = rest.byte()?;
        rest.take(usize::from(length))?;
        if length == 0 {
            return whole.get(..whole.len() - rest.0.len());
        }
    }
}

// WebP

fn webp(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut file = Bytes(bytes);
    file.take(4)?;
    let length = file.four_little()?;
    let mut rest = Bytes(file.take(length)?);
    rest.take(4)?;
    let mut bare = b"RIFF\0\0\0\0WEBP".to_vec();
    let (kind, content) = riff_chunk(&mut rest)?;
    match &kind {
        b"VP8 " | b"VP8L" => push_riff(&mut bare, kind, content)?,
        b"VP8X" => {
            let [flags, _, _, _, size @ ..] = content else {
                return None;
            };
            if size.len() != 6 {
                return None;
            }
            push_riff(&mut bare, kind, content)?;
            // Whether it moves and is transparent.
            let mut flags = flags & 0x12;
            let mut up = Up::default();
            let mut has_picture = false;
            while !rest.0.is_empty() {
                let (kind, content) = riff_chunk(&mut rest)?;
                match &kind {
                    b"VP8 " | b"VP8L" => {
                        has_picture = true;
                        push_riff(&mut bare, kind, content)?;
                    }
                    b"ALPH" => push_riff(&mut bare, kind, content)?,
                    b"ANIM" if content.len() == 6 => push_riff(&mut bare, kind, content)?,
                    b"ANMF" => {
                        has_picture = true;
                        let mut inside = Bytes(content);
                        let mut frame = inside.take(16)?.to_vec();
                        while !inside.0.is_empty() {
                            let (kind, content) = riff_chunk(&mut inside)?;
                            if matches!(&kind, b"VP8 " | b"VP8L" | b"ALPH") {
                                push_riff(&mut frame, kind, content)?;
                            }
                        }
                        push_riff(&mut bare, kind, &frame)?;
                    }
                    b"ICCP" => {
                        if let Some(profile) = profile(content) {
                            flags |= 0x20;
                            push_riff(&mut bare, kind, profile)?;
                        }
                    }
                    b"EXIF" => {
                        let tiff = content.strip_prefix(EXIF);
                        if let Some(block) = up.read(tiff.unwrap_or(content))? {
                            flags |= 0x08;
                            let start = if tiff.is_some() { EXIF } else { &[] };
                            push_riff(&mut bare, kind, &[start, &block].concat())?;
                        }
                    }
                    _ => {}
                }
            }
            if !has_picture {
                return None;
            }
            bare.get_mut(20..24)?.copy_from_slice(&[flags, 0, 0, 0]);
        }
        _ => return None,
    }
    let length = u32::try_from(bare.len() - 8).ok()?;
    bare.get_mut(4..8)?.copy_from_slice(&length.to_le_bytes());
    Some(bare)
}

fn riff_chunk<'a>(rest: &mut Bytes<'a>) -> Option<([u8; 4], &'a [u8])> {
    let kind = rest.array()?;
    let length = rest.four_little()?;
    let content = rest.take(length)?;
    // One of an odd length has a byte behind it, which can be missing at the end.
    if length % 2 == 1 && !rest.0.is_empty() {
        rest.byte()?;
    }
    Some((kind, content))
}

fn push_riff(bare: &mut Vec<u8>, kind: [u8; 4], content: &[u8]) -> Option<()> {
    bare.extend(kind);
    bare.extend(u32::try_from(content.len()).ok()?.to_le_bytes());
    bare.extend(content);
    if content.len() % 2 == 1 {
        bare.push(0);
    }
    Some(())
}

// BMP

fn bmp(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut rest = Bytes(bytes);
    rest.take(10)?;
    let start = rest.four_little()?;
    let head = rest.four_little()?;
    let (width, height, bits, way);
    let mut used = 0;
    if head == 12 {
        (width, height) = (rest.two_little()?, rest.two_little()?);
        rest.take(2)?;
        (bits, way) = (rest.two_little()?, 0);
    } else if matches!(head, 40 | 52 | 56 | 108 | 124) {
        width = rest.four_little()?;
        // Below nothing if it goes from the top to the bottom.
        let signed = i32::from_le_bytes(rest.array()?);
        height = usize::try_from(signed.unsigned_abs()).ok()?;
        rest.take(2)?;
        (bits, way) = (rest.two_little()?, rest.four_little()?);
        let length = rest.four_little()?;
        rest.take(8)?;
        used = rest.four_little()?;
        rest.take(4)?;
        // With a profile of its own, or the path of one on the computer that it is from.
        let space = bytes.get(14 + 56..14 + 60);
        if head == 124 && matches!(space, Some(b"LINK" | b"KNIL" | b"MBED" | b"DEBM")) {
            return None;
        }
        if matches!(way, 1 | 2) {
            return cut_bmp(bytes, head, (bits, used, 0), start, length);
        }
    } else {
        return None;
    }
    let masks = match (way, head) {
        (0, _) => 0,
        (3, 40) => 12,
        (6, 40) => 16,
        (3 | 6, _) => 0,
        _ => return None,
    };
    let row = width.checked_mul(bits)?.div_ceil(32).checked_mul(4)?;
    let length = row.checked_mul(height)?;
    cut_bmp(bytes, head, (bits, used, masks), start, length)
}

/// With nothing between its head and the picture, nor behind that.
fn cut_bmp(
    bytes: &[u8],
    head: usize,
    (bits, used, masks): (usize, usize, usize),
    start: usize,
    length: usize,
) -> Option<Vec<u8>> {
    let most = match bits {
        1 | 2 | 4 | 8 => 1 << bits,
        // The colours are in the picture itself then.
        16 | 24 | 32 => 0,
        _ => return None,
    };
    let count = if used == 0 { most } else { used.min(most) };
    let colours = count * if head == 12 { 3 } else { 4 };
    let end = 14 + head + masks + colours;
    if length == 0 || end > start {
        return None;
    }
    let mut bare = bytes.get(..start.checked_add(length)?)?.to_vec();
    bare.get_mut(6..10)?.fill(0);
    bare.get_mut(end..start)?.fill(0);
    if head == 124 {
        // Where its profile would be.
        bare.get_mut(14 + 112..14 + 124)?.fill(0);
    }
    let whole = u32::try_from(bare.len()).ok()?;
    bare.get_mut(2..6)?.copy_from_slice(&whole.to_le_bytes());
    Some(bare)
}

// AVIF

/// Of a file of boxes in boxes. All by its places in the file.
struct Part {
    kind: [u8; 4],
    start: usize,
    /// Where its content begins.
    body: usize,
    end: usize,
}

impl Part {
    fn body<'a>(&self, bytes: &'a [u8]) -> Option<Bytes<'a>> {
        bytes.get(self.body..self.end).map(Bytes)
    }

    /// Makes one of it that says nothing, and that all programs skip.
    fn blank(&self, bare: &mut [u8]) -> Option<()> {
        bare.get_mut(self.start + 4..self.start + 8)?
            .copy_from_slice(b"free");
        bare.get_mut(self.body..self.end)?.fill(0);
        Some(())
    }
}

/// How many boxes in one another, items, parts of these, or references there may be. A photo has some dozen.
const MOST_BOXES: usize = 2_000;

fn boxes(bytes: &[u8], place: Range<usize>) -> Option<Vec<Part>> {
    let mut all = Vec::new();
    let mut at = place.start;
    while at < place.end {
        let mut head = Bytes(bytes.get(at..place.end)?);
        let whole = head.0.len();
        let mut length = head.four()?;
        let kind = head.array()?;
        match length {
            0 => length = whole,
            1 => length = head.number(8)?,
            _ => {}
        }
        let body = at + (whole - head.0.len());
        let end = at.checked_add(length)?;
        if end < body || end > place.end || all.len() >= MOST_BOXES {
            return None;
        }
        all.push(Part {
            kind,
            start: at,
            body,
            end,
        });
        at = end;
    }
    Some(all)
}

/// Where an item is: in the box for that, or in the file. And its parts there.
struct Item {
    id: usize,
    is_in_box: bool,
    parts: Vec<Range<usize>>,
}

/// All stays at its place, as the file says itself where that is. So what goes is only made empty.
fn avif(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut bare = bytes.to_vec();
    let mut meta = None;
    let mut data = Vec::new();
    for (at, it) in boxes(bytes, 0..bytes.len())?.into_iter().enumerate() {
        match &it.kind {
            b"ftyp" if at == 0 && (it.end - it.body) % 4 == 0 => {}
            b"meta" if meta.is_none() => meta = Some(it),
            b"mdat" => data.push(it.body..it.end),
            // Several pictures one after the other, and a list of that with much else in it.
            b"moov" | b"moof" | b"meta" | b"ftyp" => return None,
            _ => it.blank(&mut bare)?,
        }
    }
    let meta = meta?;
    let (mut first, mut kinds, mut items, mut links) = (None, Vec::new(), Vec::new(), Vec::new());
    let mut inside = None;
    for it in boxes(bytes, meta.body + 4..meta.end)? {
        let mut body = it.body(bytes)?;
        match &it.kind {
            b"hdlr" => {
                if body.0.get(8..12)? != b"pict" {
                    return None;
                }
                bare.get_mut(it.body + 24..it.end)?.fill(0);
            }
            b"pitm" => {
                let is_long = body.four()? >> 24 != 0;
                first = Some(body.number(if is_long { 4 } else { 2 })?);
            }
            b"iinf" => kinds = kinds_of(bytes, &it, &mut bare)?,
            b"iloc" => items = items_of(body)?,
            b"iref" => links = links_of(bytes, &it)?,
            b"iprp" => clean_properties(bytes, &it, &mut bare)?,
            b"idat" if inside.is_none() => inside = Some(it.body..it.end),
            b"grpl" => {}
            b"idat" => return None,
            _ => it.blank(&mut bare)?,
        }
    }
    let shown = shown(first?, &kinds, &links)?;
    let inside = inside.unwrap_or(0..0);
    let mut kept = Vec::new();
    let mut blocks = Vec::new();
    for item in &items {
        let is_shown = shown.contains(&item.id);
        for part in &item.parts {
            let part = if item.is_in_box {
                inside.start.checked_add(part.start)?..inside.start.checked_add(part.end)?
            } else {
                part.clone()
            };
            let is_in = |it: &Range<usize>| it.start <= part.start && part.end <= it.end;
            let is_there = if item.is_in_box {
                is_in(&inside)
            } else {
                data.iter().any(is_in)
            };
            if is_shown {
                // Each part has to be where nothing else is read.
                kept.push(is_there.then_some(part)?);
            } else if is_there && item.parts.len() == 1 && kind_in(&kinds, item.id) == Some(b"Exif")
            {
                blocks.push(part);
            }
        }
    }
    if !shown.iter().all(|id| items.iter().any(|it| it.id == *id)) {
        return None;
    }
    kept.sort_by_key(|it| it.start);
    data.push(inside);
    for place in data {
        let mut at = place.start;
        for part in kept
            .iter()
            .filter(|it| it.start >= place.start && it.end <= place.end)
        {
            if at < part.start {
                bare.get_mut(at..part.start)?.fill(0);
            }
            at = at.max(part.end);
        }
        bare.get_mut(at..place.end)?.fill(0);
    }
    // Some programs look at this block, and would not take one that is empty.
    let mut up = Up::default();
    for place in blocks {
        if kept
            .iter()
            .any(|it| it.start < place.end && place.start < it.end)
        {
            return None;
        }
        let mut block = Bytes(bytes.get(place.clone())?);
        let start = block.four().unwrap_or_default();
        let found = up.read(block.0.get(start..).unwrap_or_default())?;
        let found = found.unwrap_or_else(|| only_orientation(1));
        if let Some(to) = bare.get_mut(place)?.get_mut(4..30) {
            to.copy_from_slice(&found);
        }
    }
    Some(bare)
}

fn kind_in(kinds: &[(usize, [u8; 4])], id: usize) -> Option<&[u8; 4]> {
    kinds.iter().find(|it| it.0 == id).map(|it| &it.1)
}

/// The kind of each item. Their names go.
fn kinds_of(bytes: &[u8], list: &Part, bare: &mut [u8]) -> Option<Vec<(usize, [u8; 4])>> {
    let is_long = list.body(bytes)?.four()? >> 24 != 0;
    let start = list.body + if is_long { 8 } else { 6 };
    let mut kinds = Vec::new();
    for it in boxes(bytes, start..list.end)? {
        let mut body = it.body(bytes)?;
        let length = match body.four()? >> 24 {
            2 => 2,
            3 => 4,
            _ => return None,
        };
        let id = body.number(length)?;
        let is_open = body.two()? == 0;
        let kind = body.array()?;
        if &it.kind != b"infe" || !is_open || kind_in(&kinds, id).is_some() {
            return None;
        }
        kinds.push((id, kind));
        bare.get_mut(it.end - body.0.len()..it.end)?.fill(0);
    }
    Some(kinds)
}

fn items_of(mut body: Bytes) -> Option<Vec<Item>> {
    let version = body.four()? >> 24;
    let sizes = body.two()?;
    let [of_place, of_length, of_start, of_index] = [12, 8, 4, 0].map(|it| sizes >> it & 15);
    if version > 2
        || [of_place, of_length, of_start, of_index]
            .iter()
            .any(|it| *it > 8)
    {
        return None;
    }
    let of_id = if version == 2 { 4 } else { 2 };
    let count = body.number(of_id)?;
    if count > MOST_BOXES {
        return None;
    }
    let mut items: Vec<Item> = Vec::new();
    let mut all = 0;
    for _ in 0..count {
        let id = body.number(of_id)?;
        let way = if version > 0 { body.two()? & 15 } else { 0 };
        // In another file, or in another item.
        if body.two()? != 0 || way > 1 || items.iter().any(|it| it.id == id) {
            return None;
        }
        let start = body.number(of_start)?;
        let mut parts = Vec::new();
        for _ in 0..body.two()? {
            if version > 0 {
                body.take(of_index)?;
            }
            let start = start.checked_add(body.number(of_place)?)?;
            let length = body.number(of_length)?;
            // Up to the end of the file.
            all += 1;
            if length == 0 || all > MOST_BOXES {
                return None;
            }
            parts.push(start..start.checked_add(length)?);
        }
        items.push(Item {
            id,
            is_in_box: way == 1,
            parts,
        });
    }
    Some(items)
}

/// Which item leads to which others, and as what.
fn links_of(bytes: &[u8], list: &Part) -> Option<Vec<([u8; 4], usize, usize)>> {
    let length = if list.body(bytes)?.four()? >> 24 == 0 {
        2
    } else {
        4
    };
    let mut links = Vec::new();
    for it in boxes(bytes, list.body + 4..list.end)? {
        let mut body = it.body(bytes)?;
        let from = body.number(length)?;
        for _ in 0..body.two()? {
            if links.len() >= MOST_BOXES {
                return None;
            }
            links.push((it.kind, from, body.number(length)?));
        }
    }
    Some(links)
}

/// The item that is shown, with those that it is made of, and what is transparent in it. No smaller pictures, no others beside it.
fn shown(
    first: usize,
    kinds: &[(usize, [u8; 4])],
    links: &[([u8; 4], usize, usize)],
) -> Option<Vec<usize>> {
    let mut shown = vec![first];
    let mut at = 0;
    while let Some(id) = shown.get(at).copied() {
        at += 1;
        if !matches!(kind_in(kinds, id)?, b"av01" | b"grid" | b"tmap" | b"sato") {
            return None;
        }
        for (kind, from, to) in links {
            let other = match kind {
                b"dimg" if *from == id => to,
                b"auxl" if *to == id => from,
                // The same once more, for screens that are brighter, or with finer colours. Browsers that know how take it instead.
                b"dimg" if *to == id => from,
                _ => continue,
            };
            if !shown.contains(other) {
                shown.push(*other);
            }
        }
    }
    Some(shown)
}

/// What the file says of the items: how large they are, their colours and the like.
fn clean_properties(bytes: &[u8], list: &Part, bare: &mut [u8]) -> Option<()> {
    for it in boxes(bytes, list.body..list.end)? {
        match &it.kind {
            b"ipma" => continue,
            b"ipco" => {}
            _ => return None,
        }
        for it in boxes(bytes, it.body..it.end)? {
            let body = it.body(bytes)?.0;
            match &it.kind {
                b"ispe" | b"pixi" | b"av1C" | b"irot" | b"imir" | b"clap" | b"pasp" | b"clli"
                | b"mdcv" | b"cclv" | b"amve" | b"a1lx" | b"a1op" | b"lsel" => {}
                b"colr" => match body.split_at_checked(4)? {
                    (b"nclx", _) => {}
                    (b"prof" | b"rICC", inside) if profile(inside)?.len() == inside.len() => {}
                    _ => return None,
                },
                // What is transparent, and how bright it is. Not how far away things are, or whatever else can be there.
                b"auxC" => {
                    let kind = body.get(4..)?.split(|it| *it == 0).next()?;
                    let known: [&[u8]; 4] = [
                        b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha",
                        b"urn:mpeg:hevc:2015:auxid:1",
                        b"urn:com:photo:aux:hdrgainmap",
                        b"urn:com:apple:photo:2020:aux:hdrgainmap",
                    ];
                    if !known.contains(&kind) {
                        return None;
                    }
                }
                // The others go by their numbers, so it has to be there.
                _ => it.blank(bare)?,
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIDDEN: &[u8] = b"SECRET";

    fn has_hidden(bytes: &[u8]) -> bool {
        bytes.windows(HIDDEN.len()).any(|it| it == HIDDEN)
    }

    /// As a camera writes it, with other entries, a second list with a small picture, and text behind that.
    fn camera(orientation: Option<u8>, is_little: bool) -> Vec<u8> {
        let two = |it: u16| {
            if is_little {
                it.to_le_bytes()
            } else {
                it.to_be_bytes()
            }
        };
        let four = |it: u32| {
            if is_little {
                it.to_le_bytes()
            } else {
                it.to_be_bytes()
            }
        };
        let mut block = if is_little {
            b"II".to_vec()
        } else {
            b"MM".to_vec()
        };
        block.extend(two(42));
        block.extend(four(8));
        block.extend(two(2 + u16::from(orientation.is_some())));
        let mut entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
            block.extend(two(tag));
            block.extend(two(kind));
            block.extend(four(count));
            block.extend(value);
        };
        entry(0x10f, 2, 6, four(60));
        if let Some(it) = orientation {
            let [a, b] = two(u16::from(it));
            entry(0x112, 3, 1, [a, b, 0, 0]);
        }
        entry(0x8825, 4, 1, four(60));
        block.extend(four(60));
        block.extend(HIDDEN);
        block
    }

    fn icc() -> Vec<u8> {
        let mut profile = vec![7; 200];
        profile[..4].copy_from_slice(&200_u32.to_be_bytes());
        profile[36..40].copy_from_slice(b"acsp");
        profile
    }

    /// The same from every place at which it can end or have another byte: no panic, and what is hidden stays gone.
    fn check_broken(bytes: &[u8], kind: &str) {
        for end in 0..bytes.len() {
            if let Some(bare) = without_details(kind, &bytes[..end]) {
                assert!(!has_hidden(&bare), "{kind} up to {end}");
            }
        }
        let mut broken = bytes.to_vec();
        for at in 0..bytes.len() {
            for value in [0, 1, 0x7f, 0x80, 0xff] {
                broken[at] = value;
                let _ = without_details(kind, &broken);
            }
            broken[at] = bytes[at];
        }
    }

    fn segment(marker: u8, content: &[u8]) -> Vec<u8> {
        let length = (content.len() as u16 + 2).to_be_bytes();
        [&[0xff, marker], &length[..], content].concat()
    }

    /// The start of a photo, and what draws it.
    fn drawn() -> (Vec<u8>, Vec<u8>) {
        let tables = [segment(0xdb, &[1; 65]), segment(0xc4, &[2; 20])].concat();
        let frame = segment(0xc2, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0]);
        let scan = [
            segment(0xda, &[1, 1, 0, 0, 63, 0]),
            b"\x12\xff\0\xff\xd0\x34".to_vec(),
        ]
        .concat();
        let more = [segment(0xc4, &[3; 20]), scan.clone(), b"\xff\xd9".to_vec()].concat();
        ([tables, frame, scan].concat(), more)
    }

    #[test]
    fn photos_are_only_what_draws_them() {
        let (first, more) = drawn();
        let profile = icc();
        let (one, two) = profile.split_at(120);
        let of_profile =
            |number: u8, part: &[u8]| segment(0xe2, &[PROFILE, &[number, 2], part].concat());
        let photo = |orientation: Option<u8>| {
            [
                b"\xff\xd8".to_vec(),
                segment(0xe0, b"JFIF\0\x01\x01\x01\0\x48\0\x48\x01\x02SECRET"),
                segment(0xe0, b"JFXX\0\x10SECRET"),
                segment(0xe1, &[EXIF, &camera(orientation, true)].concat()),
                segment(0xe1, b"http://ns.adobe.com/xap/1.0/\0SECRET"),
                segment(0xe2, b"MPF\0SECRET"),
                of_profile(2, two),
                of_profile(1, one),
                segment(0xed, b"Photoshop 3.0\0SECRET"),
                segment(0xee, b"Adobe\0\x64\0\0\0\0\x01SECRET"),
                segment(0xfe, HIDDEN),
                first.clone(),
                segment(0xfe, HIDDEN),
                segment(0xe5, HIDDEN),
                more.clone(),
                b"SECRET\xff\xd8\xff".to_vec(),
            ]
            .concat()
        };
        let expected = |up: Vec<u8>| {
            [
                b"\xff\xd8".to_vec(),
                segment(0xe0, b"JFIF\0\x01\x01\x01\0\x48\0\x48\0\0"),
                up,
                segment(0xe2, &[PROFILE, &[1, 1], &profile[..]].concat()),
                segment(0xee, b"Adobe\0\x64\0\0\0\0\x01"),
                first.clone(),
                more.clone(),
            ]
            .concat()
        };
        for orientation in [None, Some(0), Some(1), Some(9)] {
            assert!(
                without_details("image/jpeg", &photo(orientation)) == Some(expected(Vec::new()))
            );
        }
        let up = segment(0xe1, &[EXIF, &only_orientation(6)].concat());
        let photo = photo(Some(6));
        assert!(without_details("image/jpeg", &photo) == Some(expected(up)));
        check_broken(&photo, "image/jpeg");
    }

    #[test]
    fn a_photo_that_is_not_understood_is_none() {
        let (first, more) = drawn();
        let photo = |before: &[u8], more: &[u8]| {
            without_details("image/jpeg", &[b"\xff\xd8", before, &first, more].concat())
        };
        assert!(photo(b"", &more).is_some());
        assert!(
            photo(b"\xff", &more).is_some(),
            "a marker can have more before it"
        );
        let exif = |it| segment(0xe1, &[EXIF, &camera(Some(it), false)].concat());
        assert!(photo(&[exif(6), exif(6)].concat(), &more) == photo(&exif(6), &more));
        assert!(photo(&[exif(6), exif(3)].concat(), &more).is_none());
        assert!(photo(&segment(0xf0, b"x"), &more).is_none());
        assert!(photo(b"x", &more).is_none());
        // Broken off in the data itself, as some cameras leave it, or in something else.
        assert!(photo(b"", b"") == photo(b"", b"\xff\xd9"));
        assert!(photo(b"", &more[..4]).is_none());
        assert!(photo(&segment(0xc9, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0]), &more).is_none());
        assert!(without_details("image/jpeg", b"\xff\xd8\xff\xd9").is_none());
        // Something behind what these two say.
        let frame = segment(0xc0, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0]);
        let scan = segment(0xda, &[1, 1, 0, 0, 63, 0]);
        let long = |it: &[u8]| segment(it[1], &[&it[4..], HIDDEN].concat());
        let two = |one: &[u8], other: &[u8]| {
            let all = [b"\xff\xd8", one, other, b"\x12\xff\xd9"].concat();
            without_details("image/jpeg", &all)
        };
        assert!(two(&frame, &scan).is_some());
        assert!(two(&long(&frame), &scan).is_none());
        assert!(two(&frame, &long(&scan)).is_none());
        // A profile with a part that is not there is none for a browser.
        let part = segment(0xe2, &[PROFILE, &[1, 2], &icc()].concat());
        assert!(photo(&part, &more) == photo(b"", &more));
        let part = segment(0xe2, &[PROFILE, &[1, 1], &icc(), HIDDEN].concat());
        let with_profile = photo(&part, &more).unwrap();
        assert!(with_profile.windows(200).any(|it| it == icc()) && !has_hidden(&with_profile));
    }

    #[test]
    fn which_side_is_up() {
        for is_little in [true, false] {
            for it in 1..=8 {
                assert_eq!(orientation(&camera(Some(it), is_little)), Some(it));
                assert_eq!(orientation(&only_orientation(it)), Some(it));
            }
        }
        let twice = |one: u8, other: u8| {
            let entry = |it| [&b"\x01\x12\0\x03\0\0\0\x01\0"[..], &[it, 0, 0]].concat();
            let block = [b"MM\0*\0\0\0\x08\0\x02", &entry(one)[..], &entry(other)].concat();
            orientation(&block)
        };
        assert_eq!((twice(6, 6), twice(6, 3)), (Some(6), None));
        for none in [
            &b""[..],
            b"II*\0",
            b"II*\0\xff\xff\xff\xff",
            b"XX*\0\x08\0\0\0",
        ] {
            assert_eq!(orientation(none), Some(1));
        }
    }

    fn chunk(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let mut chunk = Vec::new();
        push_chunk(&mut chunk, *kind, content).unwrap();
        chunk
    }

    #[test]
    fn png_pictures() {
        assert_eq!(chunk(b"IEND", b""), b"\0\0\0\0IEND\xae\x42\x60\x82");
        let start = b"\x89PNG\r\n\x1a\n".to_vec();
        let head = chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
        let mut wrong = chunk(b"eXIf", &camera(Some(3), false));
        let last = wrong.len() - 1;
        wrong[last] ^= 1;
        let drawn = [
            chunk(b"gAMA", &[0; 4]),
            chunk(b"pHYs", &[0; 9]),
            chunk(b"acTL", &[0; 8]),
            chunk(b"tRNS", &[0; 6]),
        ]
        .concat();
        let data = [
            chunk(b"IDAT", b"x"),
            chunk(b"fcTL", &[0; 26]),
            chunk(b"fdAT", b"12345"),
            chunk(b"IEND", b""),
        ]
        .concat();
        let picture = [
            start.clone(),
            head.clone(),
            chunk(b"iCCP", b"SECRET\0\0packed"),
            wrong,
            chunk(b"eXIf", &camera(Some(8), false)),
            chunk(b"tEXt", b"Author\0SECRET"),
            chunk(b"zTXt", HIDDEN),
            chunk(b"iTXt", b"XML:com.adobe.xmp\0SECRET"),
            chunk(b"tIME", &[0; 7]),
            chunk(b"caBX", HIDDEN),
            drawn.clone(),
            data.clone(),
            HIDDEN.to_vec(),
        ]
        .concat();
        let expected = [
            start.clone(),
            head.clone(),
            chunk(b"iCCP", b"ICC profile\0\0packed"),
            chunk(b"eXIf", &only_orientation(8)),
            drawn,
            data.clone(),
        ]
        .concat();
        assert!(without_details("image/png", &picture) == Some(expected));
        check_broken(&picture, "image/png");
        for bad in [
            [start.clone(), data.clone()].concat(),
            [
                start.clone(),
                head.clone(),
                chunk(b"CgBI", &[0; 4]),
                data.clone(),
            ]
            .concat(),
            [
                start.clone(),
                head.clone(),
                chunk(b"gAMA", b"0123SECRET"),
                data,
            ]
            .concat(),
            [start, head, chunk(b"IEND", b"")].concat(),
        ] {
            assert!(without_details("image/png", &bad).is_none());
        }
    }

    #[test]
    fn gif_pictures() {
        let head = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff".to_vec();
        let runs = b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0".to_vec();
        let shown = b"\x21\xf9\x04\x01\x0a\0\0\0".to_vec();
        let picture = b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0".to_vec();
        let whole = [
            head.clone(),
            runs.clone(),
            b"\x21\xfe\x06SECRET\0".to_vec(),
            b"\x21\xff\x0bXMP DataXMP\x06SECRET\0".to_vec(),
            b"\x21\xff\x0bSECRETSECRE\x03\x01\0\0\0".to_vec(),
            shown.clone(),
            b"\x21\xce\x06SECRET\0".to_vec(),
            picture.clone(),
            shown.clone(),
            picture.clone(),
        ]
        .concat();
        let expected = [
            head.clone(),
            runs,
            shown.clone(),
            picture.clone(),
            shown,
            picture.clone(),
            b"\x3b".to_vec(),
        ]
        .concat();
        assert!(without_details("image/gif", &whole).as_ref() == Some(&expected));
        assert!(
            without_details("image/gif", &[&whole[..], b"\x3bSECRET"].concat()) == Some(expected)
        );
        check_broken(&[&whole[..], b"\x3bSECRET"].concat(), "image/gif");
        for bad in [
            [head.clone(), b"\x3b".to_vec()].concat(),
            [
                head.clone(),
                b"\x21\x01\x0cxxxxxxxxxxxx\x06SECRET\0".to_vec(),
                picture.clone(),
            ]
            .concat(),
            [head, picture, b"SECRET".to_vec()].concat(),
        ] {
            assert!(without_details("image/gif", &bad).is_none());
        }
    }

    fn riff(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut all = b"RIFF\0\0\0\0WEBP".to_vec();
        for (kind, content) in chunks {
            push_riff(&mut all, **kind, content).unwrap();
        }
        let length = (all.len() as u32 - 8).to_le_bytes();
        all[4..8].copy_from_slice(&length);
        all
    }

    #[test]
    fn webp_pictures() {
        let head = |flags| [flags, 0, 0, 0, 1, 0, 0, 1, 0, 0];
        let long = [&icc()[..], HIDDEN].concat();
        let frame = |rest: &[u8]| {
            let mut frame = vec![0; 16];
            push_riff(&mut frame, *b"ALPH", b"a").unwrap();
            push_riff(&mut frame, *b"VP8 ", b"picture").unwrap();
            frame.extend(rest);
            frame
        };
        let with_more = frame(b"abcd\x06\0\0\0SECRET");
        let up = camera(Some(6), true);
        let picture = riff(&[
            (b"VP8X", &head(0xff)),
            (b"ICCP", &long),
            (b"ANIM", &[0; 6]),
            (b"ANMF", &with_more),
            (b"abcd", HIDDEN),
            (b"EXIF", &up),
            (b"XMP ", HIDDEN),
        ]);
        let expected = riff(&[
            (b"VP8X", &head(0x3a)),
            (b"ICCP", &icc()),
            (b"ANIM", &[0; 6]),
            (b"ANMF", &frame(b"")),
            (b"EXIF", &only_orientation(6)),
        ]);
        assert!(without_details("image/webp", &[&picture[..], HIDDEN].concat()) == Some(expected));
        check_broken(&picture, "image/webp");
        let still = riff(&[
            (b"VP8X", &head(0x2c)),
            (b"ICCP", HIDDEN),
            (b"VP8L", b"abc"),
            (b"EXIF", HIDDEN),
        ]);
        let expected = riff(&[(b"VP8X", &head(0)), (b"VP8L", b"abc")]);
        assert!(without_details("image/webp", &still) == Some(expected));
        let simple = riff(&[(b"VP8 ", b"abc"), (b"EXIF", HIDDEN)]);
        assert!(without_details("image/webp", &simple) == Some(riff(&[(b"VP8 ", b"abc")])));
        assert!(without_details("image/webp", &riff(&[(b"VP8X", &head(0))])).is_none());
        assert!(without_details("image/webp", &riff(&[(b"EXIF", HIDDEN)])).is_none());
    }

    #[test]
    fn bmp_pictures() {
        let bmp = |head: usize, space: &[u8; 4], bits: u8, gap: &[u8], end: &[u8]| {
            let mut all = vec![0; 14 + head];
            let colours = if bits == 8 { 8 } else { 0 };
            all[..2].copy_from_slice(b"BM");
            all[10] = (14 + head + colours + gap.len()) as u8;
            all[14] = head as u8;
            (all[18], all[22], all[26], all[28]) = (3, 2, 1, bits);
            all[46] = if bits == 8 { 2 } else { 0 };
            if head == 124 {
                all[70..74].copy_from_slice(space);
            }
            all.extend(vec![5; colours]);
            all.extend(gap);
            all.extend(vec![9; if bits == 8 { 8 } else { 24 }]);
            all.extend(end);
            all
        };
        for (head, bits) in [(40, 24), (40, 8), (108, 24), (124, 8)] {
            let picture = bmp(head, b" niW", bits, HIDDEN, HIDDEN);
            let mut expected = bmp(head, b" niW", bits, &[0; 6], b"");
            let length = (expected.len() as u32).to_le_bytes();
            expected[2..6].copy_from_slice(&length);
            assert!(
                without_details("image/bmp", &picture) == Some(expected),
                "{head} {bits}"
            );
            check_broken(&picture, "image/bmp");
        }
        assert!(without_details("image/bmp", &bmp(124, b"KNIL", 24, b"", b"")).is_none());
        assert!(without_details("image/bmp", &bmp(40, b"    ", 24, b"", b"")[..70]).is_none());
    }

    fn part(kind: &[u8; 4], content: &[&[u8]]) -> Vec<u8> {
        let content = content.concat();
        let length = (content.len() as u32 + 8).to_be_bytes();
        [&length[..], kind, &content].concat()
    }

    /// A picture (1), what is transparent in it (2), what the camera says (3), more of that (4), and a small picture (5).
    fn photo(auxiliary: &[u8], more: &[u8]) -> Vec<u8> {
        let ftyp = part(b"ftyp", &[b"avif\0\0\0\0avifmif1"]);
        let info = |id: u8, kind: &[u8; 4], rest: &[u8]| {
            part(b"infe", &[&[2, 0, 0, 0, 0, id, 0, 0], kind, rest])
        };
        let data: [&[u8]; 5] = [
            b"PICTURE",
            b"ALPHA",
            &[&[0; 4], &camera(Some(6), false)[..]].concat(),
            b"<x:xmpmeta>SECRET",
            b"SMALL SECRET",
        ];
        let make = |start: usize| {
            let mut places = Vec::new();
            let mut at = start;
            for (id, data) in (1..).zip(data) {
                places.extend([0, id, 0, 0, 0, 1]);
                places.extend((at as u32).to_be_bytes());
                places.extend((data.len() as u32).to_be_bytes());
                at += data.len();
            }
            let link = |kind, from: u8, to: u8| part(kind, &[&[0, from, 0, 1, 0, to]]);
            let meta = part(
                b"meta",
                &[
                    &[0; 4],
                    &part(b"hdlr", &[&[0; 8], b"pict", &[0; 12], b"SECRET\0"]),
                    &part(b"pitm", &[&[0, 0, 0, 0, 0, 1]]),
                    &part(b"iloc", &[&[0, 0, 0, 0, 0x44, 0, 0, 5], &places]),
                    &part(
                        b"iinf",
                        &[
                            &[0, 0, 0, 0, 0, 5],
                            &info(1, b"av01", b"SECRET\0"),
                            &info(2, b"av01", b"\0"),
                            &info(3, b"Exif", b"\0"),
                            &info(4, b"mime", b"\0SECRET/x\0\0"),
                            &info(5, b"av01", b"\0"),
                        ],
                    ),
                    &part(
                        b"iref",
                        &[
                            &[0; 4],
                            &link(b"auxl", 2, 1),
                            &link(b"cdsc", 3, 1),
                            &link(b"cdsc", 4, 1),
                            &link(b"thmb", 5, 1),
                        ],
                    ),
                    &part(
                        b"iprp",
                        &[
                            &part(
                                b"ipco",
                                &[
                                    &part(b"ispe", &[&[0; 12]]),
                                    &part(b"udes", &[&[0; 4], HIDDEN]),
                                    &part(b"colr", &[b"prof", &icc()]),
                                    &part(b"auxC", &[&[0; 4], auxiliary, &[0]]),
                                ],
                            ),
                            &part(b"ipma", &[&[0; 8]]),
                        ],
                    ),
                ],
            );
            [
                ftyp.clone(),
                meta,
                part(b"uuid", &[&[0; 16], HIDDEN]),
                more.to_vec(),
                part(b"mdat", &data),
            ]
            .concat()
        };
        let length: usize = data.iter().map(|it| it.len()).sum();
        let start = make(0).len() - length;
        make(start)
    }

    const ALPHA: &[u8] = b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha";

    #[test]
    fn avif_pictures() {
        let picture = photo(ALPHA, b"");
        let bare_one = without_details("image/avif", &picture).unwrap();
        assert_eq!(bare_one.len(), picture.len());
        assert!(!has_hidden(&bare_one));
        let place = |bytes: &[u8], it: &[u8]| bytes.windows(it.len()).position(|all| all == it);
        for kept in [
            b"PICTUREALPHA\0\0\0\0MM\0*",
            &icc()[..],
            b"ispe",
            b"ipma",
            b"auxl",
            ALPHA,
        ] {
            let at = place(&picture, kept);
            assert!(at.is_some() && at == place(&bare_one, kept), "{kept:?}");
        }
        assert!(place(&bare_one, &only_orientation(6)).is_some());
        for gone in [&b"SMALL"[..], b"xmpmeta", b"udes", b"uuid"] {
            assert!(place(&picture, gone).is_some() && place(&bare_one, gone).is_none());
        }
        check_broken(&picture, "image/avif");
        // How far away things are, and several pictures one after the other.
        let depth = b"urn:mpeg:mpegB:cicp:systems:auxiliary:depth";
        assert!(without_details("image/avif", &photo(depth, b"")).is_none());
        assert!(without_details("image/avif", &photo(ALPHA, &part(b"moov", &[]))).is_none());
        assert!(without_details("image/avif", &photo(ALPHA, b"SECRET")).is_none());
    }
    fn with(bytes: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
        let mut bytes = bytes.to_vec();
        let at = bytes.windows(old.len()).position(|it| it == old).unwrap();
        bytes[at..at + new.len()].copy_from_slice(new);
        bytes
    }

    #[test]
    fn avif_pictures_that_are_made_of_others() {
        // The fourth item is made of the first one now, by a way that is known or not.
        let picture = photo(ALPHA, b"");
        let picture = with(&picture, b"cdsc\0\x04", b"dimg\0\x04");
        for kind in [b"tmap", b"sato"] {
            let made = with(&picture, b"mime", kind);
            let bare = without_details("image/avif", &made).unwrap();
            assert!(bare.windows(11).any(|it| it == b"<x:xmpmeta>"));
        }
        assert!(without_details("image/avif", &with(&picture, b"mime", b"iden")).is_none());
        // Its data cannot be where the file says what it has.
        let picture = photo(ALPHA, b"");
        let place = b"\0\x01\0\0\0\x01\0\0";
        let elsewhere = with(&picture, place, b"\0\x01\0\0\0\x01\0\0\0\x01");
        assert!(without_details("image/avif", &elsewhere).is_none());
    }

    #[test]
    fn avif_pictures_have_a_bound_for_their_parts() {
        let count = |parts: u16| {
            let mut list = vec![0, 0, 0, 0, 0x01, 0, 0, 1, 0, 1, 0, 0];
            list.extend(parts.to_be_bytes());
            list.extend(vec![1; usize::from(parts)]);
            items_of(Bytes(&list)).map(|it| it[0].parts.len())
        };
        assert_eq!(count(2_000), Some(2_000));
        assert_eq!(count(2_001), None);
    }
}
