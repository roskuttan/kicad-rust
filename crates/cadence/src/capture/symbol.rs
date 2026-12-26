//! Symbols and the packages that say what their pins are called.

use super::bytes::{Age, Bytes, Frame, Props};
use super::records::{Shown, shown};
use ecad_geom::{Pt, pt};

/// Something drawn.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub shape: Shape,
    pub style: u8,
    pub width: u8,
    /// 0 filled, 1 empty, 2 hatched.
    pub fill: u8,
    pub hatch: u8,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    Line(Pt, Pt),
    Rect(Pt, Pt),
    Ellipse(Pt, Pt),
    /// Part of the ellipse in a box, against the clock from the first place to the second.
    Arc {
        corners: (Pt, Pt),
        from: Pt,
        to: Pt,
    },
    Polygon(Vec<Pt>),
    Lines(Vec<Pt>),
    Bezier(Vec<Pt>),
    Text {
        corners: (Pt, Pt),
        at: Pt,
        font: usize,
        text: String,
    },
    /// A picture as Windows keeps it in memory.
    Bitmap {
        corners: (Pt, Pt),
        data: Vec<u8>,
    },
    /// A document of another program with its picture.
    Embedded {
        corners: (Pt, Pt),
        data: Vec<u8>,
    },
    Group(Pt, Vec<Item>),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Pin {
    /// Its place in the list of pins, from 1.
    pub slot: usize,
    pub name: String,
    /// Where it meets the body.
    pub root: Pt,
    /// Where wires go.
    pub tip: Pt,
    pub look: u16,
    pub kind: u32,
    pub bus: bool,
    pub shown: Vec<Shown>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Symbol {
    pub kind: u8,
    pub name: String,
    pub color: u8,
    pub items: Vec<Item>,
    pub corners: Option<(Pt, Pt)>,
    pub pins: Vec<Pin>,
    pub props: Props,
    pub shown: Vec<Shown>,
    pub prefix: String,
    /// 1: names of pins are shown, 2: texts of pins turn with them, 4: numbers are hidden.
    pub flags: Option<u16>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Unit {
    /// `A`, `B` and so on, or empty.
    pub name: String,
    /// The number of each pin by its place in the list, and whether it is left out.
    pub pins: Vec<Option<(String, bool)>>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Package {
    pub name: String,
    pub prefix: String,
    pub footprint: String,
    pub units: Vec<Unit>,
    pub props: Props,
}

const LARGEST: i32 = 4000;

fn fields(b: &mut Bytes, kind: u8) -> Option<Item> {
    let mut fill = (1, 0);
    let (shape, style, width);
    let look = |b: &mut Bytes| Some((b.choice()?, b.choice()?));
    match kind {
        40 | 43 => {
            let corners = (b.wide()?, b.wide()?);
            (style, width) = look(b)?;
            fill = look(b)?;
            shape = match kind {
                40 => Shape::Rect(corners.0, corners.1),
                _ => Shape::Ellipse(corners.0, corners.1),
            };
        }
        41 => {
            shape = Shape::Line(b.wide()?, b.wide()?);
            (style, width) = look(b)?;
        }
        42 => {
            let corners = (b.wide()?, b.wide()?);
            shape = Shape::Arc { corners, from: b.wide()?, to: b.wide()? };
            (style, width) = look(b)?;
        }
        44 | 45 | 87 => {
            (style, width) = look(b)?;
            if kind == 44 {
                fill = look(b)?;
            }
            let count = b.count()?;
            let points = (0..count).map(|_| b.swapped()).collect::<Option<Vec<Pt>>>()?;
            shape = match kind {
                44 => Shape::Polygon(points),
                45 => Shape::Lines(points),
                _ => Shape::Bezier(points),
            };
        }
        46 => {
            let (corners, at) = ((b.wide()?, b.wide()?), b.wide()?);
            let font = b.u16()? as usize;
            b.skip(2)?;
            (style, width) = (5, 3);
            shape = Shape::Text { corners, at, font, text: b.text()? };
        }
        47 => {
            let corners = (b.wide()?, b.wide()?);
            b.skip(16)?;
            let len = b.u32()? as usize;
            (style, width) = (5, 3);
            shape = Shape::Bitmap { corners, data: b.bytes(len)?.to_vec() };
        }
        _ => return None,
    }
    Some(Item { shape, style, width, fill: fill.0, hatch: fill.1 })
}

fn group(at: Pt, items: Vec<Item>) -> Item {
    Item { shape: Shape::Group(at, items), style: 5, width: 3, fill: 1, hatch: 0 }
}

/// Drawings inside drawings.
fn vector(b: &mut Bytes, depth: usize) -> Option<Item> {
    let frame = b.frame_of(1)?;
    let read = |b: &mut Bytes, _: &Frame| {
        let at = b.place()?;
        let count = b.count()?;
        let mut items = Vec::new();
        for _ in 0..count {
            let kind = b.u8()?;
            b.byte_is(0)?;
            items.push(if kind == 48 { vector(b, depth + 1)? } else { plain(b, kind)? });
        }
        b.text()?;
        Some(group(at, items))
    };
    if depth > 8 {
        return None;
    }
    b.framed(&frame, read)?
}

/// A drawing after its kind. Its second byte says the kind again, except in old files.
fn plain(b: &mut Bytes, kind: u8) -> Option<Item> {
    if b.old() {
        return fields(b, kind);
    }
    b.byte_is(kind)?;
    let from = b.at;
    let size = b.u32()? as usize;
    b.byte_is(0)?;
    b.skip(3)?;
    let item;
    if kind == 90 {
        let corners = (b.wide()?, b.wide()?);
        b.skip(16)?;
        let rest = (from + size).checked_sub(b.at)?;
        let shape = Shape::Embedded { corners, data: b.bytes(rest)?.to_vec() };
        item = Item { shape, style: 5, width: 3, fill: 1, hatch: 0 };
    } else {
        item = fields(b, kind)?;
        // The size counts itself or it does not, even within one file.
        let used = b.at - from;
        if used != size && used != size.checked_add(8)? {
            if kind != 46 {
                return None;
            }
            // Texts have more after them.
            b.seek(from + size + 8).or_else(|| b.seek(from + size))?;
        }
    }
    b.mark_if_there()?;
    Some(item)
}

fn item(b: &mut Bytes) -> Option<Item> {
    match b.u8()? {
        48 => vector(b, 0),
        kind => plain(b, kind),
    }
}

fn pin(b: &mut Bytes, slot: usize) -> Option<Option<Pin>> {
    if b.peek(0)? == 0 {
        b.skip(1)?;
        return Some(None);
    }
    b.record(|b, frame| {
        if !matches!(frame.kind, 26 | 27) {
            return None;
        }
        let name = b.text()?;
        let (root, tip) = (b.wide()?, b.wide()?);
        let look = b.u16()?;
        b.skip(2)?;
        let kind = b.u32()?;
        let more = b.old() || (b.left() >= 6 && b.peek(0) == Some(frame.kind));
        let shown = if more {
            b.skip(4)?;
            b.list(shown)?
        } else {
            Vec::new()
        };
        Some(Pin { slot, name, root, tip, look, kind, bus: frame.kind == 27, shown })
    })
}

fn corners(b: &mut Bytes) -> Option<(Pt, Pt)> {
    Some((b.place()?, b.place()?))
}

impl Symbol {
    /// `whole` for symbols with pins, not for the drawings of things on a page.
    pub fn read(b: &mut Bytes, frame: &Frame, whole: bool) -> Option<Symbol> {
        let name = b.text()?;
        b.text()?;
        let mut out =
            Symbol { kind: frame.kind, name, props: frame.props.clone(), ..Symbol::default() };
        out.color = b.choice()?;
        let count = b.count()?;
        for i in 0..count {
            out.items.push(item(b)?);
            if i + 1 < count && b.starts_with(&[0; 8]) {
                b.skip(8)?;
            }
        }
        if b.old() {
            if whole || b.age != Age::First {
                out.corners = Some(corners(b)?);
            }
        } else if let Some(stop) = frame.stops.iter().copied().filter(|s| *s > b.at).min() {
            // The box is the last thing before the next part of the record.
            if stop - b.at >= 8 {
                b.seek(stop - 8)?;
                let (near, far) = corners(b)?;
                let size = far - near;
                let fits = |v: i32| (0..=LARGEST).contains(&v);
                out.corners = (fits(size.x) && fits(size.y)).then_some((near, far));
            } else {
                b.seek(stop)?;
            }
        }
        if !whole {
            return Some(out);
        }
        let count = b.count()?;
        for slot in 1..=count {
            out.pins.extend(pin(b, slot)?);
        }
        out.shown = b.list(shown)?;
        if frame.kind == 24 && !b.old() && frame.stops.get(1) == Some(&b.at) {
            // An unreadable end does not harm the rest.
            let _ = out.tail(b);
        }
        Some(out)
    }

    /// What library parts end with.
    pub fn tail(&mut self, b: &mut Bytes) -> Option<()> {
        for name in ["Implementation Path", "Implementation"] {
            let value = b.text()?;
            if !value.is_empty() {
                self.props.push((name.into(), value));
            }
        }
        self.prefix = b.text()?;
        b.text()?;
        self.flags = Some(b.u16()?);
        Some(())
    }

    /// The box that places are measured from.
    pub fn frame(&self) -> (Pt, Pt) {
        self.corners.unwrap_or((pt(0, 0), pt(0, 0)))
    }
}

fn unit(b: &mut Bytes, frame: &Frame) -> Option<Unit> {
    if frame.kind != 32 {
        return None;
    }
    let mut out = Unit { name: b.text()?, pins: Vec::new() };
    b.text()?;
    for _ in 0..b.count()? {
        if b.starts_with(&[0xff, 0xff]) {
            b.skip(2)?;
            out.pins.push(None);
            continue;
        }
        let number = b.text()?;
        out.pins.push(Some((number, b.u8()? & 0x80 != 0)));
    }
    Some(out)
}

impl Package {
    pub fn read(b: &mut Bytes, frame: &Frame) -> Option<Package> {
        if frame.kind != 31 {
            return None;
        }
        let name = b.text()?;
        b.text()?;
        let prefix = b.text()?;
        b.text()?;
        let footprint = b.text()?;
        let units = b.list(unit)?;
        Some(Package { name, prefix, footprint, units, props: frame.props.clone() })
    }
}

/// Symbols and packages of a design or of one part of a library. A name can stand for several
/// ones, as designs keep older versions of what is still in use.
#[derive(Clone, Debug, Default)]
pub struct Parts {
    pub symbols: Vec<Symbol>,
    pub packages: Vec<Package>,
}

/// Name, library and names of the views of a part.
fn cell(b: &mut Bytes, frame: &Frame) -> Option<()> {
    if frame.kind != 6 {
        return None;
    }
    b.text()?;
    b.text()?;
    for _ in 0..b.count()? {
        b.text()?;
    }
    Some(())
}

impl Parts {
    fn symbol(&mut self, b: &mut Bytes, frame: &Frame) -> Option<()> {
        let mut symbol = Symbol::read(b, frame, true)?;
        if b.old() && frame.kind == 24 {
            symbol.tail(b)?;
        }
        if !symbol.name.is_empty() {
            self.symbols.push(symbol);
        }
        Some(())
    }

    fn package(&mut self, b: &mut Bytes, frame: &Frame) -> Option<()> {
        self.packages.push(Package::read(b, frame)?);
        Some(())
    }

    /// The copies that a design keeps of all it uses. What could be read stays, even if the end is
    /// damaged.
    pub fn read_cache(&mut self, b: &mut Bytes) -> Option<()> {
        if b.u16()? != 0 {
            return None;
        }
        for section in 0..4 {
            for _ in 0..b.count()? {
                b.text()?;
                for _ in 0..b.count()? {
                    b.text()?;
                    b.skip(8)?;
                    let kind = b.u8()?;
                    b.byte_is(0)?;
                    let fits = match section {
                        0 => matches!(kind, 33..=35 | 64 | 75 | 76),
                        1 => kind == 24,
                        2 => kind == 6,
                        _ => kind == 31,
                    };
                    if !fits && !b.old() {
                        return None;
                    }
                    b.record(|b, f| match f.kind {
                        6 => cell(b, f),
                        31 => self.package(b, f),
                        _ => self.symbol(b, f),
                    })?;
                }
            }
        }
        (b.left() == 0).then_some(())
    }

    /// One symbol of a library.
    pub fn read_symbol(&mut self, b: &mut Bytes) -> Option<()> {
        b.record(|b, f| self.symbol(b, f))?;
        (b.left() == 0).then_some(())
    }

    /// One part with all its symbols.
    pub fn read_package(&mut self, b: &mut Bytes) -> Option<()> {
        let from = self.symbols.len();
        for _ in 0..b.count()? {
            let mut props = Props::new();
            b.record(|b, f| {
                props.clone_from(&f.props);
                cell(b, f)
            })?;
            let from = self.symbols.len();
            for _ in 0..b.count()? {
                b.record(|b, f| self.symbol(b, f))?;
            }
            for symbol in &mut self.symbols[from..] {
                for (name, value) in &props {
                    if symbol.props.iter().all(|p| p.0 != *name) {
                        symbol.props.push((name.clone(), value.clone()));
                    }
                }
            }
        }
        let prefix = self.symbols[from..].iter().map(|s| &s.prefix).find(|p| !p.is_empty());
        let prefix = prefix.cloned().unwrap_or_default();
        let packages = self.packages.len();
        b.record(|b, f| self.package(b, f))?;
        for package in &mut self.packages[packages..] {
            if package.prefix.is_empty() {
                package.prefix.clone_from(&prefix);
            }
        }
        (b.left() == 0).then_some(())
    }
}
