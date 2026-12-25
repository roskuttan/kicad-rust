//! The things that rules apply to.

use crate::local::Facts;
use ecad_board::{
    Barcode, Board, Dimension, DimensionKind, Footprint, Layer, LayerSet, NetId, Pad, PadCopper, PadKind, PadShape,
    PadStack, Shape, Table, Target, Text, TextBox, Track, Via, Zone,
};
use ecad_sexpr::NodeId;

/// Something on a board. Parts of a footprint come with their footprint.
#[derive(Clone, Copy, Debug)]
pub enum Item<'a> {
    Footprint(&'a Footprint),
    Pad(&'a Footprint, &'a Pad),
    Track(&'a Track),
    Via(&'a Via),
    Zone(Option<&'a Footprint>, &'a Zone),
    Shape(Option<&'a Footprint>, &'a Shape),
    Text(Option<&'a Footprint>, &'a Text),
    TextBox(Option<&'a Footprint>, &'a TextBox),
    Table(Option<&'a Footprint>, &'a Table),
    Dimension(Option<&'a Footprint>, &'a Dimension),
    Target(&'a Target),
    Barcode(Option<&'a Footprint>, &'a Barcode),
    /// Anything the board model only knows by its keyword.
    Other(Option<&'a Footprint>, &'a str, NodeId),
    /// The board itself, which conditions can reach as the parent of an item.
    Board,
}

impl<'a> Item<'a> {
    /// Everything on a board: tracks, vias, zones, drawings, then each footprint with its parts.
    pub fn all(board: &'a Board) -> impl Iterator<Item = Item<'a>> {
        let own = board.tracks.iter().map(Item::Track);
        let own = own.chain(board.vias.iter().map(Item::Via));
        let own = own.chain(board.zones.iter().map(|z| Item::Zone(None, z)));
        let own = own.chain(board.shapes.iter().map(|s| Item::Shape(None, s)));
        let own = own.chain(board.texts.iter().map(|t| Item::Text(None, t)));
        let own = own.chain(board.text_boxes.iter().map(|t| Item::TextBox(None, t)));
        let own = own.chain(board.tables.iter().map(|t| Item::Table(None, t)));
        let own = own.chain(board.dimensions.iter().map(|d| Item::Dimension(None, d)));
        let own = own.chain(board.targets.iter().map(Item::Target));
        let own = own.chain(board.barcodes.iter().map(|b| Item::Barcode(None, b)));
        let own = own.chain(board.others.iter().map(|(k, n)| Item::Other(None, k, *n)));
        own.chain(board.footprints.iter().flat_map(|f| {
            std::iter::once(Item::Footprint(f)).chain(Item::parts(f))
        }))
    }

    pub fn parts(f: &'a Footprint) -> impl Iterator<Item = Item<'a>> {
        let parts = f.pads.iter().map(move |p| Item::Pad(f, p));
        let parts = parts.chain(f.zones.iter().map(move |z| Item::Zone(Some(f), z)));
        let parts = parts.chain(f.shapes.iter().map(move |s| Item::Shape(Some(f), s)));
        let parts = parts.chain(f.texts.iter().map(move |t| Item::Text(Some(f), t)));
        let parts = parts.chain(f.text_boxes.iter().map(move |t| Item::TextBox(Some(f), t)));
        let parts = parts.chain(f.tables.iter().map(move |t| Item::Table(Some(f), t)));
        let parts = parts.chain(f.dimensions.iter().map(move |d| Item::Dimension(Some(f), d)));
        let parts = parts.chain(f.barcodes.iter().map(move |b| Item::Barcode(Some(f), b)));
        parts.chain(f.others.iter().map(move |(k, n)| Item::Other(Some(f), k, *n)))
    }

    /// Where the file describes it.
    pub fn node(self) -> Option<NodeId> {
        Some(match self {
            Item::Footprint(f) => f.node,
            Item::Pad(_, p) => p.node,
            Item::Track(t) => t.node,
            Item::Via(v) => v.node,
            Item::Zone(_, z) => z.node,
            Item::Shape(_, s) => s.node,
            Item::Text(_, t) => t.node,
            Item::TextBox(_, t) => t.text.node,
            Item::Table(_, t) => t.node,
            Item::Dimension(_, d) => d.node,
            Item::Target(t) => t.node,
            Item::Barcode(_, b) => b.text.node,
            Item::Other(_, _, node) => node,
            Item::Board => return None,
        })
    }

    /// The id that the file gives it. Very old files have none.
    pub fn id(self, board: &'a Board) -> Option<std::borrow::Cow<'a, str>> {
        Facts::of(board, self.node()?).id()
    }

    /// Whether both are the same object, not only alike.
    pub fn is(self, other: Item<'_>) -> bool {
        fn address<T>(t: &T) -> *const () {
            std::ptr::from_ref(t).cast()
        }
        fn place(i: Item<'_>) -> (*const (), Option<NodeId>) {
            let at = match i {
                Item::Footprint(f) => address(f),
                Item::Pad(_, p) => address(p),
                Item::Track(t) => address(t),
                Item::Via(v) => address(v),
                Item::Zone(_, z) => address(z),
                Item::Shape(_, s) => address(s),
                Item::Text(_, t) => address(t),
                Item::TextBox(_, t) => address(t),
                Item::Table(_, t) => address(t),
                Item::Dimension(_, d) => address(d),
                Item::Target(t) => address(t),
                Item::Barcode(_, b) => address(b),
                Item::Other(_, _, node) => return (std::ptr::null(), Some(node)),
                Item::Board => std::ptr::null(),
            };
            (at, None)
        }
        std::mem::discriminant(&self) == std::mem::discriminant(&other) && place(self) == place(other)
    }

    /// The footprint it is part of.
    pub fn footprint(self) -> Option<&'a Footprint> {
        match self {
            Item::Pad(f, _) => Some(f),
            Item::Zone(f, _)
            | Item::Shape(f, _)
            | Item::Text(f, _)
            | Item::TextBox(f, _)
            | Item::Table(f, _)
            | Item::Dimension(f, _)
            | Item::Barcode(f, _)
            | Item::Other(f, ..) => f,
            Item::Footprint(_) | Item::Track(_) | Item::Via(_) | Item::Target(_) | Item::Board => None,
        }
    }

    pub fn parent(self) -> Option<Item<'a>> {
        match self {
            Item::Board => None,
            _ => Some(self.footprint().map_or(Item::Board, Item::Footprint)),
        }
    }

    /// The net, for items of a kind that can have one. Items without a net have
    /// [`NetId::NONE`], and drawings outside the copper `Some(None)`.
    pub(crate) fn net_field(self) -> Option<Option<NetId>> {
        Some(match self {
            Item::Pad(_, p) => Some(p.net),
            Item::Track(t) => Some(t.net),
            Item::Via(v) => Some(v.net),
            Item::Zone(_, z) => Some(z.net),
            Item::Shape(_, s) => s.layers.iter().any(Layer::is_copper).then_some(s.net),
            Item::TextBox(_, t) => t.text.layer.is_copper().then_some(NetId::NONE),
            _ => return None,
        })
    }

    /// The net of an item that can conduct. Drawings in footprints and rule areas do not count.
    pub fn net(self) -> Option<NetId> {
        match self {
            Item::Zone(_, z) if z.keepout.is_some() => None,
            Item::Shape(Some(_), _) | Item::TextBox(Some(_), _) => None,
            _ => self.net_field().flatten(),
        }
    }

    pub fn has_hole(self) -> bool {
        match self {
            Item::Pad(_, p) => p.drill.is_some_and(|d| d.size.x > 0 && d.size.y > 0),
            Item::Via(_) => true,
            _ => false,
        }
    }

    /// The layers it is on. Vias are also on mask layers where the mask is open.
    pub fn layers(self, board: &Board) -> LayerSet {
        match self {
            Item::Footprint(f) => LayerSet::of(&[f.side]),
            Item::Pad(_, p) => p.layers,
            Item::Track(t) => {
                let mut layers = LayerSet::of(&[t.layer]);
                match t.layer {
                    Layer::F_CU if t.mask_opening => layers.insert(Layer::F_MASK),
                    Layer::B_CU if t.mask_opening => layers.insert(Layer::B_MASK),
                    _ => {}
                }
                layers
            }
            Item::Via(v) => {
                let mut layers = v.layers();
                if layers.contains(Layer::F_CU) && !v.tented.0.unwrap_or(board.tented.0) {
                    layers.insert(Layer::F_MASK);
                }
                if layers.contains(Layer::B_CU) && !v.tented.1.unwrap_or(board.tented.1) {
                    layers.insert(Layer::B_MASK);
                }
                layers
            }
            Item::Zone(_, z) => z.layers,
            Item::Shape(_, s) => s.layers,
            Item::Text(_, t) => LayerSet::of(&[t.layer]),
            Item::TextBox(_, t) => LayerSet::of(&[t.text.layer]),
            Item::Table(_, t) => LayerSet::of(&[t.layer]),
            Item::Dimension(_, d) => LayerSet::of(&[d.text.layer]),
            Item::Target(t) => LayerSet::of(&[t.layer]),
            Item::Barcode(_, b) => LayerSet::of(&[b.layer]),
            Item::Other(_, "grid_item", _) => (0..Layer::COUNT).filter_map(Layer::from_index).collect(),
            Item::Other(_, _, node) => {
                let layer = board.doc.find(node, "layer").and_then(|n| board.doc.arg(n, 0));
                let layer = layer.and_then(|a| Layer::from_name(&board.doc.text(a)));
                layer.into_iter().collect()
            }
            Item::Board => LayerSet::EMPTY,
        }
    }

    /// The one layer that stands for it, if there is one.
    pub(crate) fn main_layer(self, board: &Board) -> Option<Layer> {
        match self {
            Item::Footprint(f) => Some(f.side),
            Item::Other(_, "grid_item", _) => None,
            Item::Track(t) => Some(t.layer),
            Item::Via(v) => Some(v.top),
            Item::Zone(_, z) => z.layers.iter().next().filter(|_| z.layers.len() == 1),
            Item::Shape(_, s) => s.layers.iter().find(|l| l.is_copper()).or(s.layers.iter().next()),
            _ => self.layers(board).iter().next(),
        }
    }

    /// Whether it is or could be copper. Bare holes are not.
    pub fn is_on_copper(self, board: &Board) -> bool {
        match self {
            Item::Pad(_, p) => p.layers.iter().any(Layer::is_copper) && !is_bare_hole(p),
            Item::Zone(_, z) => z.layers.iter().any(Layer::is_copper),
            Item::Via(_) | Item::Footprint(_) | Item::Other(_, "grid_item", _) => true,
            Item::Board | Item::Other(_, "group", _) => false,
            _ => self.main_layer(board).is_some_and(Layer::is_copper),
        }
    }

    /// What `Type` is in conditions. `teardrop` says whether a zone is one, which counts as track.
    pub(crate) fn type_name(self, teardrop: bool) -> &'static str {
        match self {
            Item::Footprint(_) => "Footprint",
            Item::Pad(..) => "Pad",
            Item::Track(_) => "Track",
            Item::Via(_) => "Via",
            Item::Zone(..) if teardrop => "Track",
            Item::Zone(..) => "Zone",
            Item::Shape(..) => "Graphic",
            Item::Text(..) => "Text",
            Item::TextBox(..) => "Text Box",
            Item::Table(..) => "Table",
            Item::Dimension(_, d) if matches!(d.kind, DimensionKind::Leader { .. }) => "Leader",
            Item::Dimension(..) => "Dimension",
            Item::Target(_) => "Target",
            Item::Barcode(..) => "Barcode",
            Item::Other(_, keyword, _) => match keyword {
                "image" => "Reference Image",
                "generated" | "generator" => "Generator",
                "drill_chart" => "Drill Chart",
                "drill_map" => "Drill Map",
                "stackup_table" => "Stackup Table",
                "point" => "Point",
                "group" => "Group",
                "grid_item" => "Grid",
                _ => "UNDEFINED",
            },
            Item::Board => "UNDEFINED",
        }
    }

    pub(crate) fn is_plated(self) -> bool {
        matches!(self, Item::Via(_)) || matches!(self, Item::Pad(_, p) if p.kind == PadKind::ThroughHole)
    }
}

/// Whether a hole without plating is as large as its pad, so that no copper is left.
fn is_bare_hole(p: &Pad) -> bool {
    let Some(d) = p.drill.filter(|_| p.kind == PadKind::Mechanical) else { return false };
    let is_bare = |c: &PadCopper| {
        let size = match c.shape {
            PadShape::Circle => ecad_geom::pt(c.size.x, c.size.x),
            PadShape::Oval => c.size,
            _ => return false,
        };
        let hole = if d.slot { d.size } else { ecad_geom::pt(d.size.x, d.size.x) };
        c.offset == ecad_geom::Pt::default() && size.x <= hole.x && size.y <= hole.y
    };
    match &p.stack {
        PadStack::Same(c) => is_bare(c),
        PadStack::FrontInnerBack { front, inner, back } => [front, inner, back].into_iter().any(is_bare),
        PadStack::Custom(all) => all.iter().any(|(_, c)| is_bare(c)),
    }
}
