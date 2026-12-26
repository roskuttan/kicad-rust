//! What the pages of OrCAD Capture hold. Places are in units of 10 mil, down is positive.

use super::bytes::{Age, Bytes, Frame, Props};
use super::symbol::Symbol;
use ecad_geom::{Pt, pt};

/// How a thing is turned: quarter turns against the clock, after the mirror left to right.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Turned {
    pub quarters: u8,
    pub mirrored: bool,
}

impl Turned {
    fn of(byte: u8) -> Turned {
        Turned { quarters: byte & 3, mirrored: byte & 4 != 0 }
    }

    /// Where a place inside a box of this size comes to lie. The box stays where its top left
    /// corner is.
    pub fn apply(self, p: Pt, size: Pt) -> Pt {
        let p = if self.mirrored { pt(size.x - p.x, p.y) } else { p };
        match self.quarters {
            0 => p,
            1 => pt(p.y, size.x - p.x),
            2 => pt(size.x - p.x, size.y - p.y),
            _ => pt(size.y - p.y, p.x),
        }
    }
}

/// A value that is written beside its owner.
#[derive(Clone, PartialEq, Debug)]
pub struct Shown {
    pub name: String,
    pub at: Pt,
    pub quarters: u8,
    /// Number in the list of fonts, from 1. 0 is the usual one.
    pub font: usize,
    pub color: u8,
    pub mode: u16,
}

impl Shown {
    fn way(&self) -> u16 {
        // What a simulation found is only shown while somebody asks for it.
        if self.name.starts_with("BiasValue ") { 0 } else { self.mode >> 8 }
    }

    pub fn is_visible(&self) -> bool {
        (1..=4).contains(&self.way())
    }

    pub fn shows_name(&self) -> bool {
        matches!(self.way(), 2 | 3)
    }

    /// Whether it is about the property with this name.
    pub fn is(&self, name: &str) -> bool {
        self.name.trim_matches(['<', '>', ' ']).eq_ignore_ascii_case(name)
    }
}

#[derive(Clone, Debug)]
pub struct Alias {
    pub name: String,
    pub at: Pt,
    pub quarters: u8,
    pub font: usize,
    pub color: u8,
}

#[derive(Clone, Debug)]
pub struct Wire {
    pub id: u32,
    pub net: u32,
    pub color: u8,
    pub from: Pt,
    pub to: Pt,
    pub bus: bool,
    pub width: u8,
    pub style: u8,
    pub aliases: Vec<Alias>,
}

/// Where a pin of a placed part is.
#[derive(Clone, Debug)]
pub struct PinAt {
    /// Its place in the list of pins of the symbol, from 1. 0 in some old files.
    pub slot: usize,
    pub no_connect: bool,
    pub at: Pt,
    pub id: u32,
    pub net: u32,
    pub shown: Vec<Shown>,
}

#[derive(Clone, Debug)]
pub struct Part {
    /// Name of the symbol, `<part>.<view>`.
    pub symbol: String,
    pub library: String,
    pub id: u32,
    pub at: Pt,
    pub turned: Turned,
    pub color: u8,
    pub reference: String,
    pub value: String,
    pub props: Props,
    pub shown: Vec<Shown>,
    pub pins: Vec<PinAt>,
    pub package: String,
    /// Which of the units of its package it is.
    pub unit: usize,
}

/// A sign of a net, a title block or something drawn.
#[derive(Clone, Debug)]
pub struct Graphic {
    pub kind: u8,
    /// The net, for signs of nets.
    pub name: String,
    pub symbol: String,
    pub id: u32,
    pub at: Pt,
    pub corners: (Pt, Pt),
    pub color: u8,
    pub turned: Turned,
    pub props: Props,
    pub shown: Vec<Shown>,
    /// Its drawing, if it is not one of the shared symbols.
    pub drawing: Option<Box<Symbol>>,
}

impl Graphic {
    /// The upper left corner of its box, if its symbol has this size.
    pub fn corner(&self, size: Pt) -> Pt {
        let (a, b) = self.corners;
        // Some have their size where others have the second corner.
        let by = pt((b.x - a.x).abs(), (b.y - a.y).abs());
        let is_size = (b.x.abs(), b.y.abs()) == (size.x, size.y);
        let is_far = by.x > 4 * size.x || by.y > 4 * size.y;
        if is_size && is_far && size.x > 0 && size.y > 0 {
            return pt(a.x.max(b.x) - self.at.x.abs(), a.y.max(b.y) - self.at.y.abs());
        }
        pt(a.x.min(b.x), a.y.min(b.y))
    }
}

/// A sheet symbol.
#[derive(Clone, Debug)]
pub struct Block {
    pub id: u32,
    pub name: String,
    pub reference: String,
    pub value: String,
    /// The design it is in if that is another file, as a path on Windows.
    pub file: String,
    /// What it stands for.
    pub folder: String,
    pub props: Props,
    pub at: Pt,
    pub turned: Turned,
    pub color: u8,
    pub shown: Vec<Shown>,
    pub symbol: Symbol,
    pub pins: Vec<PinAt>,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub from: Pt,
    pub to: Pt,
    pub color: u8,
}

pub fn shown(b: &mut Bytes, frame: &Frame) -> Option<Shown> {
    if frame.kind != 39 {
        return None;
    }
    let name = b.shared()?;
    let at = b.place()?;
    let look = b.u16()?;
    let (color, mode);
    if b.age == Age::First {
        b.skip(1)?;
        color = b.u8()?;
        mode = 0x100;
    } else {
        color = b.u8()?;
        mode = b.u16()?;
        b.byte_is(0)?;
    }
    let (font, quarters) = ((look & 0x3fff) as usize, (look >> 14) as u8);
    Some(Shown { name, at, quarters, font, color, mode })
}

fn alias(b: &mut Bytes, frame: &Frame) -> Option<Alias> {
    if frame.kind != 49 {
        return None;
    }
    let at = b.wide()?;
    let color = b.choice()?;
    let quarters = (b.u32()? & 3) as u8;
    let font = b.u32()? as usize;
    Some(Alias { at, color, quarters, font, name: b.text()? })
}

pub fn wire(b: &mut Bytes, frame: &Frame) -> Option<Wire> {
    let bus = match frame.kind {
        20 => false,
        21 => true,
        _ => return None,
    };
    let (id, net, color) = (b.u32()?, b.u32()?, b.choice()?);
    let (from, to) = (b.wide()?, b.wide()?);
    b.skip(1)?;
    let aliases = b.list(alias)?;
    b.list(shown)?;
    let (width, style) = if b.old() { (3, 5) } else { (b.choice()?, b.choice()?) };
    Some(Wire { id, net, color, from, to, bus, width, style, aliases })
}

fn pin_at(b: &mut Bytes, frame: &Frame) -> Option<PinAt> {
    if !matches!(frame.kind, 16 | 17) {
        return None;
    }
    let slot = b.i16()?;
    let at = b.place()?;
    let (id, net) = (b.u32()?, b.u32()?);
    let shown = b.list(shown)?;
    Some(PinAt { slot: slot.unsigned_abs() as usize, no_connect: slot < 0, at, id, net, shown })
}

pub fn part(b: &mut Bytes, frame: &Frame) -> Option<Part> {
    if frame.kind != 13 {
        return None;
    }
    b.shared()?;
    let library = b.shared()?;
    if b.old() {
        b.skip(4)?;
    }
    let symbol = b.text()?;
    let id = b.u32()?;
    // The box around it and its texts.
    b.skip(8)?;
    let at = b.place()?;
    let color = b.u8()?;
    let turned = Turned::of(b.u8()?);
    b.skip(2)?;
    let shown = b.list(shown)?;
    b.skip(1)?;
    let reference = b.text()?;
    let value = b.shared()?;
    b.skip(if b.old() { 6 } else { 10 })?;
    let pins = b.list(pin_at)?;
    let package = b.text()?;
    let unit = b.u16()? as usize;
    let props = frame.props.clone();
    Some(Part {
        symbol,
        library,
        id,
        at,
        turned,
        color,
        reference,
        value,
        props,
        shown,
        pins,
        package,
        unit,
    })
}

/// What parts, blocks and graphics begin with.
struct Head {
    name: String,
    library: String,
    symbol: String,
    id: u32,
    at: Pt,
    corners: (Pt, Pt),
    color: u8,
    turned: Turned,
    shown: Vec<Shown>,
}

fn head(b: &mut Bytes) -> Option<Head> {
    let (name, library) = (b.shared()?, b.shared()?);
    if b.old() {
        b.skip(4)?;
    }
    let symbol = b.text()?;
    let id = b.u32()?;
    let at = b.swapped()?;
    let far = b.swapped()?;
    let near = b.place()?;
    let color = b.u8()?;
    let turned = Turned::of(b.u8()?);
    b.skip(2)?;
    let shown = b.list(shown)?;
    Some(Head { name, library, symbol, id, at, corners: (near, far), color, turned, shown })
}

pub fn graphic(b: &mut Bytes, frame: &Frame) -> Option<Graphic> {
    if !matches!(frame.kind, 23 | 37 | 38 | 55..=62 | 65 | 77 | 78 | 88 | 89) {
        return None;
    }
    let h = head(b)?;
    let drawing = match b.u8()? {
        2 => b.record(|b, f| Symbol::read(b, f, false))?.map(Box::new),
        _ => None,
    };
    if b.old() {
        match frame.kind {
            23 => b.skip(9)?,
            65 => b.skip(12)?,
            77 => (0..3).try_for_each(|_| b.text().map(|_| ()))?,
            _ => {}
        }
    }
    let mut props = frame.props.clone();
    if !h.library.is_empty() {
        props.push(("Source Library".into(), h.library));
    }
    Some(Graphic {
        kind: frame.kind,
        name: h.name,
        symbol: h.symbol,
        id: h.id,
        at: h.at,
        corners: h.corners,
        color: h.color,
        turned: h.turned,
        props,
        shown: h.shown,
        drawing,
    })
}

pub fn block(b: &mut Bytes, frame: &Frame) -> Option<Block> {
    if frame.kind != 12 {
        return None;
    }
    let h = head(b)?;
    b.byte_is(24)?;
    let mut symbol = b.record(|b, f| Symbol::read(b, f, true))??;
    let mut props = frame.props.clone();
    if b.old() {
        props.append(&mut symbol.props);
        b.skip(14)?;
    } else {
        // The last part but one of the record begins with the reference.
        let mut stops = frame.stops.clone();
        stops.sort_unstable();
        if let Some(stop) = stops.len().checked_sub(2).map(|i| stops[i]).filter(|s| *s >= b.at) {
            b.seek(stop)?;
        }
    }
    let reference = b.text()?;
    let (value, file, folder) = (b.shared()?, b.shared()?, b.shared()?);
    if b.old() {
        b.shared()?;
    } else {
        b.skip(2)?;
    }
    let pins = b.list(pin_at)?;
    Some(Block {
        id: h.id,
        name: h.name,
        reference,
        value,
        file,
        folder,
        props,
        at: h.corners.0,
        turned: h.turned,
        color: h.color,
        shown: h.shown,
        symbol,
        pins,
    })
}

pub fn entry(b: &mut Bytes, frame: &Frame) -> Option<Entry> {
    if frame.kind != 29 {
        return None;
    }
    let color = b.choice()?;
    let (from, to) = (b.wide()?, b.wide()?);
    b.skip(8)?;
    Some(Entry { from, to, color })
}
