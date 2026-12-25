//! What things are called in messages, and where they are.

use crate::numbers::distance;
use ecad_board::{Board, Footprint, Layer, LayerSet, NetId, PadKind, Shape, Text, Track, ViaKind, Zone};
use ecad_geom::{Geometry, Pt, Rect};
use ecad_rules::{Item, Rules};
use ecad_scene::{DimensionDrawing, shown};
use ecad_sexpr::markup::unescape;
use ecad_shape::ArcLine;

/// The place that stands for an item.
pub fn place(item: Item<'_>) -> Pt {
    match item {
        Item::Footprint(f) => f.transform.translate,
        Item::Pad(_, p) => p.position,
        Item::Track(t) => t.arc().map_or(t.start, |a| ArcLine::new(a, t.width).center),
        Item::Via(v) => v.position,
        Item::Zone(_, z) => z.outline.first().and_then(|c| c.points().first().copied()).unwrap_or_default(),
        Item::Shape(_, s) => match &s.geometry {
            // The top left corner, if the sides are straight up.
            Geometry::Rect { a, b, angle, .. } if angle.0 % 90.0 == 0.0 => {
                Rect::of([*a, *a + (*b - *a).rotated(*angle)]).min
            }
            Geometry::Line(a, _) | Geometry::Rect { a, .. } | Geometry::Bezier([a, ..]) => *a,
            Geometry::Circle { center, .. } | Geometry::Ellipse { center, .. } => *center,
            Geometry::Arc(a) => ArcLine::new(*a, s.width).center,
            Geometry::Polygon(c) => c.points().first().copied().unwrap_or_default(),
        },
        Item::Text(_, t) => t.position,
        Item::TextBox(_, t) => t.corners[0],
        Item::Table(_, t) => t.cells.first().map_or(Pt::default(), |c| c.content.corners[0]),
        Item::Dimension(_, d) => d.start,
        Item::Target(t) => t.position,
        Item::Barcode(_, b) => b.position,
        Item::Other(..) | Item::Board => Pt::default(),
    }
}

/// What an item is, as KiCad says it: `Track [GND] on F.Cu, length 1.5000 mm`.
pub fn name(board: &Board, rules: &Rules, item: Item<'_>) -> String {
    let on = |l: Layer| rules.layer_name(l);
    let of = |f: Option<&Footprint>| f.map_or(String::new(), |f| format!(" of {}", f.reference()));
    let says = |f: Option<&Footprint>, t: &Text| shown(&t.text, board, f, on(t.layer));
    match item {
        Item::Footprint(f) => match f.reference() {
            "" => "Footprint <no reference designator>".to_owned(),
            r => format!("Footprint {r}"),
        },
        Item::Pad(f, p) => {
            let of = of(Some(f));
            if p.kind == PadKind::Mechanical {
                return format!("NPTH pad{of}");
            }
            let number = if p.number.is_empty() { String::new() } else { format!("{} ", p.number) };
            let net = net_name(board, p.net);
            if p.kind == PadKind::ThroughHole {
                return format!("PTH pad {number}{net}{of}");
            }
            format!("Pad {number}{net}{of} on {}", layers(board, rules, p.layers))
        }
        Item::Track(t) => track(board, rules, t),
        Item::Via(v) => {
            let kind = match v.kind {
                ViaKind::Through => "Via",
                ViaKind::Blind => "Blind via",
                ViaKind::Buried => "Buried via",
                ViaKind::Micro => "Micro via",
            };
            format!("{kind} {} on {} - {}", net_name(board, v.net), on(v.top), on(v.bottom))
        }
        Item::Zone(_, z) => zone(board, rules, z),
        Item::Shape(f, s) => {
            let layer = s.layers.iter().next().map_or("", on);
            let is_copper = s.layers.iter().any(Layer::is_copper);
            let net = if is_copper { format!(" {}", net_name(board, s.net)) } else { String::new() };
            format!("{}{net}{} on {layer}", drawing(s), of(f))
        }
        Item::Text(Some(f), t) => match t.field.as_deref() {
            Some("Reference") => format!("Reference field{}", of(Some(f))),
            Some("") => format!("Field{} ({})", of(Some(f)), says(Some(f), t)),
            Some(name) => format!("{name} field{} ({})", of(Some(f)), says(Some(f), t)),
            None => format!("Footprint text{} ({})", of(Some(f)), says(Some(f), t)),
        },
        Item::Text(None, t) => format!("PCB text '{}' on {}", says(None, t), on(t.layer)),
        Item::TextBox(f, t) => format!("PCB text box '{}' on {}", says(f, &t.text), on(t.text.layer)),
        Item::Table(_, t) => format!("{} column table", t.columns),
        Item::Dimension(f, d) => {
            let layer = on(d.text.layer);
            let text = DimensionDrawing::new(d, |t| shown(t, board, f, layer)).text.text;
            format!("Dimension '{text}' on {layer}")
        }
        Item::Target(_) => "Target".to_owned(),
        Item::Barcode(_, b) => format!("Barcode '{}' on {}", b.text.text, on(b.layer)),
        Item::Other(_, "image", _) => "Reference Image".to_owned(),
        Item::Other(_, kind, _) => {
            let words = kind.replace('_', " ");
            words[..1].to_uppercase() + &words[1..]
        }
        Item::Board => "PCB".to_owned(),
    }
}

fn net_name(board: &Board, net: NetId) -> String {
    match board.nets.get(net.0 as usize).map(String::as_str) {
        None | Some("") => "[<no net>]".to_owned(),
        Some(name) => format!("[{}]", unescape(name)),
    }
}

fn track(board: &Board, rules: &Rules, t: &Track) -> String {
    let (kind, length) = match t.arc() {
        Some(arc) => ("Track (arc)", length(&ArcLine::new(arc, t.width))),
        None => ("Track", (t.end - t.start).vec().length()),
    };
    format!("{kind} {} on {}, length {}", net_name(board, t.net), rules.layer_name(t.layer), distance(length))
}

/// The length of an arc. Tiny ones are not taken as straight here.
fn length(a: &ArcLine) -> f64 {
    let angle = |p: Pt| {
        let v = (p - a.center).vec();
        v.y.atan2(v.x).to_degrees()
    };
    let step = |from: Pt, to: Pt| {
        let turn = (angle(to) - angle(from)).rem_euclid(360.0);
        if turn > 180.0 { turn - 360.0 } else { turn }
    };
    let turn = step(a.arc.start, a.arc.mid) + step(a.arc.mid, a.arc.end);
    a.center.distance(a.arc.start).min(i32::MAX as f64 / 2.0) * turn.to_radians().abs()
}

fn drawing(s: &Shape) -> &'static str {
    match &s.geometry {
        Geometry::Line(..) => "Segment",
        Geometry::Rect { .. } => "Rectangle",
        Geometry::Circle { .. } => "Circle",
        Geometry::Arc(_) => "Arc",
        Geometry::Polygon(_) => "Polygon",
        Geometry::Bezier(_) => "Curve",
        Geometry::Ellipse { arc: None, .. } => "Ellipse",
        Geometry::Ellipse { .. } => "Elliptical Arc",
    }
}

fn zone(board: &Board, rules: &Rules, z: &Zone) -> String {
    let names: Vec<&str> = (z.layers & enabled(board)).iter().map(|l| rules.layer_name(l)).collect();
    let on = match names[..] {
        [] => String::new(),
        [a] => format!("on {a}"),
        [a, b] => format!("on {a} and {b}"),
        [a, b, c] => format!("on {a}, {b} and {c}"),
        [a, b, ..] => format!("on {a}, {b} and {} more", names.len() - 2),
    };
    let net = net_name(board, z.net);
    match (z.keepout.is_some(), z.name.as_str()) {
        (true, "") => format!("Rule Area {on}"),
        (true, name) => format!("Rule area '{name}' {on}"),
        _ if z.teardrop.is_some() => format!("Teardrop {net} {on}"),
        (_, "") => format!("Zone {net} {on}, priority {}", z.priority),
        (_, name) => format!("Zone '{name}' {net} {on}, priority {}", z.priority),
    }
}

/// The layers that the board has.
fn enabled(board: &Board) -> LayerSet {
    board.layers.iter().map(|l| l.layer).collect()
}

/// The layers of a pad in a few words.
fn layers(board: &Board, rules: &Rules, all: LayerSet) -> String {
    let enabled = enabled(board);
    let all = all & enabled;
    let copper = all & LayerSet::ALL_COPPER;
    if copper == enabled & LayerSet::ALL_COPPER {
        return "all copper layers".to_owned();
    }
    let sets = [copper, all & TECHNICAL, all];
    let Some(set) = sets.into_iter().find(|s| !s.is_empty()) else { return "no layers".to_owned() };
    let first = set.iter().next().map_or("", |l| rules.layer_name(l));
    if set.len() > 1 { format!("{first} and others") } else { first.to_owned() }
}

const TECHNICAL: LayerSet = LayerSet::of(&[
    Layer::F_SILK,
    Layer::B_SILK,
    Layer::F_MASK,
    Layer::B_MASK,
    Layer::F_ADHES,
    Layer::B_ADHES,
    Layer::F_PASTE,
    Layer::B_PASTE,
    Layer::F_COURTYARD,
    Layer::B_COURTYARD,
    Layer::F_FAB,
    Layer::B_FAB,
]);
