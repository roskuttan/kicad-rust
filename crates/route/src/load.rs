//! Fills the router's world with what lies on a board. What tracks cannot be moved, such as pads,
//! texts and the outline of the board, is made of simple solid shapes.

use crate::item::{Forbids, Hole, Item, LOCKED, Layers, Net, Origin, Stack, Traits};
use crate::places::{CopperLayers, Place};
use crate::rules::BoardRules;
use crate::triangle;
use crate::world::{ROOT, World};
use ecad_board::{
    Board, Fill, Footprint, Geometry, Layer, NetId, Pad, PadKind, PadShape, PadStack, Text, Track,
    Unconnected, Via, ViaKind, Zone,
};
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::angle::rotated;
use ecad_poly::{Corners, Fit, PolySet, edges};
use ecad_rules::{Checker, Item as Thing};
use ecad_shape::item::{self, Outlines, pad_copper};
use ecad_shape::polygon::{Curves, outline};
use ecad_shape::{ArcLine, Shape};
use std::collections::HashSet;
use std::sync::Arc;

/// Counts the things on the board while they are added.
struct Loader<'a> {
    board: &'a Board,
    rules: &'a ecad_rules::Rules,
    outlines: Outlines<'a>,
    max_error: Nm,
    layers: CopperLayers,
    places: Vec<Place>,
    items: Vec<Item>,
    edge_gaps: Vec<Shape>,
    /// The ids of tracks that belong to a tuned pattern, which must stay as it is.
    patterned: HashSet<String>,
}

/// A world with everything on a board that matters to tracks.
pub fn load<'a>(checker: Checker<'a>) -> (World<'a>, Arc<[Place]>, CopperLayers) {
    let Checker { board, rules, .. } = checker;
    let layers = CopperLayers::of(board);
    let mut loader = Loader {
        board,
        rules,
        outlines: Outlines::new(board, rules),
        max_error: rules.settings.setup.max_error,
        layers: layers.clone(),
        places: Vec::new(),
        items: Vec::new(),
        edge_gaps: Vec::new(),
        patterned: patterned(board),
    };
    loader.load();
    let Loader { items, places, edge_gaps, .. } = loader;
    let places: Arc<[Place]> = places.into();
    let answers = BoardRules::new(checker, places.clone(), layers.clone());
    let mut world = World::new(Box::new(answers), BoardRules::largest_clearance(board, rules));
    world.edge_gaps = edge_gaps;
    for item in items {
        if item.is_track() {
            world.add_track(ROOT, item);
        } else {
            world.add(ROOT, item);
        }
    }
    world.mark_junctions();
    world.tidy();
    (world, places, layers)
}

/// The members of tuned patterns and other things that a generator made.
fn patterned(board: &Board) -> HashSet<String> {
    let doc = &board.doc;
    let made = board.others.iter().filter(|(kind, _)| matches!(&**kind, "generated" | "generator"));
    let members = made.filter_map(|(_, node)| doc.find(*node, "members"));
    members.flat_map(|m| doc.args(m)).map(|a| doc.text(a).into_owned()).collect()
}

/// Lists by number, in the order of the file.
fn in_file_order(mut all: Vec<Place>, board: &Board) -> Vec<Place> {
    all.sort_by_key(|p| p.on(board).node());
    all
}

fn numbered<T>(list: &[T], place: impl Fn(u32) -> Place) -> impl Iterator<Item = Place> {
    (0..list.len() as u32).map(place)
}

impl Loader<'_> {
    fn load(&mut self) {
        let board = self.board;
        let mut drawings: Vec<Place> = numbered(&board.shapes, |i| Place::Shape(None, i)).collect();
        drawings.extend(numbered(&board.texts, |i| Place::Text(None, i)));
        drawings.extend(numbered(&board.text_boxes, |i| Place::TextBox(None, i)));
        drawings.extend(numbered(&board.tables, |i| Place::Table(None, i)));
        drawings.extend(numbered(&board.dimensions, |i| Place::Dimension(None, i)));
        drawings.extend(numbered(&board.barcodes, |i| Place::Barcode(None, i)));
        for place in in_file_order(drawings, board) {
            self.add(place);
        }
        numbered(&board.zones, |i| Place::Zone(None, i)).for_each(|z| self.add(z));
        for (n, f) in (0..).zip(&board.footprints) {
            numbered(&f.pads, |i| Place::Pad(n, i)).for_each(|p| self.add(p));
            numbered(&f.zones, |i| Place::Zone(Some(n), i)).for_each(|z| self.add(z));
            let mut parts: Vec<Place> = numbered(&f.shapes, |i| Place::Shape(Some(n), i)).collect();
            parts.extend(numbered(&f.texts, |i| Place::Text(Some(n), i)));
            parts.extend(numbered(&f.text_boxes, |i| Place::TextBox(Some(n), i)));
            parts.extend(numbered(&f.tables, |i| Place::Table(Some(n), i)));
            parts.extend(numbered(&f.dimensions, |i| Place::Dimension(Some(n), i)));
            parts.extend(numbered(&f.barcodes, |i| Place::Barcode(Some(n), i)));
            for place in in_file_order(parts, board) {
                self.add(place);
            }
        }
        let mut tracks: Vec<Place> = numbered(&board.tracks, Place::Track).collect();
        tracks.extend(numbered(&board.vias, Place::Via));
        for place in in_file_order(tracks, board) {
            self.add(place);
        }
    }

    fn add(&mut self, place: Place) {
        let first = self.items.len();
        let thing = place.on(self.board);
        match thing {
            Thing::Track(t) => self.track(t),
            Thing::Via(v) => self.via(v),
            Thing::Pad(f, p) => self.pad(f, p),
            Thing::Zone(_, z) => self.area(z),
            Thing::Shape(f, s) => self.drawing(f, s),
            Thing::Text(f, t) if t.visible => self.text(t, f),
            Thing::TextBox(f, t) => {
                self.text(&t.text, f);
                if let Some(border) = t.border {
                    let sides = edges(&t.corners);
                    let sides = sides.map(|line| Shape::Track { line, width: border.width });
                    self.solids(t.text.layer, sides.collect::<Vec<_>>());
                }
            }
            Thing::Table(_, t) => {
                // The table's own outline comes first in its shape.
                if let Shape::Group(parts) = self.outlines.shape(thing, t.layer) {
                    self.solids(t.layer, parts.into_iter().take(1));
                }
            }
            Thing::Dimension(f, d) => {
                let layer = d.text.layer;
                if !layer.is_copper() {
                    return;
                }
                let name = layer.name();
                let drawn = ecad_scene::DimensionDrawing::new(d, |t| {
                    ecad_scene::shown(t, self.board, f, &name)
                });
                self.solids(
                    layer,
                    drawn.lines.iter().map(|&(a, b)| Shape::track(a, b, d.line_width)),
                );
                let circle = drawn.circle.map(|(center, radius)| Shape::Circle { center, radius });
                self.solids(layer, circle);
                self.text(&drawn.text, f);
            }
            Thing::Barcode(_, b) if b.layer.is_copper() => {
                let shape = self.outlines.shape(thing, b.layer);
                if let Shape::Area(area) = shape {
                    self.solids(
                        b.layer,
                        around(area.polygons(), b.position, b.angle.0, self.max_error),
                    );
                }
            }
            _ => {}
        }
        if self.items.len() > first {
            let origin = self.places.len() as Origin;
            self.places.push(place);
            self.items[first..].iter_mut().for_each(|i| i.parent = Some(origin));
        }
    }

    /// Things that have no net and stay where they are.
    fn solids(&mut self, layer: Layer, shapes: impl IntoIterator<Item = Shape>) {
        let Some(layer) = self.layers.number(layer) else { return };
        let solid = |shape| Item::solid(pt(0, 0), shape, Net::NONE, Layers::one(layer));
        let solids = shapes.into_iter().map(|shape| Item { routable: false, ..solid(shape) });
        self.items.extend(solids);
    }

    fn marker(&self, node: ecad_sexpr::NodeId, is_locked: bool) -> u8 {
        let doc = &self.board.doc;
        let is_patterned = || {
            let id = doc.find(node, "uuid").and_then(|n| doc.arg(n, 0));
            id.is_some_and(|id| self.patterned.contains(&*doc.text(id)))
        };
        if is_locked || !self.patterned.is_empty() && is_patterned() { LOCKED } else { 0 }
    }

    fn track(&mut self, t: &Track) {
        let Some(layer) = self.layers.number(t.layer) else { return };
        let net = net(t.net);
        let mut item = match t.arc().map(|a| ArcLine::new(a, t.width)) {
            Some(arc) => Item::arc(arc, net, layer),
            None => Item::segment(ecad_poly::Segment { a: t.start, b: t.end }, t.width, net, layer),
        };
        item.marker = self.marker(t.node, t.locked);
        item.traits.mask = t.mask_opening.then_some(t.mask_margin);
        self.items.push(item);
    }

    fn via(&mut self, v: &Via) {
        let layers = self.layers.between(v.top, v.bottom);
        let kind = v.kind;
        let size = |l: i16| self.layers.layer(l).map_or(0, |l| v.size_on(l));
        let mut item = Item::via(v.position, layers, size(layers.start), v.drill, net(v.net), kind);
        let doc = &self.board.doc;
        let stack = doc.find(v.node, "padstack");
        let mode = stack.and_then(|s| doc.find(s, "mode")).and_then(|m| doc.arg(m, 0));
        let mode = mode.map_or("", |a| doc.raw(a));
        let is_through = matches!(kind, ViaKind::Through | ViaKind::Micro);
        let stack = match mode {
            "front_inner_back" if is_through => Stack::Inner,
            "front_inner_back" => {
                let inner = Layer::inner(1).unwrap_or(Layer::F_CU);
                item = Item::via(v.position, layers, v.size_on(inner), v.drill, net(v.net), kind);
                Stack::Same
            }
            "custom" => Stack::Each,
            _ => Stack::Same,
        };
        if let Some(via) = &mut item.via {
            via.stack = stack;
            via.ends_only = v.unconnected == Unconnected::EndsOnly;
            via.is_free = doc
                .find(v.node, "free")
                .is_some_and(|n| doc.arg(n, 0).is_none_or(|a| doc.raw(a) != "no"));
            if stack != Stack::Same {
                via.discs.clear();
            }
        }
        if stack != Stack::Same {
            let which = item.shape_layers();
            which.into_iter().for_each(|l| item.set_diameter(l, size(l)));
        }
        item.flashed = 0;
        for l in layers.iter() {
            if self
                .layers
                .layer(l)
                .is_some_and(|layer| self.outlines.has_copper(Thing::Via(v), layer))
            {
                item.flashed |= Layers::one(l).bits();
            }
        }
        item.marker = self.marker(v.node, v.locked);
        self.items.push(item);
    }

    fn pad(&mut self, f: &Footprint, p: &Pad) {
        let (board, last) = (self.board, self.layers.count() - 1);
        let copper: Vec<i16> = self.layers.numbers(p.layers).collect();
        let has_drill = p.drill.is_some_and(|d| d.size.x > 0);
        let layers = match (p.kind, copper.first()) {
            (_, None) if !has_drill => return,
            (PadKind::ThroughHole | PadKind::Mechanical, _) => Layers::new(0, last),
            (_, Some(&first)) => Layers::one(first),
            (_, None) => return,
        };
        let thing = Thing::Pad(f, p);
        let hole = item::hole(thing).filter(|_| has_drill);
        let hole = hole.map(|(line, width)| Shape::Track { line, width });
        let is_castellated = board.doc.find(p.node, "property").and_then(|n| board.doc.arg(n, 0));
        if is_castellated.is_some_and(|a| board.doc.raw(a) == "pad_prop_castellated") {
            self.edge_gaps.extend(hole.clone());
        }
        let hole = hole.map(|shape| Hole { shape, layers: Layers::new(0, last) });
        let traits = Traits {
            net_tie: !self.rules.net_ties(f).is_empty(),
            bare_slot: p.kind == PadKind::Mechanical
                && p.drill.is_some_and(|d| d.size.x != d.size.y),
            free_pad: self.is_free(p),
            ..Traits::default()
        };
        let mut flashed = 0;
        for l in self.layers.all().iter() {
            if self.layers.layer(l).is_some_and(|layer| self.outlines.has_copper(thing, layer)) {
                flashed |= Layers::one(l).bits();
            }
        }
        let parts: Vec<(Layer, Layers)> = match &p.stack {
            PadStack::Same(_) => vec![(Layer::F_CU, layers)],
            PadStack::FrontInnerBack { .. } => {
                let inner = Layer::inner(1).map(|l| (l, Layers::new(1, last - 1)));
                let inner = inner.filter(|_| last > 1);
                [(Layer::F_CU, Layers::one(0))]
                    .into_iter()
                    .chain(inner)
                    .chain([(Layer::B_CU, Layers::one(last))])
                    .collect()
            }
            PadStack::Custom(_) => {
                let each =
                    layers.iter().filter_map(|l| Some((self.layers.layer(l)?, Layers::one(l))));
                each.collect()
            }
        };
        for (on, layers) in parts {
            let copper = p.stack.on(on);
            let mut shapes = pad_copper(p, copper, self.max_error);
            let shape = if shapes.len() == 1 {
                shapes.pop()
            } else {
                let around =
                    Curves { max_error: self.max_error, fit: Fit::Outside }.pad(p, copper, 0);
                around.polygons.into_iter().next().map(|p| Shape::Polygon(p.outline))
            };
            let Some(shape) = shape else { continue };
            // The size of a special pad is only that of the spot in its middle.
            let size = match &copper.shape {
                PadShape::Custom { .. } => shape.bounds().max - shape.bounds().min,
                _ => copper.size,
            };
            let mut item = Item::solid(p.position, shape, net(p.net), layers);
            item.side = (!has_drill).then_some(size.x.min(size.y));
            item.routable = p.kind != PadKind::Mechanical;
            item.traits = Traits { off_center: copper.offset != pt(0, 0), ..traits };
            item.flashed = flashed & layers.bits();
            item.hole = hole.clone();
            self.items.push(item);
        }
    }

    /// Whether a pad has nothing inside of its part, so that anything may touch it.
    fn is_free(&self, p: &Pad) -> bool {
        let doc = &self.board.doc;
        let name = self.board.nets.get(p.net.0 as usize).map_or("", String::as_str);
        let short = name.rsplit('/').next().unwrap_or(name);
        let kind = doc.find(p.node, "pintype").and_then(|n| doc.arg(n, 0));
        short.starts_with("unconnected-(") && kind.is_some_and(|a| doc.text(a) == "free")
    }

    fn area(&mut self, z: &Zone) {
        let Some(keepout) = z.keepout else { return };
        let k = keepout;
        if !(k.tracks || k.vias || k.pads || k.copper || k.footprints) {
            return;
        }
        let area = Some(Forbids { tracks: k.tracks, vias: k.vias });
        let triangles = triangle::triangles(&outline(&z.outline));
        for layer in self.layers.numbers(z.layers).collect::<Vec<_>>() {
            let solids = triangles.iter().map(|t| {
                let shape = Shape::Polygon(t.to_vec());
                let mut item = Item::solid(pt(0, 0), shape, Net::NONE, Layers::one(layer));
                item.routable = false;
                item.traits.area = area;
                item
            });
            self.items.extend(solids);
        }
    }

    fn drawing(&mut self, f: Option<&Footprint>, s: &ecad_board::Shape) {
        let is_edge = s.layers.contains(Layer::EDGE);
        let is_margin = s.layers.contains(Layer::MARGIN);
        let layers = if is_edge || is_margin {
            self.layers.all()
        } else {
            let Some(layer) = self.layers.numbers(s.layers).next() else { return };
            Layers::one(layer)
        };
        let Shape::Group(shapes) = self.outlines.shape(Thing::Shape(f, s), Layer::F_CU) else {
            return;
        };
        let anchors = connection_points(s, &shapes);
        let traits = Traits {
            outline: is_edge,
            net_tie: f.is_some_and(|f| !self.rules.net_ties(f).is_empty()),
            ..Traits::default()
        };
        for mut shape in shapes {
            if is_edge {
                match &mut shape {
                    Shape::Track { width, .. } => *width = 0,
                    Shape::Arc(arc) => arc.width = 0,
                    _ => {}
                }
            }
            let pos = anchors.first().copied().unwrap_or_else(|| middle(shape.bounds()));
            let mut item = Item::solid(pos, shape, net(s.net), layers);
            item.anchors = anchors.clone();
            item.routable = !(is_edge || is_margin);
            item.traits = traits;
            self.items.push(item);
        }
    }

    fn text(&mut self, t: &Text, f: Option<&Footprint>) {
        if self.layers.number(t.layer).is_none() {
            return;
        }
        let shown = ecad_scene::shown(&t.text, self.board, f, &t.layer.name());
        let ink = match item::text(t, &shown, self.max_error) {
            Shape::Group(strokes) => {
                let mut ink = PolySet::new();
                for stroke in strokes {
                    if let Shape::Track { line, width } = stroke {
                        ink.append(ecad_poly::oval(
                            line.a,
                            line.b,
                            width,
                            self.max_error,
                            Fit::Outside,
                        ));
                    }
                }
                self.grown(ink)
            }
            Shape::Area(area) if t.knockout => area.polygons().clone(),
            Shape::Area(area) => self.grown(area.polygons().clone()),
            _ => return,
        };
        if !ink.is_empty() {
            let angle = ecad_scene::text_style(t).angle.0;
            self.solids(t.layer, around(&ink, t.position, angle, 0));
        }
    }

    /// Joins what is drawn and adds the error that round corners may have.
    fn grown(&self, mut ink: PolySet) -> PolySet {
        ink.simplify();
        ink.inflate(self.max_error, Corners::RoundAll, self.max_error);
        ink
    }
}

fn net(net: NetId) -> Net {
    Net::new(net.0)
}

fn middle(r: Rect) -> Pt {
    pt(
        (r.min.x as i64 + (r.max.x as i64 - r.min.x as i64) / 2) as Nm,
        r.min.y + (r.max.y - r.min.y) / 2,
    )
}

/// The box around some areas that is turned by an angle.
fn around(area: &PolySet, center: Pt, angle: f64, margin: Nm) -> Option<Shape> {
    let points = area.rings().flatten();
    let r = Rect::of(points.map(|p| rotated(*p - center, -angle) + center)).grown(margin);
    let corners = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
    let mut corners = PolySet::from(corners.map(|p| rotated(p - center, angle) + center).to_vec());
    corners.simplify();
    corners.polygons.pop().map(|p| Shape::Polygon(p.outline))
}

/// Where tracks can be joined to a drawing.
fn connection_points(s: &ecad_board::Shape, shapes: &[Shape]) -> Vec<Pt> {
    let g = &s.geometry;
    if s.fill == Fill::Solid {
        return vec![match g {
            Geometry::Circle { center, .. } | Geometry::Ellipse { center, .. } => *center,
            Geometry::Line(a, b) => pt((a.x + b.x) / 2, (a.y + b.y) / 2),
            Geometry::Arc(arc) => arc.circle().map_or(arc.mid, |c| c.center.round()),
            _ => middle(shapes.iter().map(Shape::bounds).fold(Rect::EMPTY, Rect::union)),
        }];
    }
    match g {
        Geometry::Line(a, b) => vec![*a, *b],
        Geometry::Bezier(p) => vec![p[0], p[3]],
        Geometry::Arc(arc) => vec![arc.mid, arc.start, arc.end],
        Geometry::Circle { center, radius } => {
            let r = *radius;
            [pt(0, r), pt(r, 0), pt(0, -r), pt(-r, 0)].map(|by| *center + by).to_vec()
        }
        Geometry::Polygon(chain) => chain.points().to_vec(),
        Geometry::Rect { a, b, angle, .. } => {
            let size = *b - *a;
            let corners = [pt(0, 0), pt(size.x, 0), size, pt(0, size.y)];
            corners.map(|p| rotated(p, angle.0) + *a).to_vec()
        }
        Geometry::Ellipse { center, major, minor, rotation, arc: None } => {
            let (sin, cos) = rotation.0.to_radians().sin_cos();
            let (a, b) = (*major as f64, *minor as f64);
            let ends = [
                (a * cos, a * sin),
                (-a * cos, -a * sin),
                (-b * sin, b * cos),
                (b * sin, -b * cos),
            ];
            ends.map(|(x, y)| *center + pt(ecad_geom::round(x), ecad_geom::round(y))).to_vec()
        }
        Geometry::Ellipse { .. } => {
            let mut points = shapes.iter().filter_map(|s| match s {
                Shape::Track { line, .. } => Some(*line),
                _ => None,
            });
            let first = points.next();
            let last = points.next_back().or(first);
            first.map(|f| f.a).into_iter().chain(last.map(|l| l.b)).collect()
        }
    }
}
