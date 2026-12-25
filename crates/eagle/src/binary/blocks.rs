//! The file is a row of blocks of 24 bytes. Some say how many of the next ones are in them.
//! The layout of the blocks was found by the people of pcb-rnd, pyeagle and KiCad.

/// Bytes in a block.
pub const SIZE: usize = 24;

/// The first byte of a block.
pub mod kind {
    pub const DRAWING: u8 = 0x10;
    pub const LAYER: u8 = 0x13;
    pub const SCHEMA: u8 = 0x14;
    pub const LIBRARY: u8 = 0x15;
    pub const DEVICES: u8 = 0x17;
    pub const SYMBOLS: u8 = 0x18;
    pub const PACKAGES: u8 = 0x19;
    pub const SHEET: u8 = 0x1a;
    pub const BOARD: u8 = 0x1b;
    pub const SIGNAL: u8 = 0x1c;
    pub const SYMBOL: u8 = 0x1d;
    pub const PACKAGE: u8 = 0x1e;
    pub const NET: u8 = 0x1f;
    pub const PATH: u8 = 0x20;
    pub const POLYGON: u8 = 0x21;
    pub const WIRE: u8 = 0x22;
    pub const ARC: u8 = 0x24;
    pub const CIRCLE: u8 = 0x25;
    pub const RECTANGLE: u8 = 0x26;
    pub const JUNCTION: u8 = 0x27;
    pub const HOLE: u8 = 0x28;
    pub const VIA: u8 = 0x29;
    pub const PAD: u8 = 0x2a;
    pub const SMD: u8 = 0x2b;
    pub const PIN: u8 = 0x2c;
    pub const GATE: u8 = 0x2d;
    pub const ELEMENT: u8 = 0x2e;
    pub const ELEMENT_NAMES: u8 = 0x2f;
    pub const INSTANCE: u8 = 0x30;
    pub const TEXT: u8 = 0x31;
    pub const LONG_TEXT: u8 = 0x32;
    pub const LABEL: u8 = 0x33;
    pub const NAME: u8 = 0x34;
    pub const VALUE: u8 = 0x35;
    pub const VARIANT: u8 = 0x36;
    pub const DEVICE: u8 = 0x37;
    pub const PART: u8 = 0x38;
    pub const BUS: u8 = 0x3a;
    pub const CONNECTIONS: u8 = 0x3c;
    pub const PIN_REF: u8 = 0x3d;
    pub const CONTACT_REF: u8 = 0x3e;
    pub const PART_NAME: u8 = 0x3f;
    pub const GATE_NAME: u8 = 0x40;
    pub const ATTRIBUTE: u8 = 0x41;
    pub const ATTRIBUTE_VALUE: u8 = 0x42;
    pub const FRAME: u8 = 0x43;
    pub const CROSS_REF: u8 = 0x44;
}
use kind::*;

/// How the blocks in another one are counted.
#[derive(Clone, Copy)]
enum Count {
    /// Without those that are in them again.
    Direct,
    All,
    /// All, and the block itself.
    WithItself,
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    pub bytes: [u8; SIZE],
    /// What is in it, one list for each count it has.
    pub parts: Vec<Vec<Block>>,
    /// Its texts, in the order in which they stand in the block.
    pub texts: Vec<String>,
}

/// Where the counts are, and how many bytes they have.
fn counts(kind: u8) -> &'static [(usize, usize, Count)] {
    use Count::{All, Direct, WithItself};
    match kind {
        DRAWING => &[(4, 4, WithItself)],
        SCHEMA | LIBRARY => &[(4, 4, All), (8, 4, All), (12, 4, All)],
        DEVICES => &[(4, 4, Direct)],
        SYMBOLS | PACKAGES => &[(4, 4, All)],
        SHEET => &[(2, 2, Direct), (12, 4, All), (16, 4, All), (20, 4, All)],
        // The libraries come before what is drawn on the board itself.
        BOARD => &[(12, 4, All), (2, 2, Direct), (16, 4, All), (20, 4, All)],
        SIGNAL | SYMBOL | PACKAGE | NET | PATH | PART | BUS => &[(2, 2, All)],
        POLYGON | ELEMENT | INSTANCE | VARIANT => &[(2, 2, Direct)],
        // The variants come before the gates.
        DEVICE => &[(4, 2, All), (2, 2, All)],
        _ => &[],
    }
}

/// Where the texts are, and how long they can be.
fn texts(kind: u8, old: bool) -> &'static [(usize, usize)] {
    match kind {
        LAYER => &[(15, 9)],
        SCHEMA => &[(19, 5)],
        LIBRARY | DEVICES | SYMBOLS | SIGNAL | SYMBOL | NET | GATE => &[(16, 8)],
        PACKAGES => &[(10, 6), (16, 8)],
        PACKAGE => &[(13, 5), (18, 6)],
        PAD | SMD if old => &[(16, 8)],
        PAD | SMD => &[(19, 5)],
        PIN => &[(14, 10)],
        ELEMENT_NAMES => &[(2, 8), (10, 14)],
        TEXT | LABEL | NAME | VALUE | PART_NAME | GATE_NAME | ATTRIBUTE | CROSS_REF => &[(18, 6)],
        LONG_TEXT => &[(2, 22)],
        VARIANT => &[(6, 13), (19, 5)],
        DEVICE => &[(8, 5), (13, 5), (18, 5)],
        PART => &[(11, 5), (16, 8)],
        BUS => &[(4, 20)],
        ATTRIBUTE_VALUE => &[(2, 5), (7, 17)],
        _ => &[],
    }
}

/// Stands at the start of a text that did not fit into its block.
const ELSEWHERE: u8 = 0x7f;

/// The section with the long texts, right after the blocks.
const LONG_TEXTS: [u8; 4] = [0x13, 0x12, 0x99, 0x19];

impl Block {
    pub fn kind(&self) -> u8 {
        self.bytes[0]
    }

    pub fn byte(&self, at: usize) -> u8 {
        self.bytes[at]
    }

    pub fn bit(&self, at: usize, mask: u8) -> bool {
        self.bytes[at] & mask != 0
    }

    pub fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.bytes[at], self.bytes[at + 1]])
    }

    pub fn i32(&self, at: usize) -> i32 {
        i32::from_le_bytes([0, 1, 2, 3].map(|i| self.bytes[at + i]))
    }

    /// The low bytes of a number.
    pub fn low(&self, at: usize, bytes: usize) -> u32 {
        (0..bytes).map(|i| (self.bytes[at + i] as u32) << (8 * i)).sum()
    }

    /// A text by its number in the block.
    pub fn text(&self, i: usize) -> &str {
        self.texts.get(i).map_or("", String::as_str)
    }

    /// The blocks of one of its lists.
    pub fn part(&self, i: usize) -> &[Block] {
        self.parts.get(i).map_or(&[], Vec::as_slice)
    }

    /// Everything directly in it.
    pub fn all(&self) -> impl Iterator<Item = &Block> {
        self.parts.iter().flatten()
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    old: bool,
}

/// Nothing that is real goes this deep.
const DEEPEST: usize = 20;

impl Reader<'_> {
    /// Reads a block with all in it, and takes it off what is left. `None` at the end.
    fn block(&mut self, left: &mut u32, depth: usize) -> Option<Block> {
        let rest = self.data.get(self.at..)?;
        if *left == 0 || depth > DEEPEST || rest.starts_with(&LONG_TEXTS) {
            return None;
        }
        let bytes: [u8; SIZE] = rest.get(..SIZE)?.try_into().ok()?;
        self.at += SIZE;
        *left -= 1;
        let mut block = Block { bytes, ..Block::default() };
        for (i, (at, length)) in texts(bytes[0], self.old).iter().enumerate() {
            let own = &bytes[*at..*at + *length];
            let end = own.iter().position(|b| *b == 0).unwrap_or(*length);
            // The mark stays until the long texts are known.
            let own = if own[0] == ELSEWHERE { &own[..1] } else { &own[..end] };
            block.texts.push(content(bytes[0], i, own));
        }
        if self.old && matches!(bytes[0], PAD | SMD) {
            // Newer ones have the turn and flags where the name is here.
            block.bytes[16..].fill(0);
        }
        for (at, length, count) in counts(bytes[0]) {
            let mut n = block.low(*at, *length);
            let mut all = Vec::new();
            match count {
                Count::Direct => {
                    for _ in 0..n {
                        let Some(b) = self.block(left, depth + 1) else { break };
                        all.push(b);
                    }
                }
                Count::All | Count::WithItself => {
                    if matches!(count, Count::WithItself) {
                        n = n.saturating_sub(1);
                    }
                    let mut own = n.min(*left);
                    let start = own;
                    while let Some(b) = self.block(&mut own, depth + 1) {
                        all.push(b);
                    }
                    *left -= start - own;
                }
            }
            block.parts.push(all);
        }
        Some(block)
    }
}

/// Old files have the letters of Windows, newer ones Unicode.
pub fn letters(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|b| *b as char).collect(),
    }
}

/// A text of a block by its number in there.
fn content(kind: u8, i: usize, bytes: &[u8]) -> String {
    match (kind, i) {
        // Not really a text: here each byte becomes a letter.
        (VARIANT, 0) => bytes.iter().map(|b| *b as char).collect(),
        _ => letters(bytes),
    }
}

/// Puts the long texts in their places. They come in the order of the blocks, but those of the
/// same block from last to first.
fn place_texts<'a>(b: &mut Block, long: &mut impl Iterator<Item = &'a [u8]>) {
    let (kind, mark) = (b.kind(), (ELSEWHERE as char).to_string());
    for (i, t) in b.texts.iter_mut().enumerate().rev().filter(|(_, t)| **t == mark) {
        *t = content(kind, i, long.next().unwrap_or_default());
    }
    b.parts.iter_mut().flatten().for_each(|b| place_texts(b, long));
}

/// Reads all blocks. Gives the outermost one and what comes after them in the file.
pub fn read(data: &[u8]) -> Option<(Block, &[u8])> {
    if data.len() < SIZE || data[0] != DRAWING || !matches!(data[1], 0 | 0x80) {
        return None;
    }
    let mut r = Reader { data, at: 0, old: data[8] <= 3 };
    let mut left = u32::MAX;
    let mut drawing = r.block(&mut left, 0)?;
    let mut rest = &data[r.at..];
    if let Some(after) = rest.strip_prefix(&LONG_TEXTS)
        && let Some((length, after)) = after.split_first_chunk::<4>()
    {
        let (own, after) = after.split_at((u32::from_le_bytes(*length) as usize).min(after.len()));
        let mut long = own.split(|b| *b == 0);
        place_texts(&mut drawing, &mut long);
        // A checksum follows.
        rest = after.get(4..).unwrap_or_default();
    }
    Some((drawing, rest))
}
