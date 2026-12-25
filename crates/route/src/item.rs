//! What lies on the board, as the router sees it: pads and other fixed copper, straight and
//! round tracks, vias, and the holes of pads and vias.

use crate::chain::Chain;
use crate::hull::{hull, round_hull};
use ecad_board::ViaKind;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::Segment;
use ecad_shape::{ArcLine, Shape};
use std::sync::atomic::{AtomicU64, Ordering};

/// Kinds of items, one bit each, so that they can be searched for together.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Kinds(u8);

impl Kinds {
    /// Pads and other copper that stays where it is.
    pub const SOLID: Kinds = Kinds(1);
    /// A chain of tracks. Only ever used to ask for a clearance.
    pub const LINE: Kinds = Kinds(2);
    pub const SEGMENT: Kinds = Kinds(4);
    pub const ARC: Kinds = Kinds(8);
    pub const VIA: Kinds = Kinds(16);
    pub const HOLE: Kinds = Kinds(32);
    pub const TRACK: Kinds = Kinds(4 | 8);
    pub const ANY: Kinds = Kinds(255);

    pub fn any_of(self, other: Kinds) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn or(self, other: Kinds) -> Kinds {
        Kinds(self.0 | other.0)
    }

    pub const fn without(self, other: Kinds) -> Kinds {
        Kinds(self.0 & !other.0)
    }
}

/// A run of copper layers, counted from the top. It can be empty.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Layers {
    pub start: i16,
    pub end: i16,
}

impl Default for Layers {
    fn default() -> Layers {
        Layers::NONE
    }
}

impl Layers {
    pub const NONE: Layers = Layers { start: -1, end: -1 };
    pub const ALL: Layers = Layers { start: 0, end: 256 };

    pub fn new(a: i16, b: i16) -> Layers {
        Layers { start: a.min(b), end: a.max(b) }
    }

    pub fn one(layer: i16) -> Layers {
        Layers { start: layer, end: layer }
    }

    fn is_none(self) -> bool {
        self.start < 0 || self.end < 0
    }

    pub fn touch(self, other: Layers) -> bool {
        let known = !self.is_none() && !other.is_none();
        known && self.end >= other.start && self.start <= other.end
    }

    pub fn has(self, layer: i16) -> bool {
        self.touch(Layers::one(layer))
    }

    pub fn is_several(self) -> bool {
        self.start != self.end
    }

    pub fn joined(self, other: Layers) -> Layers {
        if self.is_none() {
            return other;
        }
        Layers { start: self.start.min(other.start), end: self.end.max(other.end) }
    }

    /// The layers of both. If there are none, the end lies before the start.
    pub fn shared(self, other: Layers) -> Layers {
        let end = match (self.end < 0, other.end < 0) {
            (true, _) => other.end,
            (_, true) => self.end,
            _ => self.end.min(other.end),
        };
        Layers { start: self.start.max(other.start), end }
    }

    pub fn iter(self) -> impl Iterator<Item = i16> {
        self.start..=self.end
    }

    /// One bit per layer.
    pub fn bits(self) -> u64 {
        let end = self.end.min(63);
        if self.is_none() || self.start > end {
            return 0;
        }
        (u64::MAX >> (63 - (end - self.start) as u32)) << self.start as u32
    }
}

/// The net of an item. Not connected is a net of its own; things that can't have a net have
/// none.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub struct Net(u32);

impl Net {
    pub const NONE: Net = Net(0);
    pub const UNCONNECTED: Net = Net(1);
    /// For tracks that start where nothing is.
    pub const NEW: Net = Net(u32::MAX);

    pub fn new(code: u32) -> Net {
        Net(code + 1)
    }

    pub fn code(self) -> Option<u32> {
        if self == Net::NEW { Some(0) } else { self.0.checked_sub(1) }
    }

    pub fn is_some(self) -> bool {
        self.0 != 0
    }
}

/// What an item belongs to on the board: a number given out by whoever fills the world.
pub type Origin = u32;

/// Being moved by hand.
pub const HEAD: u8 = 1;
pub const VIOLATION: u8 = 2;
pub const LOCKED: u8 = 4;

/// What makes an item special, besides its shape.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Traits {
    /// Part of the outline of the board, on the layer Edge.Cuts.
    pub outline: bool,
    /// Belongs to a footprint that connects nets.
    pub net_tie: bool,
    /// The hole is a slot without copper.
    pub bare_slot: bool,
    /// A pad that is not meant to be connected, so it may touch any net.
    pub free_pad: bool,
    /// Whether a track is left free of solder mask, and by how much.
    pub mask: Option<Option<Nm>>,
    /// Not real: marks where tracks of different width meet.
    pub is_virtual: bool,
    /// The copper is not centered on where tracks connect.
    pub off_center: bool,
    /// An area where some things are not allowed.
    pub area: Option<Forbids>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Forbids {
    pub tracks: bool,
    pub vias: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Hole {
    pub shape: Shape,
    pub layers: Layers,
}

/// How the size of a via differs from layer to layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stack {
    /// The same on all.
    #[default]
    Same,
    /// The inner layers differ from the first and the last.
    Inner,
    /// Each has its own.
    Each,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Via {
    pub kind: ViaKind,
    pub stack: Stack,
    pub drill: Nm,
    /// The disc on each layer that differs, by layer. The first one counts for all in
    /// [`Stack::Same`].
    pub discs: Vec<(i16, Shape)>,
    /// Without copper on the inner layers.
    pub ends_only: bool,
    /// Not tied to the net of what it touches.
    pub is_free: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub kind: Kinds,
    pub net: Net,
    pub layers: Layers,
    pub marker: u8,
    /// Which of two items gives way when both are being pushed. -1: has not been touched.
    pub rank: i32,
    pub routable: bool,
    pub traits: Traits,
    /// One bit per layer where there is copper around the hole.
    pub flashed: u64,
    pub parent: Option<Origin>,
    /// Where a new track came from.
    pub source: Option<Origin>,
    /// The same for an item and its changed copies.
    pub uid: u64,
    pub shape: Shape,
    /// The middle of pads and vias.
    pub pos: Pt,
    /// Where tracks can start, if not at `pos`.
    pub anchors: Vec<Pt>,
    pub hole: Option<Hole>,
    pub via: Option<Box<Via>>,
}

fn next_uid() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn disc(center: Pt, size: Nm) -> Shape {
    Shape::Circle { center, radius: size / 2 }
}

/// Moves a shape.
fn moved(shape: &Shape, by: Pt) -> Shape {
    if by == pt(0, 0) { shape.clone() } else { shape.placed(ecad_geom::Angle(0.0), by) }
}

impl Item {
    fn new(kind: Kinds, shape: Shape, net: Net, layers: Layers) -> Item {
        Item {
            kind,
            net,
            layers,
            marker: 0,
            rank: -1,
            routable: true,
            traits: Traits::default(),
            flashed: layers.bits(),
            parent: None,
            source: None,
            uid: next_uid(),
            shape,
            pos: pt(0, 0),
            anchors: Vec::new(),
            hole: None,
            via: None,
        }
    }

    pub fn solid(pos: Pt, shape: Shape, net: Net, layers: Layers) -> Item {
        Item { pos, ..Item::new(Kinds::SOLID, shape, net, layers) }
    }

    pub fn segment(line: Segment, width: Nm, net: Net, layer: i16) -> Item {
        let shape = Shape::Track { line, width };
        Item::new(Kinds::SEGMENT, shape, net, Layers::one(layer))
    }

    pub fn arc(arc: ArcLine, net: Net, layer: i16) -> Item {
        Item::new(Kinds::ARC, Shape::Arc(arc), net, Layers::one(layer))
    }

    pub fn via(pos: Pt, layers: Layers, diameter: Nm, drill: Nm, net: Net, kind: ViaKind) -> Item {
        let shape = disc(pos, diameter);
        let discs = vec![(0, shape.clone())];
        let via = Via { kind, stack: Stack::Same, drill, discs, ends_only: false, is_free: false };
        let hole = Some(Hole { shape: disc(pos, drill), layers });
        let via = Some(Box::new(via));
        Item { pos, hole, via, ..Item::new(Kinds::VIA, shape, net, layers) }
    }

    /// Marks a place where tracks can't be joined, although they meet.
    pub fn virtual_via(pos: Pt, layer: i16, diameter: Nm, net: Net) -> Item {
        let layers = Layers::one(layer);
        let mut via = Item::via(pos, layers, diameter, diameter / 2, net, ViaKind::Through);
        via.hole = None;
        via.traits.is_virtual = true;
        via
    }

    /// Stands for a chain of tracks when only its net, layer and width matter.
    pub fn for_line(line: Segment, width: Nm, net: Net, layers: Layers) -> Item {
        let shape = Shape::Track { line, width };
        Item { uid: 0, ..Item::new(Kinds::LINE, shape, net, layers) }
    }

    /// Gives a via its hole. A place where tracks can't be joined has none until it is moved, and
    /// then its hole keeps other things at a distance.
    pub fn drill_through(&mut self) {
        if self.hole.is_none() && self.is_via() {
            let shape = disc(self.pos, self.drill());
            self.hole = Some(Hole { shape, layers: self.layers });
        }
    }

    pub fn new_uid(&mut self) {
        self.uid = next_uid();
    }

    /// The width of a track.
    pub fn width(&self) -> Nm {
        match &self.shape {
            Shape::Track { width, .. } => *width,
            Shape::Arc(a) => a.width,
            _ => 0,
        }
    }

    pub fn ends(&self) -> Segment {
        match &self.shape {
            Shape::Track { line, .. } => *line,
            Shape::Arc(a) => Segment { a: a.arc.start, b: a.arc.end },
            _ => Segment { a: self.pos, b: self.pos },
        }
    }

    pub fn anchor(&self, i: usize) -> Pt {
        match self.kind {
            Kinds::SOLID => self.anchors.get(i).copied().unwrap_or(self.pos),
            _ if i == 0 => self.ends().a,
            _ => self.ends().b,
        }
    }

    pub fn anchor_count(&self) -> usize {
        match self.kind {
            Kinds::SOLID => self.anchors.len().max(1),
            Kinds::VIA => 1,
            _ => 2,
        }
    }

    pub fn is_locked(&self) -> bool {
        self.marker & LOCKED != 0
    }

    pub fn is_via(&self) -> bool {
        self.kind == Kinds::VIA
    }

    pub fn is_track(&self) -> bool {
        self.kind.any_of(Kinds::TRACK)
    }

    /// The layer whose size counts for a layer of a via.
    pub fn size_layer(&self, layer: i16) -> i16 {
        let Some(via) = &self.via else { return 0 };
        let Layers { start, end } = self.layers;
        match via.stack {
            Stack::Same => 0,
            Stack::Inner if layer == start || layer == end => layer,
            Stack::Inner if start + 1 < end => start + 1,
            Stack::Inner => start,
            Stack::Each if self.layers.has(layer) => layer,
            Stack::Each => start,
        }
    }

    /// Whether the shape differs from layer to layer.
    pub fn is_layered(&self) -> bool {
        self.via.as_ref().is_some_and(|v| v.stack != Stack::Same)
    }

    /// The layers whose shapes have to be looked at one by one.
    pub fn shape_layers(&self) -> Vec<i16> {
        match self.via.as_ref().map(|v| v.stack) {
            None => vec![-1],
            Some(Stack::Same) => vec![0],
            Some(Stack::Inner) => vec![0, 1, self.layers.end],
            Some(Stack::Each) => self.layers.iter().collect(),
        }
    }

    pub fn shape_on(&self, layer: i16) -> &Shape {
        match &self.via {
            Some(via) if via.stack != Stack::Same => {
                let layer = self.size_layer(layer);
                via.discs.iter().find(|d| d.0 == layer).map_or(&self.shape, |d| &d.1)
            }
            _ => &self.shape,
        }
    }

    /// The size of a via on a layer.
    pub fn diameter(&self, layer: i16) -> Nm {
        match self.shape_on(layer) {
            Shape::Circle { radius, .. } => 2 * radius,
            _ => 0,
        }
    }

    pub fn drill(&self) -> Nm {
        self.via.as_ref().map_or(0, |v| v.drill)
    }

    /// Gives a via its size on one of the layers that differ.
    pub fn set_diameter(&mut self, layer: i16, diameter: Nm) {
        let (layer, shape) = (self.size_layer(layer), disc(self.pos, diameter));
        let Some(via) = &mut self.via else { return };
        match via.discs.iter_mut().find(|d| d.0 == layer) {
            Some(disc) => disc.1 = shape,
            None => via.discs.push((layer, shape)),
        }
        self.shape = via.discs[0].1.clone();
    }

    pub fn set_drill(&mut self, drill: Nm) {
        let Some(via) = &mut self.via else { return };
        via.drill = drill;
        if let Some(hole) = &mut self.hole {
            hole.shape = disc(self.pos, drill);
        }
    }

    /// Changes the layers of a via and its hole.
    pub fn set_layers(&mut self, layers: Layers) {
        self.layers = layers;
        self.flashed = layers.bits();
        if let Some(hole) = &mut self.hole {
            hole.layers = layers;
        }
    }

    /// Moves a pad or a via.
    pub fn move_to(&mut self, pos: Pt) {
        let by = pos - self.pos;
        self.pos = pos;
        self.shape = moved(&self.shape, by);
        if let Some(hole) = &mut self.hole {
            hole.shape = moved(&hole.shape, by);
        }
        if let Some(via) = &mut self.via {
            via.discs.iter_mut().for_each(|d| d.1 = moved(&d.1, by));
        }
        self.anchors.iter_mut().for_each(|a| *a += by);
    }

    /// Whether two vias look the same.
    fn has_same_stack(&self, other: &Item) -> bool {
        let layers = self.shape_layers();
        layers == other.shape_layers()
            && layers.iter().all(|&l| self.diameter(l) == other.diameter(l))
    }
}

/// An item, or the hole in it.
#[derive(Clone, Copy, Debug)]
pub struct Thing<'a> {
    pub item: &'a Item,
    pub hole: Option<&'a Hole>,
}

impl<'a> From<&'a Item> for Thing<'a> {
    fn from(item: &'a Item) -> Thing<'a> {
        Thing { item, hole: None }
    }
}

impl<'a> Thing<'a> {
    pub fn hole_of(item: &'a Item) -> Option<Thing<'a>> {
        item.hole.as_ref().map(|h| Thing { item, hole: Some(h) })
    }

    pub fn is_hole(&self) -> bool {
        self.hole.is_some()
    }

    pub fn is_virtual(&self) -> bool {
        self.item.traits.is_virtual && !self.is_hole()
    }

    pub fn kind(&self) -> Kinds {
        if self.is_hole() { Kinds::HOLE } else { self.item.kind }
    }

    pub fn net(&self) -> Net {
        self.item.net
    }

    pub fn layers(&self) -> Layers {
        self.hole.map_or(self.item.layers, |h| h.layers)
    }

    pub fn shape(&self, layer: i16) -> &'a Shape {
        match self.hole {
            Some(h) => &h.shape,
            None => self.item.shape_on(layer),
        }
    }

    pub fn rank(&self) -> i32 {
        if self.is_hole() { -1 } else { self.item.rank }
    }

    /// The layers to look at one by one when two things are compared.
    pub fn common_shape_layers(&self, other: &Thing) -> Vec<i16> {
        if !self.is_layered() && !other.is_layered() {
            return vec![-1];
        }
        let mut layers = self.item.shape_layers();
        layers.extend(other.item.shape_layers());
        layers.sort_unstable();
        layers.dedup();
        layers
    }

    pub fn is_layered(&self) -> bool {
        !self.is_hole() && self.item.is_layered()
    }

    pub fn is_same(&self, other: &Thing) -> bool {
        std::ptr::eq(self.item, other.item) && self.is_hole() == other.is_hole()
    }

    /// Whether the two can be in each other's way at all. A hole and its own via can't.
    pub fn can_hit(&self, other: &Thing) -> bool {
        if !self.is_hole() && !other.is_hole() {
            return true;
        }
        let (a, b) = (self.item, other.item);
        if std::ptr::eq(a, b) {
            return false;
        }
        let is_twin = self.is_hole()
            && other.is_hole()
            && a.is_via()
            && b.is_via()
            && a.pos == b.pos
            && a.net == b.net
            && a.drill() == b.drill()
            && a.has_same_stack(b);
        !is_twin
    }

    /// Whether there is copper on any of the layers.
    pub fn is_flashed(&self, layers: Layers) -> bool {
        match self.hole {
            Some(h) => h.layers.shared(layers).iter().next().is_some(),
            None => self.item.flashed & layers.bits() != 0,
        }
    }

    /// If this is an area that forbids something: whether it forbids `other`.
    pub fn forbids(&self, other: &Thing) -> Option<bool> {
        let forbids = self.item.traits.area.filter(|_| !self.is_hole())?;
        let kind = other.kind();
        let tracks = forbids.tracks && kind.any_of(Kinds::TRACK.or(Kinds::LINE));
        let vias = forbids.vias && kind.any_of(Kinds::VIA.or(Kinds::HOLE));
        Some(tracks || vias)
    }

    /// The outline that a track follows to get around this.
    pub fn hull(&self, clearance: Nm, thickness: Nm, layer: i16) -> Chain {
        let mut shape = self.shape(layer);
        if self.item.is_via() {
            let bare = layer >= 0 && self.item.flashed & Layers::one(layer).bits() == 0;
            if let Some(h) = self.item.hole.as_ref().filter(|_| bare) {
                shape = &h.shape;
            }
        }
        match shape {
            Shape::Circle { center, radius } if self.is_hole() || self.item.is_via() => {
                round_hull(*center, 2 * radius, clearance + thickness / 2)
            }
            _ => hull(shape, clearance, thickness),
        }
    }

    pub fn bounds(&self) -> Rect {
        match (&self.item.via, self.hole) {
            (_, Some(h)) => h.shape.bounds(),
            (Some(v), None) => v.discs.iter().map(|d| d.1.bounds()).fold(Rect::EMPTY, Rect::union),
            _ => self.item.shape.bounds(),
        }
    }
}
