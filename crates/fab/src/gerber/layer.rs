//! Everything on one layer, in KiCad's order.

use super::Shared;
use super::aperture::Kind;
use super::attribute::{Function, Meta, Owner};
use super::solid::CHAIN_ERROR;
use super::writer::{Path, Writer};
use ecad_board::{Board, Footprint, Layer, NetId, Pad, Text, Track, Via, Zone};
use ecad_geom::{Arc, Nm, pt};
use ecad_poly::{Corners, PolySet, angle, arc_center, arc_is_straight};
use ecad_sexpr::NodeId;

pub struct Plot<'a> {
    pub shared: &'a Shared<'a>,
    pub layer: Layer,
    pub writer: Writer,
}

/// Says which part a drawing belongs to.
pub fn part_meta(fp: Option<&Footprint>) -> Meta<'_> {
    let owner = Owner { part: fp.map(Footprint::reference), ..Owner::default() };
    Meta { function: Function::None, owner }
}

impl Shared<'_> {
    pub fn pin_function(&self, p: &Pad) -> String {
        let doc = &self.board.doc;
        let node = doc.find(p.node, "pinfunction").and_then(|n| doc.arg(n, 0));
        node.map_or(String::new(), |n| doc.text(n).into_owned())
    }

    /// Layers that only the footprint's makers want to see.
    fn is_private(&self, fp: &Footprint, layer: Layer) -> bool {
        let doc = &self.board.doc;
        let list = doc.find(fp.node, "private_layers");
        list.is_some_and(|n| doc.args(n).any(|a| Layer::from_name(&doc.text(a)) == Some(layer)))
    }
}

pub fn plot(shared: &Shared, layer: Layer) -> Writer {
    let mut plot = Plot { shared, layer, writer: Writer::new(shared.options.origin) };
    plot.run(shared.board);
    plot.writer
}

/// Draws one item.
type Draw<'a> = Box<dyn FnOnce(&mut Plot<'a>) + 'a>;

/// Draws items in the order they have in the file.
fn in_order<'a>(plot: &mut Plot<'a>, mut items: Vec<(NodeId, Draw<'a>)>) {
    items.sort_by_key(|(node, _)| *node);
    items.into_iter().for_each(|(_, draw)| draw(plot));
}

macro_rules! collect {
    ($items:ident, $list:expr, |$item:ident| $node:expr, |$plot:ident| $draw:expr) => {
        for $item in $list {
            let draw: Draw = Box::new(move |$plot| $draw);
            $items.push(($node, draw));
        }
    };
}

impl<'a> Plot<'a> {
    pub fn is_mask(&self) -> bool {
        matches!(self.layer, Layer::F_MASK | Layer::B_MASK)
    }

    pub fn is_paste(&self) -> bool {
        matches!(self.layer, Layer::F_PASTE | Layer::B_PASTE)
    }

    pub fn net(&self, net: NetId) -> &'a str {
        self.shared.board.nets.get(net.0 as usize).map_or("", String::as_str)
    }

    fn run(&mut self, board: &'a Board) {
        if self.is_mask() && board.mask_min_width != 0 {
            return self.joined_mask(board);
        }
        self.drawings(board);
        for fp in &board.footprints {
            self.footprint_texts(fp);
        }
        for fp in &board.footprints {
            if self.shared.is_private(fp, self.layer) {
                continue;
            }
            let mut items: Vec<(NodeId, Draw)> = Vec::new();
            collect!(items, &fp.shapes, |s| s.node, |p| p.shape(s, Some(fp)));
            collect!(items, &fp.text_boxes, |b| b.text.node, |p| p.text_box(b, Some(fp)));
            collect!(items, &fp.barcodes, |b| b.text.node, |p| p.barcode(b, Some(fp)));
            collect!(items, &fp.tables, |t| t.node, |p| p.table(t, Some(fp)));
            collect!(items, &fp.dimensions, |d| d.node, |p| p.dimension(d, Some(fp)));
            in_order(self, items);
        }
        for (i, fp) in board.footprints.iter().enumerate() {
            self.writer.forget_owner();
            fp.pads.iter().for_each(|p| self.pad(p, fp, i as u32));
            self.cross(fp);
            self.writer.forget_owner();
        }
        self.writer.forget_owner();
        self.vias(board);
        self.writer.forget_owner();
        self.tracks(board);
        self.writer.forget_owner();
        board.zones.iter().for_each(|z| self.zone(z));
        self.writer.forget_owner();
    }

    /// Everything on the board itself but tracks, vias and zones.
    pub fn drawings(&mut self, board: &'a Board) {
        let mut items: Vec<(NodeId, Draw)> = Vec::new();
        collect!(items, &board.shapes, |s| s.node, |p| p.shape(s, None));
        collect!(items, &board.texts, |t| t.node, |p| p.text(t, None));
        collect!(items, &board.text_boxes, |b| b.text.node, |p| p.text_box(b, None));
        collect!(items, &board.barcodes, |b| b.text.node, |p| p.barcode(b, None));
        collect!(items, &board.tables, |t| t.node, |p| p.table(t, None));
        collect!(items, &board.dimensions, |d| d.node, |p| p.dimension(d, None));
        collect!(items, &board.targets, |t| t.node, |p| p.target(t));
        in_order(self, items);
    }

    fn target(&mut self, t: &ecad_board::Target) {
        if t.layer != self.layer {
            return;
        }
        let meta = self.shape_meta(None, None);
        let half = t.size / 2;
        let radius = if t.diagonal { half } else { t.size / 3 };
        self.writer.ring(t.position, 2 * radius, t.width, &meta);
        let arms = match t.diagonal {
            true => [pt(half, half), pt(half, -half)],
            false => [pt(half, 0), pt(0, half)],
        };
        for arm in arms {
            self.writer.segment(t.position - arm, t.position + arm, t.width, &meta);
        }
    }

    /// Reference and value come first, then other fields, then all other texts.
    fn footprint_texts(&mut self, fp: &'a Footprint) {
        let rank = |t: &Text| match t.field.as_deref() {
            Some("Reference") => 0,
            Some("Value") => 1,
            _ => 2,
        };
        let shown = |t: &&Text| t.visible && t.field.is_some();
        let mut fields: Vec<&Text> = fp.texts.iter().filter(shown).collect();
        fields.sort_by_key(|t| rank(t));
        let hidden = self.layer == Layer::EDGE || self.shared.is_private(fp, self.layer);
        for t in fields.into_iter().filter(|t| rank(t) < 2 || !hidden) {
            self.text(t, Some(fp));
        }
        if hidden {
            return;
        }
        let mut items: Vec<(NodeId, Draw)> = Vec::new();
        let texts = fp.texts.iter().filter(|t| t.visible && t.field.is_none());
        collect!(items, texts, |t| t.node, |p| p.text(t, Some(fp)));
        // KiCad draws these texts here and once more with the lines of the dimension.
        collect!(items, &fp.dimensions, |d| d.node, |p| drop(p.dimension_text(d, Some(fp))));
        in_order(self, items);
    }

    fn net_meta(&self, net: NetId, function: Function) -> Meta<'a> {
        let owner = Owner { net: Some(self.net(net)), ..Owner::default() };
        Meta { function, owner }
    }

    /// The size of a via and by how much this layer's opening for it is larger, if it has one.
    pub fn via_opening(&self, v: &Via) -> Option<(Nm, Nm)> {
        let board = self.shared.board;
        let (copper, own, end, all) = match self.layer {
            Layer::F_MASK => (Layer::F_CU, v.tented.0, v.top, board.tented.0),
            Layer::B_MASK => (Layer::B_CU, v.tented.1, v.bottom, board.tented.1),
            _ => return None,
        };
        let size = v.size_on(copper);
        let margin = board.margins.mask.unwrap_or(0).max(-size / 2);
        (end == copper && !own.unwrap_or(all)).then_some((size, margin))
    }

    pub fn track_margin(&self, t: &Track) -> Nm {
        t.mask_margin.or(self.shared.board.margins.mask).unwrap_or(0).max(-t.width / 2)
    }

    fn vias(&mut self, board: &'a Board) {
        for v in &board.vias {
            if self.is_mask() {
                let Some((size, margin)) = self.via_opening(v) else { continue };
                let size = size + 2 * margin;
                if size > 0 {
                    let meta = Meta::default();
                    self.writer.flash(v.position, Kind::Circle, pt(size, size), 0, 0.0, &meta);
                }
            } else if v.layers().contains(self.layer) && self.shared.copper.has_via(v, self.layer) {
                let size = v.size_on(self.layer);
                let meta = self.net_meta(v.net, Function::ViaPad);
                if size > 0 {
                    self.writer.flash(v.position, Kind::Circle, pt(size, size), 0, 0.0, &meta);
                }
            }
        }
    }

    fn tracks(&mut self, board: &'a Board) {
        for t in &board.tracks {
            if t.layer == self.layer {
                self.track(t, t.width, &self.net_meta(t.net, Function::Conductor));
            } else if self.is_mask() && t.mask_opening && over(t.layer) == Some(self.layer) {
                self.track(t, t.width + 2 * self.track_margin(t), &Meta::default());
            }
        }
    }

    fn track(&mut self, t: &Track, width: Nm, meta: &Meta) {
        let Some(arc) = t.arc().filter(|a| !is_straight(a)) else {
            return self.writer.segment(t.start, t.end, width, meta);
        };
        let center = arc_center(arc.start, arc.mid, arc.end);
        let [start, mid, end] =
            [arc.start, arc.mid, arc.end].map(|p| angle::of(p.vec() - center.vec()));
        let half = |a: f64| {
            let a = angle::normalized(a);
            if a > 180.0 { a - 360.0 } else { a }
        };
        let radius = (arc.start.vec() - center.vec()).length();
        let sweep = half(mid - start) + half(end - mid);
        self.writer.arc(center, angle::normalized(start), sweep, radius, width, meta);
    }

    fn zone(&mut self, z: &Zone) {
        if z.keepout.is_some() || !z.fills.iter().any(|f| f.layer == self.layer) {
            return;
        }
        let meta = if !self.layer.is_copper() {
            Meta::default()
        } else if self.net(z.net).is_empty() {
            Meta::of(Function::NonConductor)
        } else {
            self.net_meta(z.net, Function::Conductor)
        };
        let fills = || z.fills.iter().filter(|f| f.layer == self.layer);
        let main: Vec<_> = fills().filter(|f| !f.island).collect();
        let islands: Vec<_> = fills().filter(|f| f.island).collect();
        let lone = match meta.function {
            Function::None => meta,
            _ => Meta::of(Function::NonConductor),
        };
        if z.fill_pen > 1 && !main.is_empty() {
            // Newer versions make the copper as large as the pen once drew it.
            let mut copper = PolySet::new();
            main.iter().chain(&islands).for_each(|f| copper.push(f.outline.flat(CHAIN_ERROR)));
            copper.inflate_fractured(z.fill_pen / 2, Corners::RoundAll, 2500);
            self.writer.forget_owner();
            for p in &copper.polygons {
                self.writer.region(Path::closed(&p.outline), &meta);
            }
            self.writer.forget_owner();
            return;
        }
        let islands = islands.into_iter().rev().collect();
        for (list, meta) in [(main, meta), (islands, lone)] {
            if list.is_empty() {
                continue;
            }
            self.writer.forget_owner();
            for fill in list {
                self.writer.region(Path::from(&fill.outline), &meta);
            }
            self.writer.forget_owner();
        }
    }
}

/// The solder mask over an outer copper layer.
pub fn over(copper: Layer) -> Option<Layer> {
    match copper {
        Layer::F_CU => Some(Layer::F_MASK),
        Layer::B_CU => Some(Layer::B_MASK),
        _ => None,
    }
}

/// Whether an arc is so flat or so small that KiCad treats it as a line.
fn is_straight(a: &Arc) -> bool {
    const LEAST: f64 = 10.0;
    arc_is_straight(a) || (a.mid.distance(a.start) < LEAST && a.mid.distance(a.end) < LEAST)
}
