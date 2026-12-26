//! What is different between a footprint on a board and the same one in its library.

use ecad_board::{
    Barcode, Board, Drill, Fill, Footprint, Geometry, Layer, LayerSet, Pad, PadCopper, PadKind, PadShape, PadStack,
    Shape, Zone, net_tie_groups,
};
use ecad_geom::{Angle, Arc, Chain, Nm, Pt, Rect, parse_mm, pt};
use ecad_rules::Item;
use ecad_sexpr::{Doc, NodeId};
use std::cmp::Reverse;

/// Places may differ by this much, because footprints are turned and numbers are rounded.
const TINY: Nm = 10;
/// The middle of an arc depends more on how its ends were rounded.
const TINY_ARC: Nm = 500;
const TINY_NUMBER: f64 = 1e-5;
/// Before this version of the file format, only parts without holes said what they are.
const HAS_KINDS: u32 = 20200826;

/// A footprint in its file. What it gives is as seen from the front, and not turned.
pub(crate) struct Side<'a> {
    pub board: &'a Board,
    pub doc: &'a Doc,
    pub version: u32,
    pub footprint: &'a Footprint,
}

/// Goes through the footprint on the board `a` and the one from its library `b`. `name` says what
/// people call a part of the first. What belongs to the design and not to the part, such as texts
/// and own clearances, is not looked at.
pub(crate) fn differences(a: &Side, b: &Side, name: &dyn Fn(Item) -> String) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut note = |is_other: bool, words: &str| {
        if is_other {
            out.push(words.to_owned());
        }
    };
    let bridges = "allow_soldermask_bridges";
    note(a.mounting() != b.mounting(), "Footprint types differ.");
    note(
        a.footprint.has_attribute(bridges) != b.footprint.has_attribute(bridges),
        "'Allow bridged solder mask apertures between pads' settings differ.",
    );
    note(a.words("stackup") != b.words("stackup"), "Footprint stackup differs.");
    note(a.net_ties() != b.net_ties(), "Net tie pad groups differ.");
    out.extend(shapes(a, b, name));
    out.extend(barcodes(a, b, name));
    out.extend(pads(a, b));
    out.extend(zones(a, b, name));
    counted(out)
}

/// Tells each thing once, and how often it was there.
fn counted(all: Vec<String>) -> Vec<String> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for words in all {
        match out.iter_mut().find(|(w, _)| *w == words) {
            Some((_, n)) => *n += 1,
            None => out.push((words, 1)),
        }
    }
    let with_number = |(words, n): (String, usize)| match n {
        1 => words,
        n => format!("{} ({n} times).", words.trim_end_matches('.')),
    };
    out.into_iter().map(with_number).collect()
}

fn count(what: &str, a: usize, b: usize) -> String {
    format!("{what} count differs: {a} on the board, {b} in the library.")
}

fn shapes(a: &Side, b: &Side, name: &dyn Fn(Item) -> String) -> Vec<String> {
    let (own, others) = (&a.footprint.shapes, &b.footprint.shapes);
    if own.len() != others.len() {
        return vec![count("Graphic item", own.len(), others.len())];
    }
    let drawn = |side: &Side, all: &[Shape]| all.iter().map(|s| side.shape(s)).collect::<Vec<_>>();
    let (x, y) = (drawn(a, own), drawn(b, others));
    let (left, _) = unmatched(x.len(), y.len(), |i, k| x[i].is_like(&y[k]));
    left.into_iter().map(|i| format!("{} differs.", name(Item::Shape(Some(a.footprint), &own[i])))).collect()
}

fn barcodes(a: &Side, b: &Side, name: &dyn Fn(Item) -> String) -> Vec<String> {
    let (own, others) = (&a.footprint.barcodes, &b.footprint.barcodes);
    if own.len() != others.len() {
        return vec![count("Barcode", own.len(), others.len())];
    }
    let correction = |side: &Side, c: &Barcode| side.word(c.text.node, "ecc_level");
    let is_like = |x: &Barcode, y: &Barcode| {
        x.text.text == y.text.text
            && is_near(a.point(x.position), b.point(y.position), TINY)
            && (x.size, x.text.size, x.kind) == (y.size, y.text.size, y.kind)
            && correction(a, x) == correction(b, y)
    };
    let (left, _) = unmatched(own.len(), others.len(), |i, k| is_like(&own[i], &others[k]));
    left.into_iter().map(|i| format!("{} differs.", name(Item::Barcode(Some(a.footprint), &own[i])))).collect()
}

fn pads(a: &Side, b: &Side) -> Vec<String> {
    let (own, others) = (&a.footprint.pads, &b.footprint.pads);
    if own.len() != others.len() {
        return vec![count("Pad", own.len(), others.len())];
    }
    let of_pad = |i: usize, k: usize| pad(a, &own[i], b, &others[k]);
    let has_same_number = |i: usize, k: usize| number(&own[i]) == number(&others[k]);
    let is_like = |i: usize, k: usize| {
        let is_there = is_near(a.point(own[i].position), b.point(others[k].position), TINY);
        is_there && has_same_number(i, k) && of_pad(i, k).is_empty()
    };
    let (left, mut missing) = unmatched(own.len(), others.len(), is_like);
    let mut out = Vec::new();
    for i in left {
        // The nearest of those with the same number is the one that it was.
        let distance = |k: usize| a.point(own[i].position).distance(b.point(others[k].position));
        let same = missing.iter().copied().filter(|&k| has_same_number(i, k));
        match same.min_by(|&j, &k| distance(j).total_cmp(&distance(k))) {
            Some(k) => {
                missing.retain(|&m| m != k);
                out.extend(of_pad(i, k));
            }
            None => out.push(format!("Pad {} is not in the library.", number(&own[i]))),
        }
    }
    out.extend(missing.into_iter().map(|k| format!("Pad {} of the library is missing.", number(&others[k]))));
    out
}

/// Pads without copper have no number, whatever the file says.
fn number(p: &Pad) -> &str {
    if p.kind == PadKind::Mechanical { "" } else { &p.number }
}

/// What differs between two pads.
fn pad(a: &Side, x: &Pad, b: &Side, y: &Pad) -> Vec<String> {
    let mut out = Vec::new();
    let mut note = |is_other: bool, words: &str| {
        if is_other {
            out.push(format!("Pad {} {words}.", x.number));
        }
    };
    let length = |side: &Side, p: &Pad| parse_mm(&side.word(p.node, "die_length")).unwrap_or(0);
    let every_inner = a.words("stackup").is_none();
    note(length(a, x) != length(b, y), "pad to die length differs");
    note(!is_near(a.point(x.position), b.point(y.position), TINY), "position differs");
    note(
        x.unconnected != y.unconnected || !fits(a.layers(x.layers), b.layers(y.layers), every_inner),
        "layers differ",
    );
    note(x.kind != y.kind, "pad type differs");
    note(a.word(x.node, "property") != b.word(y.node, "property"), "fabrication property differs");
    let layers = own_layers(a.board, &x.stack, &y.stack);
    let copper: Vec<_> = layers
        .iter()
        .map(|&l| (l, a.copper(x.stack.on(l)), b.copper(y.stack.on(a.seen(l)))))
        .collect();
    let holes = [x.drill, y.drill].map(|d| d.unwrap_or(Drill { size: Pt::default(), slot: false }));
    let turn = (a.turn(x.angle).0 - b.turn(y.angle).0).rem_euclid(360.0);
    note(is_turned(turn, &copper, &holes), "orientation differs");
    for (layer, x, y) in &copper {
        let mut note = |is_other: bool, words: &str| note(is_other, &format!("{words} on layer {}", layer.name()));
        let is_round = matches!((&x.shape, &y.shape), (PadShape::Circle, PadShape::Circle));
        let is_other = std::mem::discriminant(&x.shape) != std::mem::discriminant(&y.shape);
        note(is_other, "pad shape type differs");
        note(x.size.x != y.size.x || x.size.y != y.size.y && !is_round, "size differs");
        note(!is_near(x.offset, y.offset, TINY), "shape offset from hole differs");
        let is_other = |a: f64, b: f64| (a - b).abs() > TINY_NUMBER;
        match (&x.shape, &y.shape) {
            (PadShape::Trapezoid { delta }, PadShape::Trapezoid { delta: other }) => {
                note(delta != other, "trapezoid delta differs");
            }
            (PadShape::RoundRect { radius_ratio: r }, PadShape::RoundRect { radius_ratio: other }) => {
                note(is_other(*r, *other), "rounded corners differ");
            }
            (
                PadShape::ChamferedRect { radius_ratio, chamfer_ratio, corners },
                PadShape::ChamferedRect { radius_ratio: r, chamfer_ratio: c, corners: o },
            ) => {
                note(is_other(*radius_ratio, *r), "rounded corners differ");
                note(is_other(*chamfer_ratio, *c), "chamfered corner sizes differ");
                note(corners != o, "chamfered corners differ");
            }
            (PadShape::Custom { round_anchor, shapes }, PadShape::Custom { round_anchor: r, shapes: others }) => {
                let drawn = |s: &Shape| Drawn { is_copper: true, ..Drawn::new(s, |p| p, LayerSet::EMPTY) };
                let [x, y] = [shapes, others].map(|all| all.iter().map(drawn).collect::<Vec<_>>());
                let is_like = |i: usize, k: usize| x[i].is_like(&y[k]);
                let is_same = x.len() == y.len() && unmatched(x.len(), y.len(), is_like).0.is_empty();
                note(round_anchor != r || !is_same, "shape primitives differ");
            }
            _ => {}
        }
    }
    let [x, y] = holes;
    note(x.slot != y.slot, "drill shape differs");
    note(x.size.x != y.size.x || x.size.y != y.size.y && (x.slot || y.slot), "drill size differs");
    out
}

/// The layers on which one of two pads may have copper that differs from the one before.
fn own_layers(board: &Board, x: &PadStack, y: &PadStack) -> Vec<Layer> {
    let ends = || [Layer::F_CU, Layer::B_CU].into_iter();
    match (x, y) {
        (PadStack::Same(_), PadStack::Same(_)) => vec![Layer::F_CU],
        (PadStack::Custom(_), _) | (_, PadStack::Custom(_)) => {
            board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect()
        }
        _ => ends().chain(Layer::inner(1)).collect(),
    }
}

/// Whether it makes a difference that one of two pads is turned by this much more.
fn is_turned(turn: f64, copper: &[(Layer, PadCopper, PadCopper)], holes: &[Drill; 2]) -> bool {
    let is_near = |angle: f64| (turn - angle).abs() <= TINY_NUMBER;
    if is_near(0.0) || is_near(360.0) {
        return false;
    }
    let is_centered = |c: &PadCopper| c.offset == Pt::default();
    let is_round = |c: &PadCopper| match c.shape {
        PadShape::Circle => true,
        PadShape::Oval => c.size.x == c.size.y,
        _ => false,
    };
    let is_even = |c: &PadCopper| match c.shape {
        PadShape::Circle | PadShape::Rect | PadShape::Oval | PadShape::RoundRect { .. } => true,
        PadShape::Trapezoid { .. } | PadShape::ChamferedRect { .. } | PadShape::Custom { .. } => false,
    };
    let all = |is: &dyn Fn(&PadCopper) -> bool| copper.iter().all(|(_, x, y)| is(x) && is(y));
    let has_round_holes = holes.iter().all(|h| !h.slot || h.size.x == h.size.y);
    !all(&is_centered) || !(has_round_holes && all(&is_round)) && !(is_near(180.0) && all(&is_even))
}

/// Whether a set of layers is the one that the library asks for. If inner layers follow the board,
/// there may be more of them.
fn fits(own: LayerSet, wanted: LayerSet, every_inner: bool) -> bool {
    let inner = LayerSet::INNER_COPPER;
    let outer = |set: LayerSet| set.iter().filter(|l| !inner.contains(*l)).collect::<LayerSet>();
    let is_there = |l: Layer| own.contains(l);
    own == wanted || every_inner && outer(own) == outer(wanted) && wanted.iter().all(is_there)
}

fn zones(a: &Side, b: &Side, name: &dyn Fn(Item) -> String) -> Vec<String> {
    let (own, others) = (&a.footprint.zones, &b.footprint.zones);
    if own.len() != others.len() {
        return vec![count("Rule area", own.len(), others.len())];
    }
    let of_zone = |i: usize, k: usize| zone(a, &own[i], b, &others[k]);
    match unmatched(own.len(), others.len(), |i, k| of_zone(i, k).is_empty()) {
        (left, missing) if left.len() == 1 && missing.len() == 1 => {
            let name = name(Item::Zone(Some(a.footprint), &own[left[0]]));
            of_zone(left[0], missing[0]).into_iter().map(|words| format!("{name} {words}.")).collect()
        }
        (left, _) if left.is_empty() => Vec::new(),
        _ => vec!["Multiple rule areas differ.".to_owned()],
    }
}

/// What differs between two zones.
fn zone(a: &Side, x: &Zone, b: &Side, y: &Zone) -> Vec<&'static str> {
    let word = |side: &Side, z: &Zone, list: &str, name: &str| {
        side.doc.find(z.node, list).map_or(String::new(), |l| side.word(l, name))
    };
    let length = |side: &Side, z: &Zone, name: &str| parse_mm(&word(side, z, "fill", name)).unwrap_or(500_000);
    // Whether `(connect_pads yes (clearance 0.5))` has a word, and which.
    let joins = |side: &Side, z: &Zone| {
        let first = side.doc.find(z.node, "connect_pads").and_then(|n| side.doc.arg(n, 0));
        first.map(|n| side.doc.text(n).into_owned()).filter(|t| !t.is_empty())
    };
    let placement = |side: &Side, z: &Zone| {
        side.words_of(z.node, "placement").filter(|_| word(side, z, "placement", "enabled") == "yes")
    };
    let is_other = |name: &str| length(a, x, name) != length(b, y, name);
    let every_inner = Layer::inner(1).is_some_and(|l| y.layers.contains(l));
    let outline = |side: &Side, z: &Zone| {
        z.outline.iter().map(|c| Line::of(c, |p| side.point(p))).collect::<Vec<_>>()
    };
    let (p, q) = (outline(a, x), outline(b, y));
    let has_same_corners = p.len() == q.len() && p.iter().zip(&q).all(|(p, q)| p.is_like(q));
    let all = [
        (x.corners != y.corners, "corner smoothing differs"),
        (x.name != y.name, "name differs"),
        (x.priority != y.priority, "priority differs"),
        (x.keepout != y.keepout, "keep-out settings differ"),
        (placement(a, x) != placement(b, y), "placement area settings differ"),
        (!fits(a.layers(x.layers), b.layers(y.layers), every_inner), "layers differ"),
        (joins(a, x) != joins(b, y), "pad connection property differs"),
        (x.clearance != y.clearance, "local clearance differs"),
        (is_other("thermal_gap"), "thermal relief gap differs"),
        (is_other("thermal_bridge_width"), "thermal relief spoke width differs"),
        (x.min_thickness != y.min_thickness, "min thickness differs"),
        (x.islands != y.islands, "remove islands setting differs"),
        (x.pour != y.pour, "fill type differs"),
        (!has_same_corners, "corners differ"),
    ];
    all.into_iter().filter(|(is_other, _)| *is_other).map(|(_, words)| words).collect()
}

impl Side<'_> {
    fn is_back(&self) -> bool {
        self.footprint.side == Layer::B_CU
    }

    fn point(&self, p: Pt) -> Pt {
        self.mirrored(self.footprint.transform.invert(p))
    }

    /// A point or size in the pad's own direction.
    fn mirrored(&self, p: Pt) -> Pt {
        if self.is_back() { pt(p.x, -p.y) } else { p }
    }

    fn turn(&self, angle: Angle) -> Angle {
        let turn = angle - self.footprint.transform.rotate;
        if self.is_back() { -turn } else { turn }
    }

    /// The layer where this one is if the footprint is on the front.
    fn seen(&self, layer: Layer) -> Layer {
        if self.is_back() { self.board.opposite(layer) } else { layer }
    }

    fn layers(&self, set: LayerSet) -> LayerSet {
        let has = |l: &Layer| self.board.layers.iter().any(|d| d.layer == *l);
        set.iter().filter(has).map(|l| self.seen(l)).collect()
    }

    fn copper(&self, c: &PadCopper) -> PadCopper {
        let mut c = c.clone();
        c.offset = self.mirrored(c.offset);
        if self.is_back() {
            match &mut c.shape {
                PadShape::Trapezoid { delta } => *delta = pt(delta.x, -delta.y),
                PadShape::ChamferedRect { corners: c, .. } => {
                    std::mem::swap(&mut c.top_left, &mut c.bottom_left);
                    std::mem::swap(&mut c.top_right, &mut c.bottom_right);
                }
                PadShape::Custom { shapes, .. } => {
                    shapes.iter_mut().for_each(|s| s.geometry = moved(&s.geometry, |p| pt(p.x, -p.y)));
                }
                _ => {}
            }
        }
        c
    }

    fn shape(&self, s: &Shape) -> Drawn {
        Drawn::new(s, |p| self.point(p), self.layers(s.layers))
    }

    /// The word behind a name, such as `pad_prop_bga` for `(property pad_prop_bga)`.
    fn word(&self, node: NodeId, name: &str) -> String {
        let word = self.doc.find(node, name).and_then(|n| self.doc.arg(n, 0));
        word.map_or(String::new(), |n| self.doc.text(n).into_owned())
    }

    fn words(&self, name: &str) -> Option<Vec<String>> {
        self.words_of(self.footprint.node, name)
    }

    /// The groups of pads that it joins on purpose, without spaces.
    fn net_ties(&self) -> Vec<String> {
        let all = net_tie_groups(self.doc, self.footprint.node, self.version);
        all.iter().map(|g| g.replace(' ', "")).collect()
    }

    /// All words in a list and in the lists inside, without spaces.
    fn words_of(&self, node: NodeId, name: &str) -> Option<Vec<String>> {
        fn collect(doc: &Doc, node: NodeId, out: &mut Vec<String>) {
            for n in doc.children(node) {
                match doc.head(n) {
                    Some(_) => collect(doc, n, out),
                    None => out.push(doc.text(n).replace(' ', "")),
                }
            }
        }
        let mut out = Vec::new();
        collect(self.doc, self.doc.find(node, name)?, &mut out);
        Some(out)
    }

    /// How the part is soldered: through holes, or only on the surface.
    fn mounting(&self) -> [bool; 2] {
        let f = self.footprint;
        let is_old = self.version < HAS_KINDS && f.attributes.is_empty();
        [is_old || f.has_attribute("through_hole"), f.has_attribute("smd")]
    }
}

fn is_near(a: Pt, b: Pt, by: Nm) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by
}

fn moved(g: &Geometry, to: impl Fn(Pt) -> Pt) -> Geometry {
    match g.clone() {
        Geometry::Line(a, b) => Geometry::Line(to(a), to(b)),
        Geometry::Rect { a, b, radius, angle } => {
            let b = a + (b - a).rotated(angle);
            Geometry::Rect { a: to(a), b: to(b), radius, angle: Angle::ZERO }
        }
        Geometry::Circle { center, radius } => Geometry::Circle { center: to(center), radius },
        Geometry::Arc(a) => Geometry::Arc(Arc { start: to(a.start), mid: to(a.mid), end: to(a.end) }),
        Geometry::Polygon(mut c) => {
            c.map(to);
            Geometry::Polygon(c)
        }
        Geometry::Bezier(p) => Geometry::Bezier(p.map(to)),
        Geometry::Ellipse { center, major, minor, rotation, arc } => {
            Geometry::Ellipse { center: to(center), major, minor, rotation, arc }
        }
    }
}

/// A drawing in a form that can be compared.
struct Drawn {
    form: Form,
    fill: Fill,
    width: Nm,
    is_copper: bool,
    layers: LayerSet,
}

enum Form {
    Line(Line),
    Rect(Rect, Nm),
    Circle(Pt, Nm),
    /// A curve through or past these points.
    Curve(Vec<Pt>),
    Ellipse(Geometry),
}

/// Lines and arcs, one after the other. Arcs have their middle as a point of its own.
struct Line {
    points: Vec<(Pt, Nm)>,
    is_closed: bool,
}

impl Drawn {
    fn new(s: &Shape, to: impl Fn(Pt) -> Pt, layers: LayerSet) -> Drawn {
        let form = match moved(&s.geometry, &to) {
            Geometry::Line(a, b) => Form::Line(Line { points: vec![(a, TINY), (b, TINY)], is_closed: false }),
            Geometry::Rect { a, b, radius, .. } => Form::Rect(Rect::of([a, b]), radius),
            Geometry::Circle { center, radius } => Form::Circle(center, radius),
            Geometry::Arc(a) => {
                let points = vec![(a.start, TINY), (a.mid, TINY_ARC), (a.end, TINY)];
                Form::Line(Line { points, is_closed: false })
            }
            Geometry::Polygon(chain) => {
                let line = Line::of(&chain, |p| p);
                line.as_rect().map_or(Form::Line(line), |r| Form::Rect(r, 0))
            }
            Geometry::Bezier(p) => Form::Curve(p.into()),
            g @ Geometry::Ellipse { .. } => Form::Ellipse(g),
        };
        let is_copper = layers.iter().any(Layer::is_copper);
        Drawn { form, fill: s.fill, width: s.width, is_copper, layers }
    }

    fn is_like(&self, other: &Drawn) -> bool {
        let has_same_form = || match (&self.form, &other.form) {
            (Form::Line(a), Form::Line(b)) => a.is_like(b),
            (Form::Rect(a, r), Form::Rect(b, s)) => {
                r == s && is_near(a.min, b.min, TINY) && is_near(a.max, b.max, TINY)
            }
            (Form::Circle(a, r), Form::Circle(b, s)) => is_near(*a, *b, TINY) && (r - s).abs() <= TINY,
            (Form::Curve(a), Form::Curve(b)) => {
                let is_same = |(p, q): (&Pt, &Pt)| is_near(*p, *q, TINY);
                a.iter().zip(b).all(is_same) || a.iter().rev().zip(b).all(is_same)
            }
            (Form::Ellipse(a), Form::Ellipse(b)) => a == b,
            _ => false,
        };
        self.layers == other.layers
            && self.fill == other.fill
            && (!self.is_copper || self.width == other.width)
            && has_same_form()
    }
}

impl Line {
    /// The outline of an area. Points that change nothing are left out.
    fn of(chain: &Chain, to: impl Fn(Pt) -> Pt) -> Line {
        let mut points: Vec<(Pt, Nm)> = Vec::new();
        let mut arcs = chain.arcs().iter().peekable();
        for (i, &p) in chain.points().iter().enumerate() {
            points.push((to(p), TINY));
            if let Some((_, mid)) = arcs.next_if(|(start, _)| *start as usize == i) {
                points.push((to(*mid), TINY_ARC));
            }
        }
        let mut i = 0;
        while i < points.len() && points.len() > 3 {
            let at = |k: usize| points[(i + k) % points.len()];
            let (before, here, after) = (at(points.len() - 1), at(0), at(1));
            let is_straight = [before, here, after].iter().all(|p| p.1 == TINY);
            if here.0 == after.0 || is_straight && is_between(before.0, here.0, after.0) {
                points.remove(i);
                i = i.saturating_sub(1);
            } else {
                i += 1;
            }
        }
        Line { points, is_closed: true }
    }

    fn is_like(&self, other: &Line) -> bool {
        let (a, b) = (&self.points, &other.points);
        let n = a.len();
        if n != b.len() || self.is_closed != other.is_closed {
            return false;
        }
        let is_same = |i: usize, k: usize| a[i].1 == b[k].1 && is_near(a[i].0, b[k].0, a[i].1);
        let starts = if self.is_closed { n } else { 1 };
        (0..starts).any(|s| (0..n).all(|i| is_same(i, (s + i) % n)))
            || (0..starts).any(|s| (0..n).all(|i| is_same(i, (s + n - 1 - i) % n)))
    }

    /// The rectangle that this outline is, if it is one.
    fn as_rect(&self) -> Option<Rect> {
        let r = Rect::of(self.points.iter().map(|p| p.0));
        let corners = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)].map(|p| (p, TINY));
        self.is_like(&Line { points: corners.into(), is_closed: true }).then_some(r)
    }
}

/// Whether a point lies on the straight line between two others.
fn is_between(a: Pt, p: Pt, b: Pt) -> bool {
    let (u, v) = (p - a, b - p);
    let (cross, dot) = (
        i64::from(u.x) * i64::from(v.y) - i64::from(u.y) * i64::from(v.x),
        i64::from(u.x) * i64::from(v.x) + i64::from(u.y) * i64::from(v.y),
    );
    cross == 0 && dot >= 0
}

/// Finds a partner for as many things of one list as possible in the other. Gives those of both
/// lists that stay alone.
fn unmatched(a: usize, b: usize, fits: impl Fn(usize, usize) -> bool) -> (Vec<usize>, Vec<usize>) {
    /// Looks for a partner of `i`. One that is taken goes if its old partner finds another one.
    fn join(
        i: usize,
        of: &mut [Option<usize>],
        seen: &mut [bool],
        fits: &dyn Fn(usize, usize) -> bool,
    ) -> bool {
        // Most often the lists have the same order, and free ones need no search.
        let mut order: Vec<usize> = (0..of.len()).filter(|&k| !seen[k]).collect();
        order.sort_by_key(|&k| Reverse((of[k].is_none(), k == i)));
        for k in order {
            if seen[k] || !fits(i, k) {
                continue;
            }
            seen[k] = true;
            if of[k].is_none_or(|old| join(old, of, seen, fits)) {
                of[k] = Some(i);
                return true;
            }
        }
        false
    }
    let mut of = vec![None; b];
    let mut alone: Vec<usize> = Vec::new();
    for i in 0..a {
        // The usual case, without a search.
        if i < b && of[i].is_none() && fits(i, i) {
            of[i] = Some(i);
        } else if !join(i, &mut of, &mut vec![false; b], &fits) {
            alone.push(i);
        }
    }
    (alone, (0..b).filter(|&k| of[k].is_none()).collect())
}
