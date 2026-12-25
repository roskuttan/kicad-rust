//! The things a file is made of. They are linked by keys: most have one of the next of their kind,
//! and the last one of a chain has that of the owner.

use super::reader::{Broken, Read, Reader, Version::*};

pub type Key = u32;

/// Class and subclass, by which all drawings are sorted.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct On {
    pub class: u8,
    pub sub: u8,
}

pub type Point = [i32; 2];

#[derive(Clone, Debug)]
pub struct Arc {
    pub next: Key,
    pub clockwise: bool,
    pub width: i32,
    pub start: Point,
    pub end: Point,
    pub center: [f64; 2],
    pub radius: f64,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub next: Key,
    pub width: i32,
    pub start: Point,
    pub end: Point,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub next: Key,
    pub code: u16,
    /// What the value means, which only tells a few kinds apart.
    pub kind: u8,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    None,
    Number(u32),
    Text(String),
    List(Vec<u32>),
}

#[derive(Clone, Debug)]
pub struct Assignment {
    pub next: Key,
    pub net: Key,
    pub item: Key,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub next: Key,
    pub on: On,
    pub first: Key,
    pub fields: Key,
}

/// A kind of part.
#[derive(Clone, Debug)]
pub struct Component {
    pub next: Key,
    pub device: Key,
    pub symbol: Key,
    pub first: Key,
    pub slot: Key,
    pub pins: Key,
    pub fields: Key,
}

/// A part of the netlist.
#[derive(Clone, Debug)]
pub struct Instance {
    pub next: Key,
    pub placed: Key,
    pub reference: Key,
    pub function: Key,
    pub fields: Key,
    pub pads: Key,
}

#[derive(Clone, Debug)]
pub struct PinNumber {
    pub next: Key,
    pub number: Key,
    pub name: Key,
}

#[derive(Clone, Debug)]
pub struct PinName {
    pub next: Key,
    pub name: Key,
    pub number: Key,
}

#[derive(Clone, Debug)]
pub struct PinInstance {
    pub next: Key,
    pub name: Key,
    pub pad: Key,
}

/// The mark of a hole in a drawing.
#[derive(Clone, Debug)]
pub struct Mark {
    pub next: Key,
    pub on: On,
    pub shape: u8,
    pub letters: String,
    pub at: Point,
    pub size: Point,
}

#[derive(Clone, Debug)]
pub struct Pad {
    pub name: Key,
    pub at: Point,
    pub stack: Key,
    pub flags: u32,
    pub angle: u32,
}

#[derive(Clone, Debug)]
pub struct Rect {
    pub next: Key,
    pub on: On,
    pub filled: bool,
    pub corners: [i32; 4],
    pub fields: Key,
    pub angle: u32,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub next: Key,
    pub instance: Key,
    pub pins: Key,
    pub name: Key,
    pub slot: Key,
    pub fields: Key,
}

#[derive(Clone, Debug)]
pub struct Graphic {
    pub next: Key,
    pub on: On,
    pub first: Key,
    pub fields: Key,
}

#[derive(Clone, Debug)]
pub struct Net {
    pub next: Key,
    pub name: Key,
    pub first: Key,
    pub fields: Key,
    pub group: Key,
}

/// The shape of a pad on one layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Shape {
    pub kind: u8,
    pub size: Point,
    /// The radius of round corners, or how much of them is cut off.
    pub corner: i32,
    pub offset: Point,
    pub drawing: Key,
}

#[derive(Clone, Debug)]
pub struct Stack {
    pub next: Key,
    pub name: Key,
    /// The copper layer that its first layer lies on.
    pub start: u8,
    pub drill: i32,
    pub slot: Point,
    pub offset: Point,
    pub plated: bool,
    /// Only files from 17.2 on say more about the kind.
    pub kind: Option<u8>,
    pub array: (u16, u16),
    /// Those that are not of a copper layer, by number.
    pub fixed: Vec<Shape>,
    /// For each copper layer: the distance to planes, the thermal relief and the pad.
    pub layers: Vec<[Shape; 3]>,
}

/// Widths and distances for nets.
#[derive(Clone, Debug)]
pub struct Constraints {
    pub next: Key,
    pub name: Key,
    pub fields: Key,
    /// For each copper layer.
    pub layers: Vec<[i32; 14]>,
    /// Names of the vias they allow.
    pub vias: Vec<String>,
}

/// Distances between the kinds of copper, for each copper layer.
#[derive(Clone, Debug)]
pub struct Spacing {
    pub next: Key,
    pub name: Key,
    pub fields: Key,
    /// For copper of the same net.
    pub same_net: bool,
    pub layers: Vec<Vec<i32>>,
}

/// An indirection to what a thing belongs to.
#[derive(Clone, Debug)]
pub struct Member {
    pub of: Key,
    pub group: Key,
    pub fields: Key,
}

#[derive(Clone, Debug)]
pub struct Area {
    pub next: Key,
    pub on: On,
    pub parent: Key,
    pub flags: u32,
    pub holes: Key,
    pub first: Key,
    pub hatch: Key,
    pub fields: Key,
    pub table: Key,
}

impl Area {
    pub fn is_filled(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn is_teardrop(&self) -> bool {
        self.flags & 0x1000 != 0
    }
}

/// A pin of a footprint drawing.
#[derive(Clone, Debug)]
pub struct Pin {
    pub at: Point,
    pub stack: Key,
    pub text: Key,
    pub angle: u32,
}

#[derive(Clone, Debug)]
pub struct LayerName {
    pub name: String,
    pub flags: u32,
}

#[derive(Clone, Debug)]
pub struct Footprint {
    pub next: Key,
    pub name: Key,
    pub first: Key,
    pub fields: Key,
}

#[derive(Clone, Debug)]
pub struct Table {
    pub next: Key,
    pub kind: u16,
    pub name: Key,
    pub list: Key,
    pub fields: Key,
}

/// A footprint on the board.
#[derive(Clone, Debug)]
pub struct Placed {
    pub next: Key,
    pub back: bool,
    pub flags: u32,
    pub angle: u32,
    pub at: Point,
    pub instance: Key,
    pub graphics: Key,
    pub pads: Key,
    pub texts: Key,
    pub others: Key,
    pub areas: Key,
}

#[derive(Clone, Debug)]
pub struct Text {
    pub next: Key,
    pub on: On,
    /// Which of the numbered sizes it has.
    pub size: u8,
    pub align: u8,
    pub mirrored: bool,
    pub letters: Key,
    pub group: Key,
    pub at: Point,
    pub angle: u32,
}

#[derive(Clone, Debug)]
pub struct PlacedPad {
    /// The next pad of the footprint.
    pub next: Key,
    /// The next thing of the net.
    pub next_in_net: Key,
    pub assignment: Key,
    pub flags: u32,
    pub pad: Key,
    pub pin: Key,
    pub number: Key,
}

#[derive(Clone, Debug)]
pub struct Via {
    pub next: Key,
    pub at: Point,
    pub stack: Key,
    pub fields: Key,
    pub placed: Key,
}

#[derive(Clone, Debug)]
pub struct Void {
    pub next: Key,
    pub first: Key,
}

#[derive(Clone, Debug)]
pub struct Film {
    pub next: Key,
    pub name: FilmName,
    pub layers: Key,
}

#[derive(Clone, Debug)]
pub enum FilmName {
    Text(String),
    Key(Key),
}

/// A size of letters.
#[derive(Clone, Copy, Debug, Default)]
pub struct Letters {
    pub height: i32,
    pub width: i32,
    pub space: i32,
    pub line: i32,
    pub pen: i32,
}

#[derive(Clone, Debug)]
pub enum Definitions {
    Names(Vec<String>),
    Letters(Vec<Letters>),
    /// The number of something else, and its items.
    Raw(u16, Vec<Vec<u8>>),
}

#[derive(Clone, Debug)]
pub enum Block {
    Arc(Arc),
    Line(Line),
    Field(Field),
    Assignment(Assignment),
    Track(Track),
    Component(Component),
    Instance(Instance),
    PinNumber(PinNumber),
    PinName(PinName),
    PinInstance(PinInstance),
    Mark(Mark),
    Pad(Pad),
    Rect(Rect),
    Function(Function),
    Graphic(Graphic),
    Net(Net),
    Stack(Box<Stack>),
    Constraints(Box<Constraints>),
    Spacing(Spacing),
    /// The type of something we only hand on, its number, and what is in it.
    Raw(u8, u16, Vec<u8>),
    Member(Member),
    Area(Area),
    Pin(Pin),
    LayerNames(Vec<LayerName>),
    Footprint(Footprint),
    Table(Table),
    Placed(Placed),
    Text(Text),
    Letters(String),
    PlacedPad(PlacedPad),
    Via(Via),
    Void(Void),
    Film(Film),
    FilmLayers(Key),
    FilmLayer(On, Key),
    Definitions(Key, Definitions),
    List(Key, Vec<Key>),
    /// The name and the value of something the program keeps for itself.
    Property(String, Vec<u8>),
    /// The type of something that says nothing to us, and the next of it.
    Other(u8, Key),
}

impl Block {
    /// The key of the next one in its chain.
    pub fn next(&self) -> Key {
        match self {
            Block::Arc(b) => b.next,
            Block::Line(b) => b.next,
            Block::Field(b) => b.next,
            Block::Assignment(b) => b.next,
            Block::Track(b) => b.next,
            Block::Component(b) => b.next,
            Block::Instance(b) => b.next,
            Block::PinNumber(b) => b.next,
            Block::PinName(b) => b.next,
            Block::PinInstance(b) => b.next,
            Block::Mark(b) => b.next,
            Block::Rect(b) => b.next,
            Block::Function(b) => b.next,
            Block::Graphic(b) => b.next,
            Block::Net(b) => b.next,
            Block::Stack(b) => b.next,
            Block::Constraints(b) => b.next,
            Block::Spacing(b) => b.next,
            Block::Area(b) => b.next,
            Block::Footprint(b) => b.next,
            Block::Table(b) => b.next,
            Block::Placed(b) => b.next,
            Block::Text(b) => b.next,
            Block::PlacedPad(b) => b.next_in_net,
            Block::Via(b) => b.next,
            Block::Void(b) => b.next,
            Block::Film(b) => b.next,
            Block::FilmLayer(_, next) => *next,
            Block::Definitions(next, _) | Block::List(next, _) => *next,
            Block::Other(_, next) => *next,
            Block::Pad(_)
            | Block::Raw(..)
            | Block::Member(_)
            | Block::Pin(_)
            | Block::LayerNames(_)
            | Block::Letters(_)
            | Block::FilmLayers(_)
            | Block::Property(..) => 0,
        }
    }

    pub fn on(&self) -> Option<On> {
        match self {
            Block::Track(b) => Some(b.on),
            Block::Mark(b) => Some(b.on),
            Block::Rect(b) => Some(b.on),
            Block::Graphic(b) => Some(b.on),
            Block::Area(b) => Some(b.on),
            Block::Text(b) => Some(b.on),
            _ => None,
        }
    }
}

/// How many things a list may claim to have.
const MANY: u32 = 1_000_000;

fn on(r: &mut Reader) -> Read<On> {
    Ok(On { class: r.byte()?, sub: r.byte()? })
}

/// A word that is in one of two places, depending on the version.
fn since(r: &mut Reader, v: super::reader::Version) -> Read<Option<u32>> {
    if r.has(v) { r.word().map(Some) } else { Ok(None) }
}

/// Reads what follows the type. The key is 0 for things without one.
pub fn read(r: &mut Reader, kind: u8, last: usize) -> Read<(Key, Block)> {
    let old = !r.has(V172);
    Ok(match kind {
        0x01 => {
            r.bytes(2)?;
            let clockwise = r.byte()? & 0x40 != 0;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(2)?;
            r.skip_since(V172, 1)?;
            let width = r.int()?;
            let (start, end) = (r.ints()?, r.ints()?);
            let (center, radius) = ([r.float()?, r.float()?], r.float()?);
            r.skip(4)?;
            (key, Block::Arc(Arc { next, clockwise, width, start, end, center, radius }))
        }
        0x03 => {
            r.bytes(1)?;
            let code = r.short()?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip_since(V172, 1)?;
            let kind = r.byte()?;
            r.byte()?;
            let size = r.short()?;
            r.skip_since(V172, 1)?;
            let value = match kind {
                0x65 => Value::None,
                0x64 | 0x66 | 0x67 | 0x6a => Value::Number(r.word()?),
                0x69 => Value::List(vec![r.word()?, r.word()?]),
                0x68 | 0x6b | 0x6d | 0x6e | 0x6f | 0x71 | 0x73 | 0x78 => {
                    Value::Text(r.text(size.into())?)
                }
                0x6c => {
                    let count = r.word()?;
                    Value::List(words(r, count)?)
                }
                0x70 | 0x74 => {
                    let (a, b) = (r.short()?, r.short()?);
                    let count = usize::from(b) + 4 * usize::from(a);
                    r.bytes(count)?;
                    Value::None
                }
                0xf6 => Value::List(words(r, 20)?),
                _ if size == 4 => Value::Number(r.word()?),
                _ if size == 8 => Value::List(words(r, 2)?),
                _ => return Err(Broken),
            };
            (key, Block::Field(Field { next, code, kind, value }))
        }
        0x04 => {
            r.bytes(3)?;
            let key = r.word()?;
            let a = Assignment { next: r.word()?, net: r.word()?, item: r.word()? };
            r.skip_since(V174, 1)?;
            (key, Block::Assignment(a))
        }
        0x05 => {
            r.bytes(1)?;
            let on = on(r)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(9)?;
            r.skip_since(V172, 2)?;
            let (first, fields) = (r.word()?, r.word()?);
            r.skip(1)?;
            (key, Block::Track(Track { next, on, first, fields }))
        }
        0x06 => {
            r.bytes(3)?;
            let key = r.word()?;
            let c = Component {
                next: r.word()?,
                device: r.word()?,
                symbol: r.word()?,
                first: r.word()?,
                slot: r.word()?,
                pins: r.word()?,
                fields: r.word()?,
            };
            r.skip_since(V172, 1)?;
            (key, Block::Component(c))
        }
        0x07 => {
            r.bytes(3)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip_since(V172, 3)?;
            let placed = r.word()?;
            r.skip(usize::from(old))?;
            let (reference, function, fields) = (r.word()?, r.word()?, r.word()?);
            r.skip(1)?;
            let pads = r.word()?;
            let i = Instance { next, placed, reference, function, fields, pads };
            (key, Block::Instance(i))
        }
        0x08 => {
            r.bytes(3)?;
            let key = r.word()?;
            // The link to the one before, or the number.
            let first = r.word()?;
            let next = r.word()?;
            let number = since(r, V172)?.unwrap_or(first);
            let name = r.word()?;
            r.skip_since(V172, 1)?;
            r.skip(1)?;
            (key, Block::PinNumber(PinNumber { next, number, name }))
        }
        0x09 => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip(4)?;
            r.skip_since(V172, 1)?;
            r.skip(5)?;
            r.skip_since(V174, 1)?;
            (key, Block::Other(kind, 0))
        }
        0x0a => {
            r.bytes(3)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(1)?;
            r.skip_since(V172, 1)?;
            r.skip(13)?;
            r.skip_since(V174, 1)?;
            (key, Block::Other(kind, next))
        }
        0x0c => {
            r.bytes(1)?;
            let on = on(r)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(2)?;
            let shape = r.byte()?;
            r.bytes(3)?;
            let letters = r.text(4)?;
            r.skip_since(V172, 2)?;
            r.skip_since(V180, 1)?;
            let (at, size) = (r.ints()?, r.ints()?);
            r.skip(3)?;
            if !r.has(V180) {
                r.skip_since(V174, 1)?;
            }
            (key, Block::Mark(Mark { next, on, shape, letters, at, size }))
        }
        0x0d => {
            r.bytes(3)?;
            let (key, name) = (r.word()?, r.word()?);
            r.skip(1)?;
            r.skip_since(V174, 1)?;
            let (at, stack) = (r.ints()?, r.word()?);
            r.skip(1)?;
            r.skip_since(V172, 1)?;
            let (flags, angle) = (r.word()?, r.word()?);
            (key, Block::Pad(Pad { name, at, stack, flags, angle }))
        }
        0x0e | 0x24 => {
            r.bytes(1)?;
            let on = on(r)?;
            let (key, next) = (r.word()?, r.word()?);
            let filled = kind == 0x0e;
            r.skip(if filled { 4 } else { 2 })?;
            r.skip_since(V172, if filled { 2 } else { 1 })?;
            let corners = r.ints()?;
            let fields = r.word()?;
            r.skip(2)?;
            let angle = r.word()?;
            (key, Block::Rect(Rect { next, on, filled, corners, fields, angle }))
        }
        0x0f => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip(1)?;
            r.skip_since(V174, 1)?;
            r.skip(if r.has(V190) { 1 } else { 8 })?;
            let next = r.word()?;
            r.skip_since(V172, 1)?;
            r.skip(2)?;
            (key, Block::Other(kind, next))
        }
        0x10 => {
            r.bytes(3)?;
            let key = r.word()?;
            let next = since(r, V172)?.unwrap_or(0);
            let instance = r.word()?;
            r.skip_since(V174, 1)?;
            let (a, b) = (r.word()?, r.word()?);
            let pins = if a != 0 { a } else { b };
            let (name, slot, fields) = (r.word()?, r.word()?, r.word()?);
            (key, Block::Function(Function { next, instance, pins, name, slot, fields }))
        }
        0x11 => {
            r.bytes(3)?;
            let (key, name, next) = (r.word()?, r.word()?, r.word()?);
            r.skip_since(V174, 1)?;
            let number = r.word()?;
            r.skip(1)?;
            (key, Block::PinName(PinName { next, name, number }))
        }
        0x12 => {
            r.bytes(3)?;
            let key = r.word()?;
            let p = PinInstance { next: r.word()?, name: r.word()?, pad: r.word()? };
            r.skip(1)?;
            r.skip_since(V165, 1)?;
            r.skip_since(V174, 1)?;
            (key, Block::PinInstance(p))
        }
        0x14 => {
            r.bytes(1)?;
            let on = on(r)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(2)?;
            r.skip_since(V172, 1)?;
            let (first, fields) = (r.word()?, r.word()?);
            r.skip(1)?;
            (key, Block::Graphic(Graphic { next, on, first, fields }))
        }
        0x15..=0x17 => {
            r.bytes(3)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(2)?;
            r.skip_since(V172, 1)?;
            let width = r.int()?;
            (key, Block::Line(Line { next, width, start: r.ints()?, end: r.ints()? }))
        }
        0x1a => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip(20)?;
            (key, Block::Other(kind, 0))
        }
        0x1b => {
            r.bytes(3)?;
            let (key, next, name) = (r.word()?, r.word()?, r.word()?);
            r.skip(1)?;
            r.skip_since(V172, 1)?;
            r.skip(1)?;
            let first = r.word()?;
            r.skip(1)?;
            let (fields, group) = (r.word()?, r.word()?);
            r.skip(4)?;
            (key, Block::Net(Net { next, name, first, fields, group }))
        }
        0x1c => {
            let (key, stack) = stack(r)?;
            (key, Block::Stack(Box::new(stack)))
        }
        0x1d => {
            r.bytes(3)?;
            let (key, next, name, fields) = (r.word()?, r.word()?, r.word()?, r.word()?);
            let (vias, layers) = (r.short()?, r.short()?);
            let mut c = Constraints { next, name, fields, layers: Vec::new(), vias: Vec::new() };
            let values = if r.version == V161 { 12 } else { 14 };
            for _ in 0..layers {
                let mut own = [0; 14];
                for v in &mut own[..values] {
                    *v = r.int()?;
                }
                c.layers.push(own);
            }
            for _ in 0..vias {
                r.skip(1)?;
                c.vias.push(r.text(252)?);
            }
            r.skip_since(V172, 1)?;
            (key, Block::Constraints(Box::new(c)))
        }
        0x1e => {
            r.bytes(3)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip_since(V161, 1)?;
            r.skip(1)?;
            let size = r.word()?;
            r.skip_since(V172, 1)?;
            r.text(size as usize)?;
            (key, Block::Other(kind, next))
        }
        0x1f => {
            let same_net = r.bytes(3)?[1] == 1;
            let (key, next, name, fields) = (r.word()?, r.word()?, r.word()?, r.word()?);
            r.skip(1)?;
            r.short()?;
            let count = usize::from(r.short()?);
            let size = match r.version {
                v if v >= V175 => 96,
                v if v >= V162 => 70,
                _ => 60,
            };
            let mut layers = Vec::new();
            for _ in 0..count {
                layers.push(words(r, size)?.into_iter().map(|w| w as i32).collect());
            }
            r.skip(1)?;
            r.skip_since(V172, 1)?;
            (key, Block::Spacing(Spacing { next, name, fields, same_net, layers }))
        }
        0x20 => {
            r.bytes(3)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(7)?;
            r.skip_since(V174, 10)?;
            (key, Block::Other(kind, next))
        }
        0x21 => {
            r.bytes(1)?;
            let number = r.short()?;
            let size = r.word()?.checked_sub(12).ok_or(Broken)?;
            let key = r.word()?;
            (key, Block::Raw(kind, number, r.bytes(size as usize)?.to_vec()))
        }
        0x22 => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip_since(V172, 1)?;
            r.skip(8)?;
            (key, Block::Other(kind, 0))
        }
        0x23 => {
            r.bytes(3)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(14)?;
            r.skip_since(V164, 4)?;
            r.skip_since(V174, 1)?;
            (key, Block::Other(kind, next))
        }
        0x26 => {
            r.bytes(3)?;
            let (key, of) = (r.word()?, r.word()?);
            r.skip_since(V172, 1)?;
            let (group, fields) = (r.word()?, r.word()?);
            r.skip_since(V174, 1)?;
            (key, Block::Member(Member { of, group, fields }))
        }
        0x27 => {
            // The end counts from 1. Without one it goes on to the end of the file.
            let end = if last == 0 { r.at + r.left() } else { last - 1 };
            r.bytes(end.checked_sub(r.at).ok_or(Broken)?)?;
            (0, Block::Other(kind, 0))
        }
        0x28 => {
            r.bytes(1)?;
            let on = on(r)?;
            let (key, next, parent) = (r.word()?, r.word()?, r.word()?);
            r.skip(1)?;
            let flags = since(r, V172)?;
            r.skip_since(V172, 1)?;
            r.skip(2)?;
            let (holes, first, hatch) = (r.word()?, r.word()?, r.word()?);
            let flags = flags.map_or_else(|| r.word(), Ok)?;
            let (fields, table) = (r.word()?, r.word()?);
            r.skip_since(V172, 1)?;
            r.skip(4)?;
            let a = Area { next, on, parent, flags, holes, first, hatch, fields, table };
            (key, Block::Area(a))
        }
        0x29 => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip(4)?;
            let (at, stack) = (r.ints()?, r.word()?);
            r.skip(1)?;
            let text = r.word()?;
            r.skip(2)?;
            (key, Block::Pin(Pin { at, stack, text, angle: r.word()? }))
        }
        0x2a => {
            r.bytes(1)?;
            let count = r.short()?;
            r.skip_since(V174, 1)?;
            let mut all = Vec::new();
            for _ in 0..count {
                all.push(if r.has(V165) {
                    // The key of the name, which the caller looks up.
                    let name = r.word()?.to_string();
                    let flags = r.word()?;
                    r.skip(1)?;
                    LayerName { name, flags }
                } else {
                    LayerName { name: r.text(32)?, flags: r.word()? }
                });
            }
            (r.word()?, Block::LayerNames(all))
        }
        0x2b => {
            r.bytes(3)?;
            let (key, name) = (r.word()?, r.word()?);
            r.skip(5)?;
            let (next, first) = (r.word()?, r.word()?);
            r.skip(3)?;
            let fields = r.word()?;
            r.skip(3)?;
            r.skip_since(V164, 1)?;
            r.skip_since(V172, 1)?;
            (key, Block::Footprint(Footprint { next, name, first, fields }))
        }
        0x2c => {
            r.bytes(1)?;
            let kind = r.short()?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip_since(V172, 3)?;
            let name = r.word()?;
            r.skip(usize::from(old))?;
            let (list, fields) = (r.word()?, r.word()?);
            r.skip(2)?;
            (key, Block::Table(Table { next, kind, name, list, fields }))
        }
        0x2d => {
            r.bytes(1)?;
            let back = r.byte()? != 0;
            r.bytes(1)?;
            let (key, next) = (r.word()?, r.word()?);
            // The kind of footprint, or the part.
            let owner = r.word()?;
            r.skip(1)?;
            r.skip_since(V172, 1)?;
            let (flags, angle, at) = (r.word()?, r.word()?, r.ints()?);
            let instance = since(r, V172)?.unwrap_or(owner);
            let (graphics, pads, texts) = (r.word()?, r.word()?, r.word()?);
            let (others, areas) = (r.word()?, r.word()?);
            r.skip(2)?;
            let p = Placed {
                next,
                back,
                flags,
                angle,
                at,
                instance,
                graphics,
                pads,
                texts,
                others,
                areas,
            };
            (key, Block::Placed(p))
        }
        0x2e => {
            r.bytes(3)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(6)?;
            r.skip_since(V172, 1)?;
            (key, Block::Other(kind, next))
        }
        0x2f => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip(6)?;
            (key, Block::Other(kind, 0))
        }
        0x30 => {
            r.bytes(1)?;
            let on = on(r)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip_since(V172, 2)?;
            let mut look = [0; 4];
            if !old {
                look.copy_from_slice(r.bytes(4)?);
                r.skip(1)?;
            }
            r.skip_since(V174, 1)?;
            let letters = r.word()?;
            let mut group = r.word()?;
            if old {
                look.copy_from_slice(r.bytes(4)?);
            } else {
                r.skip(1)?;
            }
            let at = r.ints()?;
            r.skip(1)?;
            let angle = r.word()?;
            if old {
                group = r.word()?;
            }
            r.skip_since(V181, 1)?;
            let [size, _, align, turned] = look;
            let mirrored = matches!(turned, 1 | 3);
            (key, Block::Text(Text { next, on, size, align, mirrored, letters, group, at, angle }))
        }
        0x31 => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip(3)?;
            r.short()?;
            let size = r.short()?;
            r.skip_since(V174, 1)?;
            (key, Block::Letters(r.text(size.into())?))
        }
        0x32 => {
            r.bytes(3)?;
            let (key, next_in_net, assignment, flags) =
                (r.word()?, r.word()?, r.word()?, r.word()?);
            r.skip_since(V172, 1)?;
            let next = r.word()?;
            r.skip(2)?;
            let (pad, pin) = (r.word()?, r.word()?);
            r.skip(1)?;
            let number = r.word()?;
            r.skip(1)?;
            r.skip_since(V172, 1)?;
            r.skip(6)?;
            let p = PlacedPad { next, next_in_net, assignment, flags, pad, pin, number };
            (key, Block::PlacedPad(p))
        }
        0x33 => {
            r.bytes(3)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(2)?;
            r.skip_since(V172, 1)?;
            r.skip(1)?;
            let placed = since(r, V172)?.unwrap_or(0);
            let at = r.ints()?;
            r.skip(1)?;
            let (stack, fields) = (r.word()?, r.word()?);
            r.skip(7)?;
            (key, Block::Via(Via { next, at, stack, fields, placed }))
        }
        0x34 => {
            r.bytes(3)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(1)?;
            r.skip_since(V172, 1)?;
            r.skip(1)?;
            let first = r.word()?;
            r.skip(2)?;
            (key, Block::Void(Void { next, first }))
        }
        0x35 => {
            r.bytes(3)?;
            let next = r.word()?;
            r.skip(1 + 5 + 1 + 15 + 1 + 2 + 3)?;
            (r.word()?, Block::Other(kind, next))
        }
        0x36 => definitions(r)?,
        0x37 => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip(1)?;
            let (next, room, count) = (r.word()?, r.word()?, r.word()?);
            r.skip(1)?;
            r.skip_since(V174, 1)?;
            if count > room || room as usize > r.left() / 4 {
                return Err(Broken);
            }
            let all = words(r, count)?;
            r.skip((room - count) as usize)?;
            (key, Block::List(next, all))
        }
        0x38 => {
            r.bytes(3)?;
            let (key, next, layers) = (r.word()?, r.word()?, r.word()?);
            let name = if r.has(V166) {
                let name = FilmName::Key(r.word()?);
                r.skip(1)?;
                name
            } else {
                FilmName::Text(r.text(20)?)
            };
            r.skip(7)?;
            r.skip_since(V174, 1)?;
            (key, Block::Film(Film { next, name, layers }))
        }
        0x39 => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip(1)?;
            let first = r.word()?;
            r.skip(11)?;
            (key, Block::FilmLayers(first))
        }
        0x3a => {
            r.bytes(1)?;
            let on = on(r)?;
            let (key, next) = (r.word()?, r.word()?);
            r.skip(1)?;
            r.skip_since(V174, 1)?;
            (key, Block::FilmLayer(on, next))
        }
        0x3b => {
            r.bytes(3)?;
            let size = r.word()?;
            let name = r.text(128)?;
            r.skip(8 + 2)?;
            r.skip_since(V172, 1)?;
            let value = r.bytes(size as usize)?.to_vec();
            r.align()?;
            (0, Block::Property(name, value))
        }
        0x3c => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip_since(V174, 1)?;
            let count = r.word()?;
            (key, Block::List(0, words(r, count)?))
        }
        0x3e => {
            r.bytes(3)?;
            let key = r.word()?;
            r.skip(9)?;
            (key, Block::Other(kind, 0))
        }
        _ => return Err(Broken),
    })
}

fn words(r: &mut Reader, count: u32) -> Read<Vec<u32>> {
    if count > MANY || count as usize > r.left() / 4 {
        return Err(Broken);
    }
    (0..count).map(|_| r.word()).collect()
}

fn stack(r: &mut Reader) -> Read<(Key, Stack)> {
    let old = !r.has(V172);
    r.byte()?;
    let more = usize::from(r.byte()?);
    let start = r.byte()?;
    let (key, next, name) = (r.word()?, r.word()?, r.word()?);
    let (drill, slot, offset, plated, kind, array, layers);
    if old {
        drill = r.int()?;
        r.skip(3)?;
        offset = r.ints()?;
        r.byte()?;
        plated = r.byte()? & 1 != 0;
        r.short()?;
        kind = None;
        r.short()?;
        array = (r.short()?, r.short()?);
        layers = r.short()?;
        r.skip(5)?;
        slot = r.ints()?;
        r.skip(1)?;
        r.skip_since(V165, 1)?;
    } else {
        r.skip(3)?;
        kind = Some(r.byte()? >> 4);
        r.byte()?;
        plated = r.byte()? & 0x20 != 0;
        r.byte()?;
        r.skip(2)?;
        array = (r.short()?, r.short()?);
        layers = r.short()?;
        r.short()?;
        offset = [0, 0];
        r.skip(4)?;
        drill = r.int()?;
        r.skip(2)?;
        slot = r.ints()?;
        r.skip(2 + 4 + 21)?;
        r.skip_since(V180, 8)?;
    }
    if layers > 256 {
        return Err(Broken);
    }
    let fixed = match r.version {
        v if v < V165 => 10,
        v if v < V172 => 11,
        _ => 21,
    };
    let per_layer = if old { 3 } else { 4 };
    let count = fixed + usize::from(layers) * per_layer;
    let mut all = Vec::with_capacity(count);
    for i in 0..count {
        let kind = r.byte()?;
        r.bytes(3)?;
        r.skip_since(V172, 1)?;
        let size = r.ints()?;
        let corner = if old { 0 } else { r.int()? };
        let offset = r.ints()?;
        // The two last words are the other way round in new files.
        let drawing = if old {
            let drawing = r.word()?;
            r.skip(usize::from(i + 1 < count))?;
            drawing
        } else {
            r.skip(1)?;
            r.word()?
        };
        all.push(Shape { kind, size, corner, offset, drawing });
    }
    r.skip(more * if old { 8 } else { 10 })?;
    let layers = all[fixed..].chunks(per_layer).map(|c| [c[0], c[1], c[2]]).collect();
    all.truncate(fixed);
    let own =
        Stack { next, name, start, drill, slot, offset, plated, kind, array, fixed: all, layers };
    Ok((key, own))
}

fn definitions(r: &mut Reader) -> Read<(Key, Block)> {
    r.bytes(1)?;
    let code = r.short()?;
    let (key, next) = (r.word()?, r.word()?);
    r.skip_since(V172, 1)?;
    let (room, count) = (r.word()?, r.word()?);
    r.skip(2)?;
    r.skip_since(V174, 1)?;
    if room > MANY || count > room {
        return Err(Broken);
    }
    let (room, count) = (room as usize, count as usize);
    let all = match code {
        0x03 => {
            let size = if r.has(V172) { 64 } else { 32 };
            let mut names = Vec::new();
            for _ in 0..room {
                names.push(r.text(size)?);
                r.skip_since(V174, 1)?;
            }
            names.truncate(count);
            Definitions::Names(names)
        }
        0x08 => {
            let mut letters = Vec::new();
            for _ in 0..room {
                r.skip(2)?;
                let (height, width) = (r.int()?, r.int()?);
                if !r.has(V190) {
                    r.skip_since(V174, 1)?;
                }
                let (space, line) = (r.int()?, r.int()?);
                r.skip(1)?;
                let pen = r.int()?;
                r.skip_since(V172, 8)?;
                letters.push(Letters { height, width, space, line, pen });
            }
            letters.truncate(count);
            Definitions::Letters(letters)
        }
        _ => {
            let words = match code {
                0x02 => 8 + 14 + 3 * usize::from(r.has(V164)) + 2 * usize::from(r.has(V172)),
                0x05 => 7 + usize::from(r.has(V175)),
                0x06 => 2 + 50 * usize::from(!r.has(V172)),
                0x0b => 254,
                0x0c => 58,
                0x0d => 50,
                0x0f => 5,
                0x10 => 27 + usize::from(r.has(V180)),
                0x12 => 263,
                _ => return Err(Broken),
            };
            let mut all = Vec::new();
            for _ in 0..room {
                all.push(r.bytes(words * 4)?.to_vec());
            }
            all.truncate(count);
            Definitions::Raw(code, all)
        }
    };
    Ok((key, Block::Definitions(next, all)))
}
