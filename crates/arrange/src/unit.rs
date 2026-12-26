//! Parts that are one thing once they are mounted: the cage of an optical module and the connector in
//! it, or the two connectors that a plug-in module sits on. Libraries draw both around the same origin.

use crate::problem::{Part, Place, Shape};
use ecad_board::{Board, Footprint, Layer, LayerSet, PadKind};
use ecad_geom::{Angle, MM, Pt, Rect, pt};
use ecad_roles::Kind;
use ecad_shape::item::drawing;
use std::collections::HashSet;

/// One part goes where another one goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ride {
    /// The part that leads, as a place in the list of parts.
    pub on: u32,
    /// How it is turned against that one, in quarter turns counterclockwise.
    pub turn: u8,
}

impl Ride {
    /// Where the part is while the other one is at a place.
    pub fn place(self, on: Place) -> Place {
        let turns = on.pose & 3;
        // On the other side everything turns the other way round.
        let pose = match on.pose & 4 {
            0 => (turns + self.turn) & 3,
            _ => 4 + ((turns + 4 - self.turn) & 3),
        };
        Place { at: on.at, pose }
    }
}

/// A line that is drawn, in hundredths of a millimetre.
type Stroke = [i32; 4];

/// What is drawn around a part that is longer than most of its pads are.
fn strokes(f: &Footprint) -> HashSet<Stroke> {
    let on = LayerSet::of(&[Layer::F_FAB, Layer::B_FAB, Layer::F_SILK, Layer::B_SILK]);
    let lines = f.shapes.iter().filter(|s| !(s.layers & on).is_empty()).filter_map(|s| match s.geometry {
        ecad_geom::Geometry::Line(a, b) if a.distance(b) > 15.0 * f64::from(MM) => {
            let near = |p: Pt| {
                let p = f.transform.invert(p);
                [(f64::from(p.x) / 1e4).round() as i32, (f64::from(p.y) / 1e4).round() as i32]
            };
            let mut ends = [near(a), near(b)];
            ends.sort_unstable();
            Some([ends[0][0], ends[0][1], ends[1][0], ends[1][1]])
        }
        _ => None,
    });
    lines.collect()
}

fn pads(f: &Footprint, turn: u8) -> Vec<Pt> {
    let copper = f.pads.iter().filter(|p| p.kind != PadKind::Mechanical);
    copper.map(|p| f.transform.invert(p.position).rotated(Angle(90.0 * f64::from(turn)))).collect()
}

/// Whether two parts have room for each other's pads around the same origin.
fn fits(a: &[Pt], b: &[Pt]) -> bool {
    let near = |p: &Pt, q: &Pt| (p.x - q.x).abs() < MM / 2 && (p.y - q.y).abs() < MM / 2;
    !a.iter().any(|p| b.iter().any(|q| near(p, q)))
}

fn is_cage(f: &Footprint) -> bool {
    f.lib_id.to_uppercase().contains("CAGE") || f.field("Reference").is_some_and(|r| r.to_uppercase().starts_with("CAGE"))
}

/// How a connector is turned in a cage. Those for optical modules have two rows of pins 0.8 mm apart,
/// and pin 1 is in the row at the opening.
fn turn_in_cage(cage: &Footprint, f: &Footprint, opening: u8) -> Option<u8> {
    let pins: Vec<(&str, Pt)> = f.pads.iter().filter(|p| !p.number.is_empty()).map(|p| (p.number.as_str(), f.transform.invert(p.position))).collect();
    if ![20, 38, 60, 76].iter().any(|n| (*n..n + 5).contains(&pins.len())) {
        return None;
    }
    let at = |n: &str| pins.iter().find(|p| p.0 == n).map(|p| p.1);
    let (one, two) = (at("1")?, at("2")?);
    if (one.distance(two) / f64::from(MM) - 0.8).abs() > 0.05 {
        return None;
    }
    let is_level = (one.y - two.y).abs() < MM / 10;
    let middle = crate::state::middle(&Rect::of(pins.iter().map(|p| p.1)));
    let front = match is_level {
        true => if one.y > middle.y { 3 } else { 1 },
        false => if one.x > middle.x { 0 } else { 2 },
    };
    let turn = (opening + 4 - front) & 3;
    let body = cage.shapes.iter().flat_map(|s| drawing(&s.geometry, 0, false, 50_000)).fold(Rect::EMPTY, |a, s| a.union(s.bounds()));
    let own = pads(f, turn);
    let turned = Angle(cage.transform.rotate.0);
    let is_inside = own.iter().all(|p| body.contains(cage.transform.translate + p.rotated(turned)));
    (is_inside && fits(&own, &pads(cage, 0))).then_some(turn)
}

/// The sheet that a part is on, as the file gives it.
pub fn sheet(board: &Board, f: &Footprint) -> String {
    let path = board.doc.find(f.node, "path").and_then(|n| board.doc.arg(n, 0)).map_or("", |n| board.doc.raw(n));
    path.rsplit_once('/').map_or(String::new(), |p| p.0.to_owned())
}

/// Finds them. `opening` gives the side of a part that looks off the board.
pub fn units(board: &Board, parts: &[Part], opening: impl Fn(usize) -> Option<u8>) -> Vec<Option<Ride>> {
    let mut out: Vec<Option<Ride>> = vec![None; parts.len()];
    let is_one: Vec<usize> = (0..parts.len()).filter(|&i| parts[i].kind == Kind::Connector || is_cage(&board.footprints[i])).collect();
    let drawn: Vec<HashSet<Stroke>> = is_one.iter().map(|&i| strokes(&board.footprints[i])).collect();
    let mut leads = vec![false; parts.len()];
    for (k, &i) in is_one.iter().enumerate() {
        if out[i].is_some() {
            continue;
        }
        let f = &board.footprints[i];
        let own_sheet = sheet(board, f);
        let found = is_one.iter().enumerate().filter_map(|(l, &j)| {
            let g = &board.footprints[j];
            if i == j || out[j].is_some() || leads[j] || parts[i].side != parts[j].side || f.lib_id == g.lib_id {
                return None;
            }
            let turn = if is_cage(f) {
                turn_in_cage(f, g, opening(i)?)?
            } else if j > i && drawn[k].intersection(&drawn[l]).count() >= 3 && fits(&pads(f, 0), &pads(g, 0)) {
                0
            } else {
                return None;
            };
            let far = (sheet(board, g) != own_sheet, f.transform.translate.distance(g.transform.translate) as i64);
            Some((far, j, turn))
        });
        if let Some((_, j, turn)) = found.min() {
            out[j] = Some(Ride { on: i as u32, turn });
            leads[i] = true;
        }
    }
    out
}

impl Shape {
    /// With another part around the same origin.
    pub fn join(&mut self, other: &Shape) {
        for on in [0, 1] {
            self.boxes[on].extend(&other.boxes[on]);
            self.bounds[on] = self.bounds[on].union(other.bounds[on]);
        }
        self.inside.extend(&other.inside);
        self.pins.extend(&other.pins);
        self.extent = self.extent.union(other.extent);
        self.copper = self.copper.union(other.copper);
    }
}

/// Around a module that two connectors hold, if that is what they do.
pub fn module(a: &Footprint, b: &Footprint) -> Option<Rect> {
    let (a, b) = (strokes(a), strokes(b));
    let both: Vec<&Stroke> = a.intersection(&b).collect();
    let points = both.iter().flat_map(|s| [pt(s[0] * 10_000, s[1] * 10_000), pt(s[2] * 10_000, s[3] * 10_000)]);
    (both.len() >= 3).then(|| Rect::of(points))
}

/// Room for a card that lies over the board, such as an M.2 module, in the first pose.
pub fn card(f: &Footprint, base: Angle) -> Option<Rect> {
    let name = f.lib_id.to_uppercase();
    if !["M.2", "NGFF", "MINIPCIE", "MINI_PCIE", "MINI-PCIE"].iter().any(|w| name.contains(w)) {
        return None;
    }
    let on = LayerSet::of(&[Layer::F_FAB, Layer::B_FAB, Layer::F_SILK, Layer::B_SILK]);
    let drawn = f.shapes.iter().filter(|s| !(s.layers & on).is_empty()).flat_map(|s| drawing(&s.geometry, 0, false, 50_000));
    let corners = drawn.flat_map(|s| {
        let b = s.bounds();
        [b.min, pt(b.max.x, b.min.y), b.max, pt(b.min.x, b.max.y)]
    });
    let all = Rect::of(corners.map(|p| f.transform.invert(p).rotated(base)));
    (!all.is_empty()).then_some(all)
}
