use crate::flash::{Ends, Ring};
use crate::pad::{mask_growth, paste_growth};
use crate::sink::Sink;
use crate::stroke::{Dashes, Look};
use crate::text::shown;
use crate::{Scene, Source, Surface, TOLERANCE};
use crate::{dimension, ending};
use ecad_board::*;
use ecad_geom::{Pt, pt};

const MASKS: LayerSet = LayerSet::of(&[Layer::F_MASK, Layer::B_MASK]);
const PASTES: LayerSet = LayerSet::of(&[Layer::F_PASTE, Layer::B_PASTE]);

/// Builds everything that is drawn on the board.
pub fn build(board: &Board) -> Scene {
    let enabled = board
        .layers
        .iter()
        .fold(LayerSet::EMPTY, |set, l| set | LayerSet::of(&[l.layer]));
    let b = Builder {
        board,
        enabled,
        ends: Ends::new(board),
        dashes: Dashes {
            dash: board.dash_ratio,
            gap: board.gap_ratio,
        },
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
        for (i, b) in board.text_boxes.iter().enumerate() {
            sink.begin(Source::TextBox(i as u32), NetId::NONE);
            self.text_box(sink, b, None);
        }
        for (i, t) in board.tables.iter().enumerate() {
            sink.begin(Source::Table(i as u32), NetId::NONE);
            self.table(sink, t, None);
        }
        for (i, d) in board.dimensions.iter().enumerate() {
            sink.begin(Source::Dimension(i as u32), NetId::NONE);
            self.dimension(sink, d, None);
        }
        for (i, t) in board.targets.iter().enumerate() {
            sink.begin(Source::Target(i as u32), NetId::NONE);
            self.target(sink, t);
        }
        for (i, b) in board.barcodes.iter().enumerate() {
            sink.begin(Source::Barcode(i as u32), NetId::NONE);
            self.barcode(sink, b, None);
        }
        for (f, fp) in board.footprints.iter().enumerate() {
            let footprint = f as u32;
            for (i, z) in fp.zones.iter().enumerate() {
                sink.begin(
                    Source::FootprintZone {
                        footprint,
                        zone: i as u32,
                    },
                    z.net,
                );
                self.zone(sink, z);
            }
            for (i, s) in fp.shapes.iter().enumerate() {
                sink.begin(
                    Source::FootprintShape {
                        footprint,
                        shape: i as u32,
                    },
                    s.net,
                );
                self.shape(sink, s);
            }
            for (i, p) in fp.pads.iter().enumerate() {
                sink.begin(
                    Source::Pad {
                        footprint,
                        pad: i as u32,
                    },
                    p.net,
                );
                self.pad(
                    sink,
                    footprint,
                    p,
                    &p.margins.or(fp.margins).or(board.margins),
                );
            }
            for (i, t) in fp.texts.iter().enumerate() {
                if t.visible {
                    sink.begin(
                        Source::FootprintText {
                            footprint,
                            text: i as u32,
                        },
                        NetId::NONE,
                    );
                    self.text(sink, t, Some(fp));
                }
            }
            for (i, b) in fp.text_boxes.iter().enumerate() {
                sink.begin(
                    Source::FootprintTextBox {
                        footprint,
                        text_box: i as u32,
                    },
                    NetId::NONE,
                );
                self.text_box(sink, b, Some(fp));
            }
            for (i, t) in fp.tables.iter().enumerate() {
                sink.begin(
                    Source::FootprintTable {
                        footprint,
                        table: i as u32,
                    },
                    NetId::NONE,
                );
                self.table(sink, t, Some(fp));
            }
            for (i, b) in fp.barcodes.iter().enumerate() {
                sink.begin(
                    Source::FootprintBarcode {
                        footprint,
                        barcode: i as u32,
                    },
                    NetId::NONE,
                );
                self.barcode(sink, b, Some(fp));
            }
            for (i, d) in fp.dimensions.iter().enumerate() {
                sink.begin(
                    Source::FootprintDimension {
                        footprint,
                        dimension: i as u32,
                    },
                    NetId::NONE,
                );
                self.dimension(sink, d, Some(fp));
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
            let mask = if t.layer == Layer::B_CU {
                Layer::B_MASK
            } else {
                Layer::F_MASK
            };
            draw(
                mask,
                (t.width + 2 * t.mask_margin.unwrap_or(self.mask)).max(0),
            );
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
                drill: v.drill,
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
                        PadShape::Oval => d.size.y >= copper.size.y,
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
                    drill: p.drill.map_or(0, |d| d.size.x.min(d.size.y)),
                    footprint: Some(footprint),
                };
                self.ends.has_copper(&ring, l)
            }
            _ => true,
        }
    }

    fn shape(&self, sink: &mut Sink, s: &Shape) {
        for l in self.on(s.layers) {
            let mut look = Look {
                fill: s.fill,
                ..self.look(s.width, s.style)
            };
            if MASKS.contains(l) && s.layers.iter().any(|l| l.is_copper()) {
                look.grow = s.mask_margin.unwrap_or(self.mask);
                if s.fill != Fill::None {
                    look.fill = Fill::Solid;
                }
            }
            let surface = Surface::Layer(l);
            let pen = (look.width + 2 * look.grow).max(0);
            if let Some(body) = ending::body(&s.geometry, &s.ends, pen) {
                sink.drawing(surface, &body, look);
            }
            sink.line_ends(surface, &s.geometry, &s.ends, pen);
        }
    }

    fn look(&self, width: i32, style: LineStyle) -> Look {
        Look {
            width,
            style,
            fill: Fill::None,
            dashes: self.dashes,
            grow: 0,
        }
    }

    fn barcode(&self, sink: &mut Sink, b: &Barcode, fp: Option<&Footprint>) {
        if self.enabled.contains(b.layer) {
            let text = shown(&b.text.text, self.board, fp, &b.layer.name());
            sink.barcode(Surface::Layer(b.layer), b, &text);
        }
    }

    fn target(&self, sink: &mut Sink, t: &Target) {
        if !self.enabled.contains(t.layer) {
            return;
        }
        let s = Surface::Layer(t.layer);
        let half = t.size / 2;
        let radius = if t.diagonal { half } else { t.size / 3 };
        let ring = Geometry::Circle {
            center: t.position,
            radius,
        };
        sink.drawing(s, &ring, self.look(t.width, LineStyle::Solid));
        let arms = if t.diagonal {
            [pt(half, half), pt(half, -half)]
        } else {
            [pt(half, 0), pt(0, half)]
        };
        for arm in arms {
            let (a, b) = (t.position - arm, t.position + arm);
            sink.line(s, a.vec(), b.vec(), t.width as f64);
        }
    }

    fn text(&self, sink: &mut Sink, t: &Text, fp: Option<&Footprint>) {
        if self.enabled.contains(t.layer) {
            let text = shown(&t.text, self.board, fp, &t.layer.name());
            if t.knockout {
                sink.knockout_text(Surface::Layer(t.layer), t, &text);
            } else {
                sink.text(Surface::Layer(t.layer), t, &text);
            }
        }
    }

    fn text_box(&self, sink: &mut Sink, b: &TextBox, fp: Option<&Footprint>) {
        let t = &b.text;
        if !self.enabled.contains(t.layer) {
            return;
        }
        let s = Surface::Layer(t.layer);
        let text = shown(&t.text, self.board, fp, &t.layer.name());
        let pen = ecad_text::pen_width(t.size, t.thickness, t.bold);
        let text = ecad_text::wrap(&text, b.column.saturating_sub(pen), t.size);
        if t.knockout {
            sink.knockout_box(s, b, &text);
        } else {
            sink.text(s, t, &text);
        }
        if let Some(stroke) = b.border {
            let [a, .., d] = b.corners;
            self.edges(
                sink,
                s,
                b.corners.windows(2).map(|w| (w[0], w[1])).chain([(d, a)]),
                stroke,
            );
        }
    }

    fn table(&self, sink: &mut Sink, t: &Table, fp: Option<&Footprint>) {
        for c in &t.cells {
            self.text_box(
                sink,
                &TextBox {
                    border: None,
                    ..c.content.clone()
                },
                fp,
            );
        }
        if !self.enabled.contains(t.layer) {
            return;
        }
        let s = Surface::Layer(t.layer);
        let rows = t.cells.len() / t.columns;
        for (i, c) in t.cells.iter().enumerate() {
            let (row, column) = (i / t.columns, i % t.columns);
            let [_, b, c1, d] = c.content.corners;
            let header = t.header.filter(|_| row == 0);
            if c.span.0 > 0 && column + c.span.0 < t.columns {
                header
                    .or(t.column_lines)
                    .inspect(|&stroke| self.edges(sink, s, [(b, c1)], stroke));
            }
            if c.span.1 > 0 && row + c.span.1 < rows {
                header
                    .or(t.row_lines)
                    .inspect(|&stroke| self.edges(sink, s, [(c1, d)], stroke));
            }
        }
        if let Some(stroke) = t.outline {
            let corner = |cell: usize, i: usize| t.cells[cell].content.corners[i];
            let last = t.cells.len() - 1;
            let (a, b) = (corner(0, 0), corner(t.columns - 1, 1));
            let (c, d) = (corner(last, 2), corner(last + 1 - t.columns, 3));
            self.edges(sink, s, [(a, b), (b, c), (c, d), (d, a)], stroke);
        }
    }

    fn edges(
        &self,
        sink: &mut Sink,
        s: Surface,
        edges: impl IntoIterator<Item = (Pt, Pt)>,
        stroke: Stroke,
    ) {
        for (a, b) in edges {
            let line = Geometry::Line(a, b);
            sink.drawing(s, &line, self.look(stroke.width, stroke.style));
        }
    }

    fn dimension(&self, sink: &mut Sink, d: &Dimension, fp: Option<&Footprint>) {
        let layer = d.text.layer;
        if !self.enabled.contains(layer) {
            return;
        }
        let s = Surface::Layer(layer);
        let drawn = dimension::Drawing::new(d, |t| shown(t, self.board, fp, &layer.name()));
        sink.text(s, &drawn.text, &drawn.text.text);
        for (a, b) in drawn.lines {
            sink.line(s, a.vec(), b.vec(), d.line_width as f64);
        }
        if let Some((center, radius)) = drawn.circle {
            let g = Geometry::Circle { center, radius };
            sink.drawing(s, &g, self.look(d.line_width, LineStyle::Solid));
        }
    }
}
