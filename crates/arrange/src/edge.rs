//! Which side of a part looks off the board: the opening of a connector, the lever of a switch, the
//! antenna of a radio module.

use crate::problem::Place;
use crate::region::Region;
use crate::state::middle;
use ecad_board::{Footprint, Layer, LayerSet, Pad};
use ecad_geom::{Angle, Geometry, MM, Nm, Pt, Rect, pt};
use ecad_roles::Kind;
use ecad_shape::item::{drawing, ring_of};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Facing {
    /// Right, up, left or down in the footprint's own coordinates, as quarter turns
    /// counterclockwise from the right.
    pub quarter: u8,
    /// How far from the footprint's origin the board should end.
    pub at: Nm,
    /// The footprint says so itself, with a line where the board ends.
    pub is_drawn: bool,
}

/// One way for a part to stand at the edge, in one of its poses.
#[derive(Clone, Copy, Debug)]
pub struct Front {
    /// The direction in which it looks off the board.
    pub quarter: u8,
    /// The point that should be on the edge, from the part's origin.
    pub at: Pt,
    /// Half as wide as the part is along the edge. On a round board its corners are the first to reach it.
    pub half: Nm,
    /// What this way costs more than others, in millimetres.
    pub extra: f64,
}

impl Front {
    /// How many millimetres a part may still go towards the edge until it touches it.
    fn to_edge(&self, region: &Region, place: Place) -> f64 {
        let at = self.at + place.at;
        let far = region.to_edge(at, self.quarter);
        if !region.is_slanted || self.half == 0 {
            return far;
        }
        let along = direction(self.quarter + 1);
        let ends = [-1, 1].map(|s| at + pt(along.x * s * self.half, along.y * s * self.half));
        // Beside the board an end says nothing about how far the edge is.
        let ends = ends.map(|e| region.to_edge(e, self.quarter)).into_iter().filter(|e| *e > BESIDE);
        ends.fold(far, f64::min)
    }
}

/// [`Region::to_edge`] gives less than this for points that are not ahead of the board.
const BESIDE: f64 = -10.0;

/// That a part should be at the edge.
#[derive(Clone, Debug)]
pub struct EdgeWish {
    /// What a millimetre away from the edge costs, in millimetres of track.
    pub weight: f64,
    /// Whether one side of it has to look off the board. Others are only easier to reach there.
    pub is_facing: bool,
    /// The ways to stand there, for each pose.
    pub fronts: Vec<Vec<Front>>,
}

impl EdgeWish {
    /// `bounds` are around the part's body and `middle` is the middle of its pins, in its first pose.
    pub fn new(kind: Kind, facing: Option<Facing>, bounds: &Rect, middle: Pt, pins: usize) -> Option<EdgeWish> {
        let first: Vec<Front> = match facing {
            Some(f) => {
                let d = direction(f.quarter);
                let at = if d.x != 0 { pt(d.x * f.at, middle.y) } else { pt(middle.x, d.y * f.at) };
                let (w, h) = bounds.size();
                let half = (if d.x != 0 { h } else { w } / 2) as Nm;
                vec![Front { quarter: f.quarter, at, half, extra: 0.0 }]
            }
            None if kind == Kind::Connector && !bounds.is_empty() => {
                let (w, h) = bounds.size();
                let center = crate::state::middle(bounds);
                let front = |quarter: u8| {
                    let d = direction(quarter);
                    let far = far_side(bounds, quarter);
                    // Rows of pins lie along the edge.
                    let (deep, wide) = if d.x != 0 { (w, h) } else { (h, w) };
                    Front {
                        quarter,
                        at: if d.x != 0 { pt(d.x * far, center.y) } else { pt(center.x, d.y * far) },
                        half: (wide / 2) as Nm,
                        extra: if deep * 2 > wide * 3 { 3.0 } else { 0.0 },
                    }
                };
                (0..4).map(front).collect()
            }
            None => return None,
        };
        let weight = match facing {
            Some(_) => FACING + 0.5 * pins.min(40) as f64,
            None => REACHABLE + 0.05 * pins.min(40) as f64,
        };
        let over = |f: &Front| Front { quarter: (4 - f.quarter) & 3, at: pt(f.at.x, -f.at.y), ..*f };
        let turn = |f: &Front, q: u8| Front {
            quarter: (f.quarter + q) & 3,
            at: f.at.rotated(Angle(90.0 * f64::from(q))),
            ..*f
        };
        let pose = |i: u8| first.iter().map(|f| if i < 4 { turn(f, i) } else { turn(&over(f), i - 4) }).collect();
        Some(EdgeWish { weight, is_facing: facing.is_some(), fronts: (0..8).map(pose).collect() })
    }

    /// For a part that a person wants at one edge, given in quarter turns counterclockwise from the right.
    /// If `pose` is given, it stands there in that one.
    pub fn at(quarter: u8, pose: Option<u8>, facing: Option<Facing>, bounds: &Rect, middle: Pt, pins: usize) -> EdgeWish {
        let mut wish = EdgeWish::new(Kind::Connector, facing, bounds, middle, pins).unwrap_or(EdgeWish {
            weight: FACING,
            is_facing: true,
            fronts: vec![vec![Front { quarter, at: pt(0, 0), half: 0, extra: 0.0 }]; 8],
        });
        wish.weight = wish.weight.max(FACING);
        wish.is_facing = true;
        for (i, fronts) in wish.fronts.iter_mut().enumerate() {
            let is_other = |f: &Front| f.quarter != quarter;
            fronts.sort_by(|a, b| is_other(a).cmp(&is_other(b)).then(a.extra.total_cmp(&b.extra)));
            fronts.truncate(1);
            if is_other(&fronts[0]) || pose.is_some_and(|p| usize::from(p) != i) {
                fronts[0].extra += WRONG;
            }
        }
        wish
    }

    /// What it costs a part to be at a place.
    pub fn cost(&self, region: &Region, place: Place) -> f64 {
        let far = |f: &Front| f.to_edge(region, place).abs() + f.extra;
        self.weight * self.fronts[usize::from(place.pose)].iter().map(far).fold(f64::INFINITY, f64::min)
    }

    /// The place on the edge that is ahead of a part.
    pub fn at_edge(&self, region: &Region, place: Place, front: usize) -> Place {
        let f = self.fronts[usize::from(place.pose)][front];
        let far = (f.to_edge(region, place) * 1e6) as Nm;
        let d = direction(f.quarter);
        Place { at: place.at + pt(d.x * far, d.y * far), ..place }
    }
}

/// What a millimetre costs, before the pins are counted: they pull a connector to its chip.
const FACING: f64 = 4.0;
const REACHABLE: f64 = 0.7;
/// So many millimetres away from its edge is a part that stands at another one than a person wants.
const WRONG: f64 = 60.0;

/// The direction that a number of quarter turns stands for. Up is towards smaller y.
pub fn direction(quarter: u8) -> Pt {
    [pt(1, 0), pt(0, -1), pt(-1, 0), pt(0, 1)][usize::from(quarter & 3)]
}

fn along(p: Pt, quarter: u8) -> Nm {
    let d = direction(quarter);
    p.x * d.x + p.y * d.y
}

/// How far a box reaches in a direction.
pub fn far_side(r: &Rect, quarter: u8) -> Nm {
    match quarter & 3 {
        0 => r.max.x,
        1 => -r.min.y,
        2 => -r.min.x,
        _ => r.max.y,
    }
}

const SIDEWAYS: [&str; 26] = [
    "HORIZONTAL", "RIGHTANGLE", "RIGHT_ANGLE", "RIGHT-ANGLE", "ANGLED", "SIDE", "EDGE", "USB", "RJ45", "RJ11", "JACK",
    "HDMI", "DISPLAYPORT", "DSUB", "D-SUB", "MICROSD", "MICRO_SD", "SD_CARD", "SIM", "_RA", "MAGJACK", "BNC", "TERMINALBLOCK", "TERMINAL_BLOCK", "ALTECH_AK", "PHOENIX_M",
];
const RADIO: [&str; 12] = [
    "WROOM", "WROVER", "ESP32", "ESP-", "ESP8", "ANTENNA", "RF_MODULE", "BLUETOOTH", "NINA", "BLE", "WIFI", "XBEE",
];

/// Finds the side, if the part has one.
pub fn facing(f: &Footprint, kind: Kind) -> Option<Facing> {
    let local = |p: Pt| f.transform.invert(p);
    let bounds_on = |layers: &[Layer]| {
        let on = LayerSet::of(layers);
        let shapes = f.shapes.iter().filter(|s| !(s.layers & on).is_empty());
        let shapes = shapes.flat_map(|s| drawing(&s.geometry, 0, false, 20_000));
        Rect::of(shapes.flat_map(|s| corners(&s.bounds())).map(local))
    };
    // Most pads of a connector are alike. The others only hold it.
    let size = |p: &Pad| {
        let s = p.stack.on(if p.layers.contains(Layer::F_CU) { Layer::F_CU } else { Layer::B_CU }).size;
        (s.x.min(s.y), s.x.max(s.y))
    };
    let alike = |p: &Pad| f.pads.iter().filter(|q| size(q) == size(p)).count();
    let most = f.pads.iter().map(alike).max().unwrap_or(0);
    let signals = f.pads.iter().filter(|p| most < 4 || alike(p) == most);
    let pads: Vec<Pt> = signals.map(|p| local(p.position)).collect();
    if pads.is_empty() {
        return None;
    }
    let pins = center(&pads);

    if let Some([a, b]) = notch(f) {
        let quarter = match (a.y == b.y, a.x > pins.x, a.y > pins.y) {
            (true, _, true) => 3,
            (true, _, false) => 1,
            (false, true, _) => 0,
            (false, false, _) => 2,
        };
        return Some(Facing { quarter, at: along(a, quarter), is_drawn: true });
    }
    if let Some(edge) = drawn_edge(f, pins) {
        return Some(edge);
    }
    let mut body = bounds_on(&[Layer::F_FAB, Layer::B_FAB]);
    let silk = bounds_on(&[Layer::F_SILK, Layer::B_SILK]);
    let all: Vec<Pt> = f.pads.iter().map(|p| local(p.position)).collect();
    let area = |r: &Rect| r.size().0 as f64 * r.size().1 as f64;
    if body.is_empty() || area(&body) < 0.5 * area(&Rect::of(all.iter().copied())) {
        // Some only have a mark there.
        body = body.union(silk);
    }
    if body.is_empty() {
        body = bounds_on(&[Layer::F_COURTYARD, Layer::B_COURTYARD]);
    }
    if body.is_empty() {
        return None;
    }
    let mut body = f.pads.iter().fold(body, |b, p| b.union(Rect::of([local(p.position)])));
    let name = f.lib_id.to_uppercase();
    let is = |words: &[&str]| words.iter().any(|w| name.contains(w));
    let is_chip = matches!(kind, Kind::Chip | Kind::Regulator);
    if is_chip {
        // An area without copper beyond the pins is the antenna's.
        for z in f.zones.iter().filter(|z| z.keepout.is_some_and(|k| k.tracks || k.copper || k.footprints)) {
            let Some(outline) = z.outline.first() else { continue };
            let area = Rect::of(ring_of(outline).into_iter().map(local));
            let toward = middle(&area) - pins;
            let quarter = main_direction(toward);
            let is_beyond = pads.iter().all(|&p| !area.contains(p));
            let reaches = far_side(&area, quarter) >= far_side(&body, quarter) - MM;
            if is_beyond && reaches && (is(&RADIO) || area.size().0.max(area.size().1) > 8 * i64::from(MM)) {
                return Some(Facing { quarter, at: far_side(&body, quarter), is_drawn: false });
            }
        }
    }
    let least = match kind {
        Kind::Connector | Kind::Switch if is(&SIDEWAYS) => 0.05,
        Kind::Connector if !name.contains("VERTICAL") => 0.4,
        Kind::Switch => 0.5,
        Kind::Chip if is(&RADIO) => 0.1,
        _ => return None,
    };
    let row = Rect::of(all.iter().copied()).size();
    let quarter = match beyond(&body.union(silk), &Rect::of(all.iter().copied())) {
        // What is plugged in goes to the side where the part reaches far beyond its pads.
        Some(quarter) => {
            body = body.union(silk);
            quarter
        }
        // Libraries draw them all with the wires coming from below.
        None if is(&["TERMINALBLOCK", "TERMINAL_BLOCK", "ALTECH_AK", "PHOENIX_M"]) && row.0 >= row.1 => 3,
        None => {
            // The pins are at the back of such parts. If the signals do not tell, all pads may.
            let (w, h) = body.size();
            let share = [pins, center(&all)].map(|pins| {
                let by = middle(&body) - pins;
                (f64::from(by.x) * 2.0 / w.max(1) as f64, f64::from(by.y) * 2.0 / h.max(1) as f64)
            });
            let share = share.into_iter().find(|s| s.0.abs().max(s.1.abs()) > least)?;
            main_direction(pt((share.0 * 1e6) as Nm, (share.1 * 1e6) as Nm))
        }
    };
    let mut at = far_side(&body, quarter);
    if is(&["PINHEADER"]) {
        // The pins reach off the board, the plastic at their back does not.
        at = pads.iter().map(|&p| along(p, quarter)).max().unwrap_or(0) + 4 * MM;
    }
    // Such as "EdgePinOffset7.70mm", from the row of pins that is nearest to the edge.
    if let Some((_, rest)) = name.split_once("EDGEPINOFFSET")
        && let Some(offset) = rest.split("MM").next().and_then(ecad_geom::parse_mm)
    {
        at = pads.iter().map(|&p| along(p, quarter)).max().unwrap_or(0) + offset;
    }
    if is(&["USB", "HDMI"]) {
        // The metal reaches a little over the edge, so that a plug goes all the way in.
        at -= MM;
    }
    Some(Facing { quarter, at, is_drawn: false })
}

/// The side on which a part reaches much farther beyond its pads than on all others.
fn beyond(body: &Rect, pads: &Rect) -> Option<u8> {
    let mut far = [0, 1, 2, 3].map(|q| (far_side(body, q) - far_side(pads, q), q));
    far.sort_unstable();
    let [.., (next, _), (most, quarter)] = far;
    (most > MM + MM / 4 && most > 2 * next.max(0) + MM / 2).then_some(quarter)
}

fn center(points: &[Pt]) -> Pt {
    let mean = |on: fn(&Pt) -> Nm| points.iter().map(|p| i64::from(on(p))).sum::<i64>() / points.len().max(1) as i64;
    pt(mean(|p| p.x) as Nm, mean(|p| p.y) as Nm)
}

fn main_direction(p: Pt) -> u8 {
    match (p.x.abs() >= p.y.abs(), p.x > 0, p.y > 0) {
        (true, true, _) => 0,
        (true, false, _) => 2,
        (false, _, true) => 3,
        (false, _, false) => 1,
    }
}

/// Some connectors sit in an opening of the board and draw its edge around them. Gives the two ends,
/// where the edge of the board has to go on.
pub fn notch(f: &Footprint) -> Option<[Pt; 2]> {
    let mut ends: Vec<Pt> = Vec::new();
    for s in f.shapes.iter().filter(|s| s.layers.contains(Layer::EDGE)) {
        let pair = match &s.geometry {
            Geometry::Line(a, b) => [*a, *b],
            Geometry::Arc(a) => [a.start, a.end],
            _ => continue,
        };
        for p in pair.map(|p| f.transform.invert(p)) {
            // An end that two of them share is none.
            match ends.iter().position(|e| e.distance(p) < 10_000.0) {
                Some(i) => drop(ends.swap_remove(i)),
                None => ends.push(p),
            }
        }
    }
    let &[a, b] = ends.as_slice() else { return None };
    let is_level = (a.y - b.y).abs() < 10_000;
    let is_upright = (a.x - b.x).abs() < 10_000;
    match (is_level, is_upright) {
        (true, false) => Some([a, pt(b.x, a.y)]),
        (false, true) => Some([a, pt(a.x, b.y)]),
        _ => None,
    }
}

/// Many footprints say where the board ends, with a line and a text beside it.
fn drawn_edge(f: &Footprint, pins: Pt) -> Option<Facing> {
    let says = |t: &str| {
        let t = t.to_uppercase();
        ["PCB EDGE", "BOARD EDGE", "EDGE OF PCB", "EDGE OF BOARD", "PCB_EDGE"].iter().any(|w| t.contains(w))
    };
    let text = f.texts.iter().find(|t| says(&t.text))?;
    let at = f.transform.invert(text.position);
    let layers = LayerSet::of(&[Layer::DWGS, Layer::CMTS, Layer::ECO1, Layer::ECO2, Layer::F_FAB, Layer::B_FAB]);
    let mut best: Option<(f64, Facing)> = None;
    for s in f.shapes.iter().filter(|s| !(s.layers & layers).is_empty()) {
        let Geometry::Line(start, end) = s.geometry else { continue };
        let (a, b) = (f.transform.invert(start), f.transform.invert(end));
        let is_level = (a.y - b.y).abs() < 10_000;
        if (!is_level && (a.x - b.x).abs() >= 10_000) || a.distance(b) < f64::from(MM) {
            continue;
        }
        let quarter = match is_level {
            true => if a.y > pins.y { 3 } else { 1 },
            false => if a.x > pins.x { 0 } else { 2 },
        };
        let far = f64::from(along(a - at, quarter)).abs() - a.distance(b) * 0.01;
        if best.is_none_or(|b| far < b.0) {
            best = Some((far, Facing { quarter, at: along(a, quarter), is_drawn: true }));
        }
    }
    best.filter(|b| b.0 < 4.0 * f64::from(MM)).map(|b| b.1)
}

fn corners(r: &Rect) -> [Pt; 4] {
    [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
}
