use crate::flash::{Ends, Ring};
use crate::pad::{mask_growth, paste_growth};
use crate::sink::Sink;
use crate::stroke::Dashes;
use crate::text::resolve;
use crate::{Scene, Source, Surface, TOLERANCE};
use ecad_board::*;
use ecad_geom::Pt;

const MASKS: LayerSet = LayerSet::of(&[Layer::F_MASK, Layer::B_MASK]);
const PASTES: LayerSet = LayerSet::of(&[Layer::F_PASTE, Layer::B_PASTE]);

/// Builds everything that is drawn on the board.
pub fn build(board: &Board) -> Scene {
    let enabled = board.layers.iter().fold(LayerSet::EMPTY, |set, l| set | LayerSet::of(&[l.layer]));
    let b = Builder {
        board,
        enabled,
        ends: Ends::new(board),
        dashes: Dashes { dash: board.dash_ratio, gap: board.gap_ratio },
        mask: board.margins.mask.unwrap_or(0),
    };
    let mut sink = Sink::new();
    b.run(&mut sink);
    sink.finish(enabled)
}

struct Builder<'a> {
    board: &'a Board,
    enabled: LayerSet,
    ends: Ends,
    dashes: Dashes,
    /// How much solder mask openings grow, unless the item says otherwise.
    mask: i32,
}

impl Builder<'_> {
    fn on(&self, layers: LayerSet) -> impl Iterator<Item = Layer> + use<> {
        (layers & self.enabled).iter()
    }

    fn run(&self, sink: &mut Sink) {
        let board = self.board;
        for (i, z) in board.zones.iter().enumerate() {
            sink.begin(Source::Zone(i as u32), z.net);
            self.zone(sink, z);
        }
        for (i, t) in board.tracks.iter().enumerate() {
            sink.begin(Source::Track(i as u32), t.net);
            self.track(sink, t);
        }
        for (i, v) in board.vias.iter().enumerate() {
            sink.begin(Source::Via(i as u32), v.net);
            self.via(sink, v);
        }
        for (i, s) in board.shapes.iter().enumerate() {
            sink.begin(Source::Shape(i as u32), s.net);
            self.shape(sink, s);
        }
        for (i, t) in board.texts.iter().enumerate() {
            sink.begin(Source::Text(i as u32), NetId::NONE);
            self.text(sink, t, None);
        }
        for (f, fp) in board.footprints.iter().enumerate() {
            let footprint = f as u32;
            for (i, z) in fp.zones.iter().enumerate() {
                sink.begin(Source::FootprintZone { footprint, zone: i as u32 }, z.net);
                self.zone(sink, z);
            }
            for (i, s) in fp.shapes.iter().enumerate() {
                sink.begin(Source::FootprintShape { footprint, shape: i as u32 }, s.net);
                self.shape(sink, s);
            }
            for (i, p) in fp.pads.iter().enumerate() {
                sink.begin(Source::Pad { footprint, pad: i as u32 }, p.net);
                self.pad(sink, footprint, p, &p.margins.or(fp.margins).or(board.margins));
            }
            for (i, t) in fp.texts.iter().enumerate() {
                if t.visible {
                    sink.begin(Source::FootprintText { footprint, text: i as u32 }, NetId::NONE);
                    self.text(sink, t, Some(fp));
                }
            }
        }
    }

    fn zone(&self, sink: &mut Sink, z: &Zone) {
        if z.keepout.is_some() {
            return;
        }
        for fill in z.fills.iter().filter(|f| self.enabled.contains(f.layer)) {
            let s = Surface::Layer(fill.layer);
            let points = fill.outline.flat(TOLERANCE);
            if z.fill_pen > 0 && !points.is_empty() {
                let closed = points.iter().copied().chain([points[0]]);
                sink.polyline(s, closed, z.fill_pen);
            }
            sink.polygon(s, points);
        }
    }

    fn track(&self, sink: &mut Sink, t: &Track) {
        let mut draw = |layer, width| {
            let s = Surface::Layer(layer);
            match t.arc() {
                Some(arc) => sink.polyline(s, arc.points(TOLERANCE), width),
                None => sink.line(s, t.start.vec(), t.end.vec(), width as f64),
            }
        };
        draw(t.layer, t.width);
        if t.mask_opening {
            let mask = if t.layer == Layer::B_CU { Layer::B_MASK } else { Layer::F_MASK };
            draw(mask, (t.width + 2 * self.mask).max(0));
        }
    }

    fn via(&self, sink: &mut Sink, v: &Via) {
        for l in self.on(v.layers()) {
            let size = v.size_on(l);
            let ring = Ring {
                node: v.node,
                rule: &v.unconnected,
                zones: v.zone_layers,
                ends: (v.top, v.bottom),
                net: v.net,
                at: v.position,
                size,
                footprint: None,
            };
            if self.ends.has_copper(&ring, l) {
                sink.disc(Surface::Layer(l), v.position.vec(), size as f64);
            }
        }
        let tented = (
            v.tented.0.unwrap_or(self.board.tented.0),
            v.tented.1.unwrap_or(self.board.tented.1),
        );
        for (end, tented, copper, mask) in [
            (v.top, tented.0, Layer::F_CU, Layer::F_MASK),
            (v.bottom, tented.1, Layer::B_CU, Layer::B_MASK),
        ] {
            if end == copper && !tented {
                let size = v.size_on(copper) + 2 * self.mask;
                sink.disc(Surface::Layer(mask), v.position.vec(), size as f64);
            }
        }
        sink.disc(Surface::PlatedHoles, v.position.vec(), v.drill as f64);
    }

    fn pad(&self, sink: &mut Sink, footprint: u32, p: &Pad, margins: &Margins) {
        for l in self.on(p.layers) {
            let copper = p.stack.on(l);
            let grow = if MASKS.contains(l) {
                mask_growth(p, margins.mask, copper)
            } else if PASTES.contains(l) {
                paste_growth(p, margins, copper)
            } else {
                Pt::default()
            };
            if l.is_copper() && !self.pad_has_copper(footprint, p, copper, l) {
                continue;
            }
            sink.pad(Surface::Layer(l), p, copper, grow);
        }
        if let Some(d) = p.drill {
            let s = match p.kind {
                PadKind::Mechanical => Surface::BareHoles,
                _ => Surface::PlatedHoles,
            };
            sink.drill(s, p.position, d.size, d.slot, p.angle);
        }
    }

    fn pad_has_copper(&self, footprint: u32, p: &Pad, copper: &PadCopper, l: Layer) -> bool {
        match (p.kind, p.drill) {
            // A mechanical hole as large as its pad has no copper left.
            (PadKind::Mechanical, Some(d)) => {
                let covered = d.size.x >= copper.size.x
                    && copper.offset == Pt::default()
                    && match copper.shape {
                        PadShape::Circle => !d.slot,
                        PadShape::Oval => d.slot && d.size.y >= copper.size.y,
                        _ => false,
                    };
                !covered
            }
            (PadKind::ThroughHole, _) => {
                let ring = Ring {
                    node: p.node,
                    rule: &p.unconnected,
                    zones: p.zone_layers,
                    ends: (Layer::F_CU, Layer::B_CU),
                    net: p.net,
                    at: p.position,
                    size: copper.size.x.max(copper.size.y),
                    footprint: Some(footprint),
                };
                self.ends.has_copper(&ring, l)
            }
            _ => true,
        }
    }

    fn shape(&self, sink: &mut Sink, s: &Shape) {
        for l in self.on(s.layers) {
            let grow = if MASKS.contains(l) && s.layers.iter().any(|l| l.is_copper()) {
                self.mask
            } else {
                0
            };
            sink.drawing(Surface::Layer(l), &s.geometry, s.width, s.style, s.fill, self.dashes, grow);
        }
    }

    fn text(&self, sink: &mut Sink, t: &Text, fp: Option<&Footprint>) {
        if self.enabled.contains(t.layer) {
            let text = resolve(&t.text, self.board, fp, &t.layer.name());
            sink.text(Surface::Layer(t.layer), t, &text, Pt::default());
        }
    }
}
