//! The shapes of the things on a board.

use crate::polygon::{Curves, outline};
use crate::{ArcLine, Shape};
use ecad_board::{
    Barcode, Board, Dimension, Fill, Footprint, Geometry, Layer, LayerSet, Pad, PadCopper, PadKind, PadShape, Table,
    Text, TextBox, Via, Zone,
};
use ecad_geom::{Angle, Arc, Chain, Nm, Pt, Rect, Vec2, pt, round};
use ecad_poly::angle::rotated;
use ecad_poly::{CornerSet, Corners, Fit, PolySet, Polygon, Ring, Segment, edges};
use ecad_rules::{Checker, Item, Kind, NoShapes, Rules};
use ecad_scene::{BarcodeDrawing, Copper, DimensionDrawing, text_pen, text_style};
use ecad_sexpr::NodeId;
use ecad_text::Style;
use std::collections::HashMap;

/// A rounded pad whose straight sides are shorter than this is a circle.
const SHORTEST_SIDE: Nm = 100;
const MASKS: LayerSet = LayerSet::of(&[Layer::F_MASK, Layer::B_MASK]);

/// Knows the shape of every item on a board.
pub struct Outlines<'a> {
    pub board: &'a Board,
    max_error: Nm,
    copper: Copper,
    /// Where each footprint is in the board's list.
    numbers: HashMap<NodeId, u32>,
    /// Set if rules say how large mask openings are.
    masks: Option<Checker<'a>>,
}

/// How far the straight pieces of an arc in an outline may be off, whatever the board's setup says.
const OUTLINE_ERROR: Nm = 1000;

/// An outline as KiCad keeps it: arcs become straight pieces, and points do not repeat.
pub fn ring_of(chain: &Chain) -> Ring {
    let points = chain.points();
    let mut out = Ring::with_capacity(points.len());
    let mut add = |p: Pt| {
        if out.last() != Some(&p) {
            out.push(p);
        }
    };
    let mut done = 0;
    for &(i, mid) in chain.arcs() {
        let i = i as usize;
        points[done..i.max(done)].iter().for_each(|&p| add(p));
        let arc = Arc { start: points[i], mid, end: points[(i + 1) % points.len()] };
        ecad_poly::arc_points(&arc, 0, OUTLINE_ERROR).into_iter().for_each(&mut add);
        done = i + 1;
    }
    points[done.min(points.len())..].iter().for_each(|&p| add(p));
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// The sides of a closed outline, drawn with a pen.
fn sides(ring: &Ring, width: Nm) -> impl Iterator<Item = Shape> {
    edges(ring).map(move |line| Shape::Track { line, width })
}

fn turned(p: Pt, angle: Angle) -> Pt {
    rotated(p, angle.0)
}

/// The rectangle that four corners span, if its sides are upright.
fn upright(c: &[Pt; 4]) -> Option<Rect> {
    let level = |a: Pt, b: Pt| a.y == b.y;
    let steep = |a: Pt, b: Pt| a.x == b.x;
    let flat = level(c[0], c[1]) && steep(c[1], c[2]) && level(c[2], c[3]) && steep(c[3], c[0]);
    let tall = steep(c[0], c[1]) && level(c[1], c[2]) && steep(c[2], c[3]) && level(c[3], c[0]);
    (flat || tall).then(|| Rect::of([c[0], c[2]]))
}

/// A line or an ellipse, rectangle and so on with its pen.
pub fn drawing(g: &Geometry, width: Nm, filled: bool, max_error: Nm) -> Vec<Shape> {
    let mut out = Vec::new();
    let pen = width > 0 || !filled;
    let mut closed = |ring: Ring| {
        if filled {
            out.push(Shape::Polygon(ring.clone()));
        }
        if pen {
            out.extend(sides(&ring, width));
        }
    };
    match g {
        Geometry::Line(a, b) => out.push(Shape::track(*a, *b, width)),
        Geometry::Arc(arc) => out.push(Shape::Arc(ArcLine::drawn(*arc, width))),
        Geometry::Rect { a, b, radius: 0, angle } => {
            let size = *b - *a;
            let corners = [pt(0, 0), pt(size.x, 0), size, pt(0, size.y)];
            closed(corners.map(|p| turned(p, *angle) + *a).to_vec());
        }
        Geometry::Rect { a, b, radius, angle } => {
            let place = |s: Shape| if angle.0 == 0.0 { s } else { s.placed(Angle::ZERO, -*a).placed(*angle, *a) };
            let r = Rect::of([*a, *b]);
            if filled {
                let ring = ecad_poly::round_rect(r.min, r.max - r.min, *radius, max_error);
                out.push(place(Shape::Polygon(ring)));
            }
            if pen {
                let (lines, arcs) = rounded_parts(*a, *b, *radius);
                out.extend(lines.into_iter().map(|(a, b)| place(Shape::track(a, b, width))));
                out.extend(arcs.into_iter().map(|arc| place(Shape::arc(arc, width))));
            }
        }
        Geometry::Circle { center, radius } => {
            if filled {
                out.push(Shape::Circle { center: *center, radius: *radius });
            }
            if pen {
                let start = *center + pt(*radius, 0);
                out.push(Shape::Arc(ArcLine::around(*center, start, Angle(360.0), width)));
            }
        }
        Geometry::Polygon(chain) => closed(ring_of(chain)),
        Geometry::Bezier(_) | Geometry::Ellipse { arc: Some(_), .. } => {
            let points = curve(g, max_error);
            out.extend(points.windows(2).map(|w| Shape::track(w[0], w[1], width)));
        }
        Geometry::Ellipse { arc: None, .. } => closed(curve(g, max_error)),
    }
    out
}

/// The points of a Bézier curve or an ellipse. The first point of a whole ellipse is not repeated.
pub(crate) fn curve(g: &Geometry, max_error: Nm) -> Vec<Pt> {
    match g {
        Geometry::Bezier(p) => {
            ecad_poly::bezier(p.map(Pt::vec), max_error).into_iter().map(Vec2::round).collect()
        }
        Geometry::Ellipse { center, major, minor, rotation, arc } => {
            let (major, minor) = ((*major).max(1), (*minor).max(1));
            let part = arc.map(|(from, to)| (from.0, to.0));
            if major < minor {
                let part = part.map(|(from, to)| (from - 90.0, to - 90.0));
                return ecad_poly::ellipse(*center, minor, major, rotation.0 + 90.0, part, max_error);
            }
            ecad_poly::ellipse(*center, major, minor, rotation.0, part, max_error)
        }
        _ => Vec::new(),
    }
}

/// The straight sides and the corners of a rectangle with rounded corners, before it is turned.
pub(crate) fn rounded_parts(a: Pt, b: Pt, radius: Nm) -> (Vec<(Pt, Pt)>, Vec<Arc>) {
    let r = Rect::of([a, b]);
    let size = r.max - r.min;
    let radius = radius.min(size.x.min(size.y) / 2);
    let (left, top, right, bottom) =
        (r.min.x + radius, r.min.y + radius, r.max.x - radius, r.max.y - radius);
    let lines = [
        (pt(left, r.min.y), pt(right, r.min.y)),
        (pt(r.max.x, top), pt(r.max.x, bottom)),
        (pt(right, r.max.y), pt(left, r.max.y)),
        (pt(r.min.x, bottom), pt(r.min.x, top)),
    ];
    let corners = [
        (pt(left, top), pt(-radius, 0)),
        (pt(right, top), pt(0, -radius)),
        (pt(right, bottom), pt(radius, 0)),
        (pt(left, bottom), pt(0, radius)),
    ];
    let arcs = corners.map(|(center, start)| ArcLine::around(center, center + start, Angle(90.0), 0).arc);
    (lines.into_iter().filter(|(a, b)| a != b).collect(), arcs.to_vec())
}

/// The strokes or letters of a text, which `shown` gives with its names filled in.
pub fn text(t: &Text, shown: &str, max_error: Nm) -> Shape {
    if t.knockout {
        return Shape::Area(text_area(t, shown, Curves { max_error, fit: Fit::Inside }).into());
    }
    if !t.drawn.is_empty() {
        return Shape::Area(letters(t).into());
    }
    let mut out = Vec::new();
    strokes(t, shown, |a, b, width| out.push(Shape::track(a, b, width)));
    Shape::Group(out)
}

fn strokes(t: &Text, shown: &str, mut line: impl FnMut(Pt, Pt, Nm)) {
    // KiCad places the letters as if they had the width that the user set, or none.
    let style = Style { pen: t.thickness.unwrap_or(0), ..text_style(t) };
    let pen = text_pen(t);
    // KiCad cuts off fractions here.
    let whole = |v: Vec2| pt(v.x as Nm, v.y as Nm);
    ecad_text::layout(shown, t.position, &style, |stroke| {
        for w in stroke.windows(2) {
            line(whole(w[0]), whole(w[1]), pen);
        }
    });
}

/// The letters of an outline font as they were last drawn.
fn letters(t: &Text) -> PolySet {
    let letters = t.drawn.iter().filter_map(|chains| {
        let mut rings = chains.iter().map(ring_of);
        Some(Polygon { outline: rings.next()?, holes: rings.collect() })
    });
    PolySet { polygons: letters.collect() }
}

/// All that is drawn of a text, joined.
fn ink(t: &Text, shown: &str, curves: Curves) -> PolySet {
    let mut ink = letters(t);
    if t.drawn.is_empty() {
        strokes(t, shown, |a, b, width| ink.append(curves.track(a, b, width)));
    }
    ink.simplify();
    ink
}

/// What a text covers.
fn text_area(t: &Text, shown: &str, curves: Curves) -> PolySet {
    let mut ink = ink(t, shown, curves);
    if t.knockout {
        let mut out = text_hull(t, &ink, knockout_margin(t));
        out.subtract(&ink);
        return out;
    }
    if curves.fit == Fit::Outside {
        ink.inflate(curves.max_error, Corners::RoundAll, curves.max_error);
    }
    ink
}

/// The box around a text, turned with it.
fn text_hull(t: &Text, ink: &PolySet, margin: Nm) -> PolySet {
    if ink.is_empty() {
        return PolySet::new();
    }
    let angle = text_style(t).angle;
    let mut flat = ink.clone();
    flat.map(|p| turned(p - t.position, -angle) + t.position);
    let r = flat.bounds().grown(margin);
    let corners = [r.min, pt(r.min.x, r.max.y), r.max, pt(r.max.x, r.min.y)];
    corners.map(|p| turned(p - t.position, angle) + t.position).to_vec().into()
}

/// How much larger than its text the box of a knocked out text is.
fn knockout_margin(t: &Text) -> Nm {
    round(text_style(t).pen as f64 / 2.0).max(round(t.size.y as f64 / 9.0))
}


/// The hole of a pad or via as a line drawn with a pen: a point for a round hole.
pub fn hole(item: Item<'_>) -> Option<(Segment, Nm)> {
    match item {
        Item::Via(v) => Some((Segment { a: v.position, b: v.position }, v.drill)),
        Item::Pad(_, p) => {
            let size = p.drill.filter(|_| item.has_hole())?;
            let half = half(size.size);
            let radius = if size.slot { half.x.min(half.y) } else { half.x };
            let reach = if size.slot { half - pt(radius, radius) } else { pt(0, 0) };
            let reach = turned(reach, p.angle);
            Some((Segment { a: p.position - reach, b: p.position + reach }, radius * 2))
        }
        _ => None,
    }
}

/// The copper of a zone on a layer.
pub fn poured(z: &Zone, layer: Layer) -> PolySet {
    let fills = z.fills.iter().filter(|f| f.layer == layer);
    let fills = fills.map(|f| Polygon::new(f.outline.points().to_vec()));
    let mut copper = PolySet { polygons: fills.collect() };
    if z.fill_pen > 1 {
        copper.inflate_fractured(z.fill_pen / 2, Corners::RoundAll, 2500);
    }
    copper
}

fn track_of((line, width): (Segment, Nm)) -> Shape {
    Shape::Track { line, width }
}

impl<'a> Outlines<'a> {
    pub fn new(board: &'a Board, rules: &'a Rules) -> Outlines<'a> {
        let masks = rules.has(Kind::MaskExpansion).then(|| rules.on(board, &NoShapes));
        Outlines { masks, ..Outlines::without_rules(board, rules.settings.setup.max_error) }
    }

    /// Mask openings are only as large as the items themselves say.
    pub fn without_rules(board: &'a Board, max_error: Nm) -> Outlines<'a> {
        let numbers = board.footprints.iter().zip(0..).map(|(f, i)| (f.node, i)).collect();
        Outlines { board, max_error, copper: Copper::new(board), numbers, masks: None }
    }

    /// Whether a pad or via has copper on a layer. Otherwise only its hole counts there.
    pub fn has_copper(&self, item: Item<'_>, layer: Layer) -> bool {
        match item {
            Item::Pad(_, p) if !p.layers.contains(layer) => false,
            // Openings in the mask are there even where the copper is not.
            Item::Pad(_, p) if MASKS.contains(layer) && p.kind == PadKind::ThroughHole => true,
            Item::Pad(_, p) if !layer.is_copper() && p.kind == PadKind::Mechanical => true,
            Item::Pad(f, p) => {
                let copper = match layer {
                    Layer::F_MASK | Layer::F_PASTE | Layer::F_SILK | Layer::F_ADHES => Layer::F_CU,
                    Layer::B_MASK | Layer::B_PASTE | Layer::B_SILK | Layer::B_ADHES => Layer::B_CU,
                    l => l,
                };
                let number = self.numbers.get(&f.node).copied().unwrap_or(u32::MAX);
                self.copper.has_pad(number, p, copper)
            }
            Item::Via(_) if !layer.is_copper() => item.layers(self.board).contains(layer),
            Item::Via(v) => v.layers().contains(layer) && self.copper.has_via(v, layer),
            _ => false,
        }
    }


    /// How much larger than its copper the mask opening over an item is on each side.
    pub fn mask_growth(&self, item: Item<'_>, layer: Layer) -> Nm {
        let own_layer = if layer.is_back() { Layer::B_CU } else { Layer::F_CU };
        let (from, own, width) = match item {
            Item::Pad(_, p) if !p.layers.iter().any(Layer::is_copper) => return 0,
            Item::Pad(f, p) => {
                let size = p.stack.on(own_layer).size;
                (layer, p.margins.or(f.margins).mask, size.x.min(size.y))
            }
            Item::Track(t) => (t.layer, t.mask_margin, t.width),
            Item::Via(v) => (v.top, None, v.size_on(v.top)),
            Item::Shape(_, s) => {
                let width = if s.fill == Fill::None { s.width } else { i32::MAX };
                (own_layer, s.mask_margin, width)
            }
            _ => return 0,
        };
        let ruled = self.masks.as_ref().map(|c| {
            let limit = c.eval(Kind::MaskExpansion, item, None, Some(from));
            limit.and_then(|l| l.range.opt)
        });
        let board = || self.board.margins.mask;
        let growth = match (ruled, item) {
            (Some(ruled), Item::Pad(..)) => ruled,
            (Some(ruled), Item::Via(_)) => ruled.or_else(board),
            (Some(ruled), _) => ruled.or(own).or_else(board),
            (None, _) => own.or_else(board),
        };
        growth.unwrap_or(0).max(-(width / 2))
    }

    /// The shape of an item on a layer. Items that are not there may still have one.
    pub fn shape(&self, item: Item<'_>, layer: Layer) -> Shape {
        self.shape_with(item, layer, self.has_copper(item, layer))
    }

    /// The same, but `copper` says whether a pad or via has copper there or only a hole.
    pub fn shape_with(&self, item: Item<'_>, layer: Layer, copper: bool) -> Shape {
        let is_mask = MASKS.contains(layer);
        let grown = |width: Nm| if is_mask { width + 2 * self.mask_growth(item, layer) } else { width };
        match item {
            Item::Pad(_, p) => self.pad(item, p, layer, copper),
            Item::Track(t) => {
                let width = grown(t.width);
                match t.arc().map(|a| ArcLine::new(a, width)) {
                    Some(arc) if !arc.is_straight() => Shape::Arc(arc),
                    _ => Shape::track(t.start, t.end, width),
                }
            }
            Item::Via(v) => self.via(item, v, layer, copper),
            Item::Zone(_, z) if z.keepout.is_some() => Shape::Area(outline(&z.outline).into()),
            Item::Zone(_, z) => Shape::Area(poured(z, layer).into()),
            Item::Shape(_, s) => {
                let on_copper = s.layers.iter().any(Layer::is_copper);
                let pen = if on_copper { grown(s.width) } else { s.width };
                self.drawn(s, pen)
            }
            Item::Text(f, t) => text(t, &self.shown(t, f), self.max_error),
            Item::TextBox(f, t) => self.text_box(t, f),
            Item::Table(_, t) => table(t),
            Item::Dimension(f, d) => self.dimension(d, f),
            Item::Barcode(f, b) => Shape::Area(self.barcode(b, f).into()),
            Item::Target(t) => Shape::Circle { center: t.position, radius: t.size / 2 },
            Item::Footprint(f) => {
                let own = Item::parts(f).filter(|i| matches!(i, Item::Pad(..) | Item::Shape(..)));
                Shape::Group(own.map(|i| self.shape(i, layer)).collect())
            }
            Item::Other(..) | Item::Board => Shape::Group(Vec::new()),
        }
    }

    /// A drawing with the figures at its ends. KiCad does not widen the drawing itself for mask
    /// layers, only the figures.
    fn drawn(&self, s: &ecad_board::Shape, pen: Nm) -> Shape {
        let filled = s.fill != Fill::None;
        let mut out = if let Some(points) = cut_curve(s, pen, self.max_error) {
            points.windows(2).map(|w| Shape::track(w[0], w[1], s.width)).collect()
        } else {
            let body = ecad_scene::line_body(&s.geometry, &s.ends, pen);
            body.map_or_else(Vec::new, |g| drawing(&g, s.width, filled, self.max_error))
        };
        for f in ecad_scene::line_figures(&s.geometry, &s.ends, pen) {
            if f.filled {
                if f.pen > 0 {
                    out.extend(sides(&f.points, f.pen));
                }
                out.push(Shape::Polygon(f.points));
            } else {
                out.extend(f.points.windows(2).map(|w| Shape::track(w[0], w[1], f.pen)));
            }
        }
        Shape::Group(out)
    }

    fn shown(&self, t: &Text, f: Option<&Footprint>) -> String {
        ecad_scene::shown(&t.text, self.board, f, &t.layer.name())
    }

    fn via(&self, item: Item<'_>, v: &Via, layer: Layer, copper: bool) -> Shape {
        let diameter = if !copper {
            v.drill
        } else if MASKS.contains(layer) {
            let copper = if layer.is_back() { Layer::B_CU } else { Layer::F_CU };
            v.size_on(copper) + 2 * self.mask_growth(item, layer)
        } else {
            v.size_on(layer)
        };
        Shape::Circle { center: v.position, radius: diameter / 2 }
    }

    fn pad(&self, item: Item<'_>, p: &Pad, layer: Layer, copper: bool) -> Shape {
        let bore = || Shape::Group(hole(item).map(track_of).into_iter().collect());
        let plated = p.kind == PadKind::ThroughHole;
        if layer == Layer::EDGE {
            return if plated || p.kind == PadKind::Mechanical { bore() } else { Shape::Group(Vec::new()) };
        }
        if plated && !copper {
            return bore();
        }
        let copper = p.stack.on(layer);
        let growth = if MASKS.contains(layer) { self.mask_growth(item, layer) } else { 0 };
        if growth != 0 {
            let opening = Curves { max_error: self.max_error, fit: Fit::Outside }.pad(p, copper, growth);
            return Shape::Group(opening.polygons.into_iter().map(|p| Shape::Polygon(p.outline)).collect());
        }
        Shape::Group(pad_copper(p, copper, self.max_error))
    }

    /// A knocked out box counts as solid. KiCad counts the text and the border, also a border that is not shown.
    fn text_box(&self, t: &TextBox, f: Option<&Footprint>) -> Shape {
        let pen = text_pen(&t.text);
        let shown = self.shown(&t.text, f);
        let shown = ecad_text::wrap(&shown, t.column.saturating_sub(pen), t.text.size);
        let mut out = vec![text(&Text { knockout: false, ..t.text.clone() }, &shown, self.max_error)];
        if t.text.knockout {
            out = vec![Shape::Polygon(t.corners.to_vec())];
        }
        if let Some(border) = t.border {
            out.extend(sides(&t.corners.to_vec(), border.width));
        }
        Shape::Group(out)
    }

    /// The lines count with no width, as in KiCad.
    fn dimension(&self, d: &Dimension, f: Option<&Footprint>) -> Shape {
        let layer = d.text.layer.name();
        let drawn = DimensionDrawing::new(d, |t| ecad_scene::shown(t, self.board, f, &layer));
        let words = Text { knockout: false, ..drawn.text };
        let mut out = vec![text(&words, &words.text, self.max_error)];
        out.extend(drawn.lines.iter().map(|&(a, b)| Shape::track(a, b, 0)));
        out.extend(drawn.circle.map(|(center, radius)| Shape::Circle { center, radius }));
        Shape::Group(out)
    }

    fn barcode(&self, b: &Barcode, f: Option<&Footprint>) -> PolySet {
        let shown = ecad_scene::shown(&b.text.text, self.board, f, &b.layer.name());
        let Some(drawn) = BarcodeDrawing::new(b, &shown) else { return PolySet::new() };
        let mut marks = PolySet::new();
        drawn.marks.into_iter().for_each(|r| marks.push(r));
        marks.simplify();
        if let Some(frame) = drawn.frame {
            let mut dark = PolySet::from(frame.to_vec());
            dark.subtract(&marks);
            marks = dark;
        }
        marks
    }

    /// The room an item takes on a layer, grown by `grow`. Texts count as the box around them. The
    /// parts may overlap.
    pub fn polygons(&self, item: Item<'_>, layer: Layer, grow: Nm, fit: Fit) -> PolySet {
        self.polygons_with(item, layer, grow, Curves { max_error: self.max_error, fit })
    }

    /// The same, but following curves as exactly as told.
    pub fn polygons_with(&self, item: Item<'_>, layer: Layer, grow: Nm, curves: Curves) -> PolySet {
        let Curves { max_error, fit } = curves;
        match item {
            Item::Pad(_, p) => curves.pad(p, p.stack.on(layer), grow),
            Item::Track(t) => {
                let width = t.width + 2 * grow;
                t.arc().map_or_else(|| curves.track(t.start, t.end, width), |a| curves.arc(&a, width))
            }
            Item::Via(v) => curves.circle(v.position, v.size_on(layer) / 2 + grow),
            Item::Zone(_, z) => {
                let mut copper = poured(z, layer);
                if grow > 0 {
                    let extra = if fit == Fit::Outside { max_error } else { 0 };
                    copper.inflate_fractured(grow + extra, Corners::RoundAll, max_error);
                }
                copper
            }
            Item::Shape(_, s) => curves.drawing(&s.geometry, s.width, s.fill != Fill::None, grow),
            Item::Text(f, t) => {
                text_hull(t, &text_area(t, &self.shown(t, f), curves), grow)
            }
            Item::TextBox(_, t) => curves.boxed(t, grow),
            Item::Table(_, t) => {
                let lines = [t.outline, t.header, t.row_lines, t.column_lines];
                let widest = lines.into_iter().flatten().map(|s| s.width / 2).max();
                let mut out = PolySet::new();
                t.cells.iter().for_each(|c| out.append(curves.boxed(&c.content, grow + widest.unwrap_or(0))));
                out
            }
            Item::Dimension(f, d) => {
                let layer = d.text.layer.name();
                let drawn = DimensionDrawing::new(d, |t| ecad_scene::shown(t, self.board, f, &layer));
                let mut out = PolySet::new();
                drawn.lines.iter().for_each(|&(a, b)| out.append(curves.track(a, b, d.line_width + 2 * grow)));
                if let Some((center, radius)) = drawn.circle {
                    out.append(curves.circle(center, radius + d.line_width / 2 + grow));
                }
                out
            }
            Item::Target(t) => curves.circle(t.position, t.size / 2 + t.width / 2 + grow),
            Item::Barcode(f, b) => {
                let mut marks = self.barcode(b, f);
                if grow != 0 {
                    marks.inflate(grow, Corners::ChamferAcute, max_error);
                }
                marks
            }
            Item::Footprint(_) | Item::Other(..) | Item::Board => PolySet::new(),
        }
    }

    /// The room that a zone leaves around a text or drawing, or around the lines of a drawing as if
    /// they had no width. Only the letters of a cut out text are left free.
    pub fn moat(&self, item: Item<'_>, layer: Layer, grow: Nm, thin: bool) -> PolySet {
        let curves = Curves { max_error: self.max_error, fit: Fit::Outside };
        match item {
            Item::Text(_, t) if !t.visible => PolySet::new(),
            Item::Text(f, t) if t.knockout => {
                ink(t, &self.shown(t, f), Curves { fit: Fit::Inside, ..curves })
            }
            Item::Shape(_, s) => ended(s, if thin { 0 } else { s.width }, grow, curves),
            Item::Barcode(f, b) => {
                let shown = ecad_scene::shown(&b.text.text, self.board, f, &b.layer.name());
                let mut bare = b.clone();
                bare.text.visible = false;
                let mut out = PolySet::new();
                let (Some(symbol), Some(all)) = (BarcodeDrawing::new(&bare, &shown), BarcodeDrawing::new(b, &shown))
                else {
                    return out;
                };
                let (symbol, letters) = all.marks.split_at(symbol.marks.len());
                for part in [symbol, letters].into_iter().filter(|p| !p.is_empty()) {
                    // KiCad turns the upright box around marks that are turned already.
                    let r = Rect::of(part.iter().flatten().copied()).grown(grow);
                    let corners = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
                    out.push(corners.map(|p| turned(p - b.position, b.angle) + b.position).to_vec());
                }
                out
            }
            Item::Dimension(f, d) => {
                let mut out = self.polygons(item, layer, grow, Fit::Outside);
                let name = d.text.layer.name();
                let words = DimensionDrawing::new(d, |t| ecad_scene::shown(t, self.board, f, &name)).text;
                out.append(text_hull(&words, &text_area(&words, &words.text, curves), grow));
                out
            }
            Item::Target(t) => {
                let part = |n: f64| round(t.size as f64 / n);
                let (reach, radius) = if t.diagonal { (part(1.5), part(2.0)) } else { (part(2.0), part(3.0)) };
                let angle = Angle(if t.diagonal { 45.0 } else { 0.0 });
                let width = if thin { 0 } else { t.width };
                let line = |end: Pt| {
                    let [a, b] = [-end, end].map(|p| turned(p, angle) + t.position);
                    curves.drawing(&Geometry::Line(a, b), width, false, grow)
                };
                let mut out = line(pt(reach, 0));
                out.append(line(pt(0, reach)));
                let circle = Geometry::Circle { center: t.position, radius };
                out.append(curves.drawing(&circle, width, false, grow));
                out
            }
            _ => self.polygons(item, layer, grow, Fit::Outside),
        }
    }

    /// Everything of a footprint that is on a layer: its pads, drawings and visible texts.
    pub fn footprint(&self, f: &'a Footprint, layer: Layer, fit: Fit) -> PolySet {
        let curves = Curves { max_error: self.max_error, fit };
        let mut out = PolySet::new();
        for item in Item::parts(f) {
            match item {
                Item::Pad(_, p) if self.has_copper(item, layer) => {
                    let grow = if MASKS.contains(layer) { self.mask_growth(item, layer) } else { 0 };
                    out.append(curves.pad(p, p.stack.on(layer), grow));
                }
                Item::Shape(..) | Item::Barcode(..) if item.layers(self.board).contains(layer) => {
                    out.append(self.polygons(item, layer, 0, fit));
                }
                Item::Text(_, t) if t.layer == layer && t.visible => {
                    out.append(text_area(t, &self.shown(t, Some(f)), curves));
                }
                Item::TextBox(_, t) if t.text.layer == layer => out.append(curves.boxed(t, 0)),
                _ => {}
            }
        }
        out
    }

    /// Every item that is on a layer.
    pub fn on(&self, layer: Layer) -> impl Iterator<Item = Item<'a>> {
        let board = self.board;
        Item::all(board).filter(move |i| i.layers(board).contains(layer))
    }
}

/// The points of a curve that stops before the figures at its ends. `None` for anything else.
/// KiCad cuts off the fractions of these points and rounds those of a whole curve.
fn cut_curve(s: &ecad_board::Shape, pen: Nm, max_error: Nm) -> Option<Vec<Pt>> {
    let Geometry::Bezier(p) = &s.geometry else { return None };
    let part = ecad_scene::curve_body(p, &s.ends, pen);
    if part == Some(p.map(Pt::vec)) {
        return None;
    }
    let points = part.map_or_else(Vec::new, |part| ecad_poly::bezier(part, max_error));
    Some(points.into_iter().map(|v| pt(v.x as Nm, v.y as Nm)).collect())
}

/// A drawing with the figures at its ends, drawn with a pen of some width and grown.
fn ended(s: &ecad_board::Shape, pen: Nm, grow: Nm, curves: Curves) -> PolySet {
    let mut out = PolySet::new();
    if let Some(points) = cut_curve(s, pen, curves.max_error) {
        points.windows(2).for_each(|w| out.append(curves.track(w[0], w[1], pen + 2 * grow)));
    } else if let Some(g) = ecad_scene::line_body(&s.geometry, &s.ends, pen) {
        out = curves.drawing(&g, pen, s.fill != Fill::None, grow);
    }
    for f in ecad_scene::line_figures(&s.geometry, &s.ends, pen) {
        let width = f.pen + 2 * grow;
        if !f.filled {
            f.points.windows(2).for_each(|w| out.append(curves.track(w[0], w[1], width)));
            continue;
        }
        out.append(curves.filled(f.points.clone(), 2 * grow));
        if f.pen > 0 {
            edges(&f.points).for_each(|e| out.append(curves.track(e.a, e.b, width)));
        }
    }
    out
}

/// KiCad starts at the lower edge of the first row.
fn table(t: &Table) -> Shape {
    let at = |row: usize, column: usize| t.cells.get(row * t.columns + column).map(|c| c.content.corners);
    let rows = t.cells.len() / t.columns.max(1);
    if rows == 0 {
        return Shape::Group(Vec::new());
    }
    let (last_row, last) = (rows - 1, t.columns - 1);
    let corners = [(0, 0, 3), (0, last, 2), (last_row, last, 2), (last_row, 0, 3)];
    let corners = corners.iter().filter_map(|&(r, c, corner)| Some(at(r, c)?[corner]));
    let mut out = vec![Shape::Polygon(corners.collect())];
    out.extend(ecad_scene::table_lines(t).into_iter().map(|(a, b, s)| Shape::track(a, b, s.width)));
    Shape::Group(out)
}

/// The middle of a pad's copper.
pub fn pad_center(p: &Pad, copper: &PadCopper) -> Pt {
    if copper.offset == pt(0, 0) { p.position } else { p.position + turned(copper.offset, p.angle) }
}

/// KiCad rounds the halves of some sizes and cuts off the fraction of others.
fn half(p: Pt) -> Pt {
    p.vec().scaled(0.5).round()
}

/// The copper of a pad as the shapes that clearances are measured to.
pub fn pad_copper(p: &Pad, copper: &PadCopper, max_error: Nm) -> Vec<Shape> {
    let center = pad_center(p, copper);
    let size = copper.size;
    let oval = |size: Pt| {
        let half = half(size);
        let radius = half.x.min(half.y);
        let reach = turned(half - pt(radius, radius), p.angle);
        Shape::track(center - reach, center + reach, radius * 2)
    };
    let boxed = |radius: Nm, slant: Pt| {
        let half = pt(size.x / 2, size.y / 2) - pt(radius, radius);
        if radius > 0 && half.x < SHORTEST_SIDE && half.y < SHORTEST_SIDE {
            return vec![Shape::Circle { center, radius }];
        }
        let corners = [
            pt(-half.x - slant.y, half.y + slant.x),
            pt(half.x + slant.y, half.y - slant.x),
            pt(half.x - slant.y, -half.y + slant.x),
            pt(-half.x + slant.y, -half.y - slant.x),
        ]
        .map(|c| turned(c, p.angle) + center);
        let body = upright(&corners).map_or_else(|| Shape::Polygon(corners.to_vec()), Shape::Rect);
        let mut out = vec![body];
        if radius > 0 {
            out.extend(sides(&corners.to_vec(), radius * 2));
        }
        out
    };
    let radius = |ratio: f64| round(size.x.min(size.y) as f64 * ratio);
    match &copper.shape {
        PadShape::Circle => vec![Shape::Circle { center, radius: size.x / 2 }],
        PadShape::Oval if size.x == size.y => vec![Shape::Circle { center, radius: size.x / 2 }],
        PadShape::Oval => vec![oval(size)],
        PadShape::Rect => boxed(0, pt(0, 0)),
        PadShape::Trapezoid { delta } => boxed(0, half(*delta)),
        PadShape::RoundRect { radius_ratio } => boxed(radius(*radius_ratio), pt(0, 0)),
        PadShape::ChamferedRect { radius_ratio, chamfer_ratio, corners } => {
            let cut = [corners.top_left, corners.top_right, corners.bottom_right, corners.bottom_left];
            let look = CornerSet { radius: radius(*radius_ratio), chamfer: *chamfer_ratio, cut };
            let ring = ecad_poly::rect(center, size, p.angle, &look, 0, max_error, Fit::Inside);
            vec![Shape::Polygon(ring)]
        }
        PadShape::Custom { round_anchor, shapes } => {
            let anchor = if *round_anchor {
                vec![Shape::Circle { center, radius: size.x / 2 }]
            } else {
                boxed(0, pt(0, 0))
            };
            let parts = shapes.iter().flat_map(|s| {
                drawing(&s.geometry, s.width, s.fill != Fill::None, max_error)
            });
            anchor.into_iter().chain(parts.map(|s| s.placed(p.angle, center))).collect()
        }
    }
}


/// The part of the file that describes a pad's copper on a layer.
pub fn copper_node(board: &Board, p: &Pad, layer: Layer) -> Option<NodeId> {
    let doc = &board.doc;
    if layer == Layer::F_CU {
        return Some(p.node);
    }
    let Some(stack) = doc.find(p.node, "padstack") else { return Some(p.node) };
    let is_layer = |name: &str| name == layer.name() || name == "Inner" && !layer.is_outer_copper();
    doc.find_all(stack, "layer").find(|&n| doc.arg(n, 0).is_some_and(|a| is_layer(&doc.text(a))))
}

/// The spokes that are drawn in a custom pad.
pub fn own_spokes(board: &Board, p: &Pad, layer: Layer) -> Vec<Segment> {
    let doc = &board.doc;
    if !matches!(p.stack.on(layer).shape, PadShape::Custom { .. }) {
        return Vec::new();
    }
    let Some(parts) = copper_node(board, p, layer).and_then(|n| doc.find(n, "primitives")) else {
        return Vec::new();
    };
    let point = |n: NodeId, name| {
        let at = doc.find(n, name)?;
        let number = |i| ecad_geom::parse_mm(doc.raw(doc.arg(at, i)?));
        Some(pt(number(0)?, number(1)?))
    };
    let lines = doc.find_all(parts, "gr_vector");
    lines.filter_map(|n| Some(Segment { a: point(n, "start")?, b: point(n, "end")? })).collect()
}
