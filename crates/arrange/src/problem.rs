//! What the search works on: parts as boxes and pins, the room they have, and what they should be
//! near to. Everything is worked out once for each way a part can lie.

use crate::apart::Apart;
use crate::Options;
use crate::alike::Alike;
use crate::cover::cover;
use crate::edge::{EdgeWish, Facing, facing, notch};
use crate::heat::{Warming, warmings};
use crate::shield::{Cover, covers};
use crate::frame::{Outline, frame, holes_to_corners, heaped};
use crate::labels::names_of;
use crate::region::Region;
use crate::tall::{Limit, limits, reach};
use crate::unit::{self, Ride};
use crate::wish::{Spot, Wish, wish};
use ecad_board::{Board, Footprint, Layer, LayerSet, NetId, Pad, PadKind, Zone};
use ecad_congest::{Layout, Net, Pin};
use ecad_geom::{Angle, MM, Nm, Pt, Rect, pt};
use ecad_intent::{Bus, Intent};
use ecad_poly::{PolySet, Ring};
use ecad_roles::{Bond, BondKind, Kind, NetKind, Roles};
use ecad_rules::{NoShapes, Rules, Size};
use ecad_sexpr::NodeId;
use ecad_shape::closed::{board_area, board_area_with, courtyard};
use ecad_shape::item::{self, drawing, pad_copper, ring_of};
use std::collections::HashSet;

pub const FRONT: usize = 0;
pub const BACK: usize = 1;

/// Quarter turns, and the same again on the other side of the board.
pub const POSES: usize = 8;

const MAX_ERROR: Nm = 10_000;
/// Printed lines beside the courtyard of parts with up to so many pads get room of their own. Those of
/// large ones, such as modules, would take too much for something that only looks better.
const FEW_PADS: usize = 10;
/// Around parts that say nothing about the room they need.
const AROUND: Nm = 250_000;

/// KiCad makes courtyards smaller by this much before it compares them.
const YARD_SLACK: Nm = 5_000;

/// Where a part is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    pub at: Pt,
    /// Quarter turns beyond [`Part::base`], and 4 more on the other side than [`Part::side`].
    pub pose: u8,
}

/// A part in one of its poses, around its origin.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    /// The room it takes on the front and on the back.
    pub boxes: [Vec<Rect>; 2],
    pub bounds: [Rect; 2],
    /// What has to be on the board, on either side.
    pub inside: Vec<(u8, Rect)>,
    /// In the order of [`Part::pads`].
    pub pins: Vec<PinShape>,
    /// Around all of it.
    pub extent: Rect,
    /// Around its pads, or around all of it if it has none.
    pub copper: Rect,
}

#[derive(Clone, Copy, Debug)]
pub struct PinShape {
    pub at: Pt,
    pub half: (Nm, Nm),
    pub layers: u32,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub node: NodeId,
    pub kind: Kind,
    pub reference: String,
    /// The angle of the first pose.
    pub base: Angle,
    /// The angle it had.
    pub angle: Angle,
    /// The side it was on, [`FRONT`] or [`BACK`].
    pub side: usize,
    pub start: Place,
    /// Where it stays if it is fixed, and otherwise the same as `start`.
    pub home: Place,
    pub is_fixed: bool,
    /// Where a person wants it.
    pub wish: Option<Wish>,
    /// How many of the limits of height it is too tall for, the lowest ones, on its own side and on the
    /// other. See [`Problem::low`].
    pub over: [u8; 2],
    /// It is on the other side than before as it is too tall for that one, which has so many millimetres.
    pub too_tall: Option<f64>,
    /// The part whose place decides where this one is. Its pads and its room count for that one.
    pub ride: Option<Ride>,
    /// If it may go to the other side of the board: what that costs, in millimetres of track.
    pub flip: Option<f64>,
    /// Whether it should be at the edge of the board.
    pub edge: Option<EdgeWish>,
    /// The ends of an opening in the board's edge that it draws itself, in its first pose.
    pub notch: Option<[Pt; 2]>,
    pub shapes: Vec<Shape>,
    /// Its pads that are pins, as places in [`Footprint::pads`]. Those of a part that rides on it come
    /// after them, counted on.
    pub pads: Vec<u32>,
    /// Their numbers.
    pub numbers: Vec<String>,
    /// Where its pins start in [`Layout::pins`].
    pub first_pin: u32,
    /// In square millimetres, on the side it is on.
    pub area: f64,
}

/// Two pins that should be near each other, as places in [`Layout::pins`].
#[derive(Clone, Copy, Debug)]
pub struct Pull {
    pub kind: BondKind,
    pub parts: [u32; 2],
    /// As places in [`Part::pads`].
    pub pins: [u32; 2],
    pub back: Option<[u32; 2]>,
    /// How many millimetres of ordinary track a millimetre between them is worth.
    pub weight: f64,
}

#[derive(Clone, Debug)]
pub struct Problem {
    pub parts: Vec<Part>,
    pub region: Region,
    /// The same for parts that are too tall for some places: without the areas of the lowest limit, of
    /// the two lowest, and so on.
    pub low: Vec<Region>,
    pub layout: Layout,
    pub pulls: Vec<Pull>,
    /// For each part, its places in `pulls`.
    pub pulls_of: Vec<Vec<u32>>,
    /// For each pin, its part and its place there.
    pub owner: Vec<(u32, u32)>,
    /// Parts that warm others, and for each part the places in that list.
    pub warmings: Vec<Warming>,
    pub warmings_of: Vec<Vec<u32>>,
    /// What goes under metal shields.
    pub covers: Vec<Cover>,
    pub covers_of: Vec<Vec<u32>>,
    /// For each net, its pins. Empty for nets that a plane feeds.
    pub pins_of: Vec<Vec<u32>>,
    /// What needs a wider gap than all other copper, if anything does.
    pub apart: Option<Apart>,
    /// Channels that repeat, and parts that should stand in rows.
    pub alike: Alike,
    pub roles: Roles,
    /// How many pads each part has of its own.
    before: Vec<u32>,
    /// For each net, what kind of signal it carries.
    pub buses: Vec<Bus>,
    /// What a millimetre away from its first place costs a part, in millimetres of track.
    pub staying: f64,
    /// The board has no closed outline, so a rectangle stands for it.
    pub has_no_outline: bool,
    /// Nothing at all of an outline was drawn, so this can become it.
    pub new_outline: Option<Outline>,
    /// How far a new board reaches around its parts, once they have their places. What is left over is cut off.
    pub margin: Option<Nm>,
}

fn weight(kind: BondKind) -> f64 {
    match kind {
        BondKind::HotLoop => 8.0,
        BondKind::Switching => 5.0,
        BondKind::Clock => 4.0,
        BondKind::ClockLoad => 4.0,
        BondKind::Decoupling => 4.0,
        BondKind::Bridge => 3.0,
        BondKind::Sensitive => 3.0,
        BondKind::Protection => 3.0,
        BondKind::Filter => 2.0,
        BondKind::Bulk => 1.5,
    }
}

/// How much more a millimetre of a signal counts than of slow ones, in percent.
fn extra(bus: Bus) -> u32 {
    match bus {
        // Loses power on the way, and with a switch at its end it also radiates.
        Bus::Radio => 300,
        Bus::Switching => 200,
        Bus::Crystal => 100,
        _ => match bus.needs().edge {
            ..=100.0 => 100,
            ..=500.0 => 60,
            ..=1500.0 => 30,
            _ => 0,
        },
    }
}

/// Turns a box by quarter turns, counterclockwise as seen on the screen.
pub fn turned(r: Rect, quarters: usize) -> Rect {
    let angle = Angle(90.0 * quarters as f64);
    Rect::of([r.min.rotated(angle), r.max.rotated(angle)])
}

/// Turned over top to bottom, as flipping a part changes its own coordinates.
pub fn mirrored(r: Rect) -> Rect {
    Rect { min: pt(r.min.x, -r.max.y), max: pt(r.max.x, -r.min.y) }
}

pub fn shifted(r: &Rect, by: Pt) -> Rect {
    Rect { min: r.min + by, max: r.max + by }
}

struct Builder {
    /// Half of the least clearance between copper.
    half_clearance: Nm,
    edge_clearance: Nm,
    /// Between the wall of a hole and copper.
    hole_clearance: Nm,
    /// How many copper layers hold tracks.
    track_layers: u32,
    /// The room that a via takes with its clearance, if there is to be room for vias beside pads.
    via: Option<Nm>,
}

/// So many millimetres of a chip's side for a pin need no room for vias of their own.
const FINE: f64 = 0.66;
/// Room for vias is only left if the parts with it do not cover more than this of a drawn board.
const CROWDED: f64 = 0.55;
/// If they cover more than this of a side, there is no room for all of them there, and they go to both.
const FULL: f64 = 0.75;
/// Only parts smaller than this, in mm², go to the other side: the board is soldered twice, and what is there
/// hangs upside down the second time. People keep the large chips on one side too.
const LIGHT: f64 = 25.0;

/// The room for vias beside the pads of a part: at the ends of small parts, so that one via fits between
/// two of them, and along the sides of chips with fine pins, where a via for each pin takes more than
/// one row.
fn way_out(kind: Kind, pins: &[PinShape], copper: Rect, via: Nm) -> Vec<Rect> {
    let (w, h) = copper.size();
    if pins.len() == 2 && kind.is_passive() {
        let by = if w > h { pt(via / 2, 0) } else { pt(0, via / 2) };
        return vec![Rect { min: copper.min - by, max: copper.max + by }];
    }
    let mut out = Vec::new();
    for quarter in 0..4 {
        // Turned so that the side is on the right.
        let turn = Angle(90.0 * f64::from(quarter));
        let edge = turned(copper, quarter as usize).max.x;
        let half = |p: &PinShape| if quarter % 2 == 1 { (p.half.1, p.half.0) } else { p.half };
        let on_side = pins.iter().map(|p| (p.at.rotated(turn), half(p))).filter(|(at, half)| at.x + half.0 > edge - MM / 5);
        let along: Vec<Nm> = on_side.map(|(at, _)| at.y).collect();
        let (Some(&low), Some(&high)) = (along.iter().min(), along.iter().max()) else { continue };
        let pitch = f64::from(high - low) / (along.len().max(2) - 1) as f64;
        if along.len() >= 4 && pitch > 0.0 && pitch < FINE * f64::from(MM) {
            let deep = (f64::from(via) * f64::from(via) / pitch) as Nm;
            let strip = Rect { min: pt(edge, low), max: pt(edge + deep, high) };
            out.push(turned(strip, (4 - quarter as usize) % 4));
        }
    }
    out
}

/// The pad's copper around the part's origin, turned to the first pose.
pub(crate) fn pad_box(f: &Footprint, base: Angle, pad: &Pad) -> Rect {
    let on = if pad.layers.contains(Layer::F_CU) { Layer::F_CU } else { Layer::B_CU };
    let shapes = pad_copper(pad, pad.stack.on(on), MAX_ERROR);
    let mut points = Vec::new();
    for s in &shapes {
        let b = s.bounds();
        points.extend([b.min, pt(b.max.x, b.min.y), b.max, pt(b.min.x, b.max.y)]);
    }
    let hole = pad.drill.map_or(0, |d| d.size.x.max(d.size.y) / 2);
    points.extend([pad.position - pt(hole, hole), pad.position + pt(hole, hole)]);
    // Corners of a pad that lies aslant would be too far out if its box were turned back.
    let level = (pad.angle.0 - f.transform.rotate.0 + base.0).rem_euclid(90.0) == 0.0;
    if level && !shapes.is_empty() && f.transform.rotate.0.rem_euclid(90.0) != base.0.rem_euclid(90.0) {
        let copper = pad.stack.on(on);
        let own = Angle(pad.angle.0 - f.transform.rotate.0 + base.0);
        let at = f.transform.invert(ecad_shape::item::pad_center(pad, copper)).rotated(base);
        let half = pt(copper.size.x / 2, copper.size.y / 2).rotated(own);
        return Rect::of([at - half, at + half]);
    }
    Rect::of(points.into_iter().map(|p| f.transform.invert(p).rotated(base)))
}

impl Builder {
    /// The bits of a pad's copper among the layers for tracks.
    fn layer_bits(&self, pad: &Pad) -> u32 {
        if pad.layers.contains(Layer::F_CU) && pad.layers.contains(Layer::B_CU) {
            return (1 << self.track_layers) - 1;
        }
        if pad.layers.contains(Layer::B_CU) { 1 << (self.track_layers - 1) } else { 1 }
    }

    fn courtyard(&self, f: &Footprint, base: Angle, side: Layer) -> Vec<Rect> {
        let closed = courtyard(f, side);
        if !closed.is_good {
            return Vec::new();
        }
        let local = |ring: &Ring| -> Ring {
            ring.iter().map(|&p| f.transform.invert(p).rotated(base)).collect()
        };
        let boxes = closed.area.polygons.iter().flat_map(|p| cover(&local(&p.outline)));
        boxes.map(|b| b.grown(YARD_SLACK)).collect()
    }

    /// What is drawn of a part without a courtyard.
    fn body(&self, f: &Footprint, base: Angle) -> Rect {
        let drawn = f.shapes.iter().filter(|s| {
            [Layer::F_FAB, Layer::B_FAB, Layer::F_SILK, Layer::B_SILK].iter().any(|&l| s.layers.contains(l))
        });
        let shapes = drawn.flat_map(|s| drawing(&s.geometry, s.width, false, MAX_ERROR));
        let corners = shapes.flat_map(|s| {
            let b = s.bounds();
            [b.min, pt(b.max.x, b.min.y), b.max, pt(b.min.x, b.max.y)]
        });
        Rect::of(corners.map(|p| f.transform.invert(p).rotated(base)))
    }

    /// Copper of a part that is drawn and not a pad, such as a fiducial made of a circle, with its side.
    fn drawn_copper(&self, f: &Footprint, base: Angle) -> Vec<(usize, Rect)> {
        let mut out = Vec::new();
        for s in &f.shapes {
            let sides = [(FRONT, Layer::F_CU), (BACK, Layer::B_CU)].into_iter().filter(|(_, l)| s.layers.contains(*l));
            let b = drawing(&s.geometry, s.width, true, MAX_ERROR).iter().fold(Rect::EMPTY, |a, s| a.union(s.bounds()));
            let corners = [b.min, pt(b.max.x, b.min.y), b.max, pt(b.min.x, b.max.y)];
            let own = Rect::of(corners.map(|p| f.transform.invert(p).rotated(base))).grown(self.half_clearance);
            out.extend(sides.filter(|_| !b.is_empty()).map(|(on, _)| (on, own)));
        }
        out
    }

    /// The first pose of a part, on the side it is on. What is ahead of its `front` may be off the
    /// board.
    fn shape(&self, f: &Footprint, kind: Kind, base: Angle, side: usize, front: Option<&mut Facing>) -> (Shape, Vec<u32>) {
        let mut shape = Shape::default();
        let drawn = self.drawn_copper(f, base);
        if kind == Kind::Graphic && drawn.is_empty() {
            return (shape, Vec::new());
        }
        let layers = [Layer::F_COURTYARD, Layer::B_COURTYARD];
        for on in [FRONT, BACK] {
            shape.boxes[on] = self.courtyard(f, base, layers[on]);
        }
        let mut pads = Vec::new();
        let mut copper = Rect::EMPTY;
        // A module that lies on a board may have its only one on the other side.
        let has_courtyard = shape.boxes.iter().any(|b| !b.is_empty());
        let mut loose = Vec::new();
        for (i, p) in f.pads.iter().enumerate() {
            let has_copper = !(p.layers & LayerSet::ALL_COPPER).is_empty() && p.kind != PadKind::Mechanical;
            let size = pad_box(f, base, p);
            let (front, back) = (p.layers.contains(Layer::F_CU), p.layers.contains(Layer::B_CU));
            // Others keep half a clearance themselves.
            let gap = if has_copper { self.half_clearance } else { self.half_clearance.max(self.hole_clearance - self.half_clearance) };
            // Some want more room for themselves, such as holes for screws.
            let gap = gap.max(p.clearance.unwrap_or(0) - self.half_clearance);
            let through = p.drill.is_some() || (front && back);
            for on in [FRONT, BACK] {
                if (has_copper || p.drill.is_some()) && (through || [front, back][on]) {
                    let grown = size.grown(gap);
                    let held = shape.boxes[on].iter().any(|b| b.contains(grown.min) && b.contains(grown.max));
                    if !held {
                        loose.push((on, grown));
                    }
                }
            }
            if has_copper || p.drill.is_some() {
                copper = copper.union(size);
            }
            if has_copper && p.net != NetId::NONE {
                pads.push(i as u32);
                let middle = pt(size.min.x / 2 + size.max.x / 2, size.min.y / 2 + size.max.y / 2);
                let (w, h) = size.size();
                shape.pins.push(PinShape {
                    at: middle,
                    half: ((w / 2) as Nm, (h / 2) as Nm),
                    layers: self.layer_bits(p),
                });
            }
        }
        if !has_courtyard && kind != Kind::MountingHole {
            let all = self.body(f, base).union(copper).grown(AROUND / 2);
            if !all.is_empty() {
                shape.boxes[side].push(all);
            }
        } else {
            // Rows of pads outside a courtyard are rare, and one box for all of a side will do unless
            // it is on the other side, where only the holes are.
            for on in [FRONT, BACK] {
                let boxes = loose.iter().filter(|l| l.0 == on).map(|l| l.1);
                shape.boxes[on].extend(boxes);
            }
        }
        if !has_courtyard {
            shape.boxes[1 - side].extend(loose.iter().filter(|l| l.0 != side).map(|l| l.1));
        }
        for (on, own) in drawn {
            shape.boxes[on].push(own);
        }
        // A slot takes the room on both sides.
        let slots = f.shapes.iter().filter(|s| s.layers.contains(Layer::EDGE));
        let slots = slots.flat_map(|s| drawing(&s.geometry, 0, false, MAX_ERROR)).flat_map(|s| {
            let b = s.bounds();
            [b.min, pt(b.max.x, b.min.y), b.max, pt(b.min.x, b.max.y)]
        });
        let slots = Rect::of(slots.map(|p| f.transform.invert(p).rotated(base)));
        // Around the part's own pads it is the outline of the whole board, as a footprint for a standard
        // size of board has it.
        let is_outline = shape.pins.iter().any(|p| slots.contains(p.at));
        if !slots.is_empty() && !is_outline {
            shape.boxes.iter_mut().for_each(|b| b.push(slots.grown(self.edge_clearance)));
        }
        for on in [FRONT, BACK] {
            shape.boxes[on] = joined(std::mem::take(&mut shape.boxes[on]));
            shape.inside.extend(shape.boxes[on].iter().map(|b| (on as u8, *b)));
        }
        if let Some(via) = self.via.filter(|_| !copper.is_empty()) {
            let room = way_out(kind, &shape.pins, copper, via);
            match (shape.boxes[side].as_mut_slice(), room.as_slice()) {
                ([own], [room]) if kind.is_passive() => *own = own.union(*room),
                _ => shape.boxes[side].extend(room),
            }
        }
        // Such as the K beside a diode's cathode, which is not to be printed on another part's pads.
        let own_names: Vec<NodeId> = names_of(f).map(|t| t.node).collect();
        for t in f.texts.iter().filter(|t| t.visible && !own_names.contains(&t.node)) {
            let b = item::text(t, &t.text, MAX_ERROR).bounds();
            let corners = [b.min, pt(b.max.x, b.min.y), b.max, pt(b.min.x, b.max.y)];
            let b = Rect::of(corners.map(|p| f.transform.invert(p).rotated(base)));
            for (on, layer) in [(FRONT, Layer::F_SILK), (BACK, Layer::B_SILK)] {
                if t.layer == layer && !b.is_empty() && b.size().0.max(b.size().1) < 5 * i64::from(MM) {
                    shape.boxes[on].push(b);
                }
            }
        }
        // The same for small marks and lines beside the courtyard, such as the plus of a capacitor.
        for s in &f.shapes {
            let b = drawing(&s.geometry, s.width, false, MAX_ERROR).iter().fold(Rect::EMPTY, |a, s| a.union(s.bounds()));
            let corners = [b.min, pt(b.max.x, b.min.y), b.max, pt(b.min.x, b.max.y)];
            let b = Rect::of(corners.map(|p| f.transform.invert(p).rotated(base)));
            let (long, short) = (b.size().0.max(b.size().1), b.size().0.min(b.size().1));
            let is_slim = long < 2 * i64::from(MM) || short < i64::from(MM) / 2 && f.pads.len() <= FEW_PADS;
            for (on, layer) in [(FRONT, Layer::F_SILK), (BACK, Layer::B_SILK)] {
                let is_held = || shape.boxes[on].iter().any(|r| r.contains(b.min) && r.contains(b.max));
                if s.layers.contains(layer) && !b.is_empty() && is_slim && !is_held() {
                    shape.boxes[on].push(b);
                }
            }
        }
        // Such as the room around an antenna. It may hang over the edge.
        for (area, sides) in f.zones.iter().filter_map(keep_out) {
            for on in [FRONT, BACK].into_iter().filter(|&on| sides[on]) {
                let ring = |r: &Ring| r.iter().map(|&p| f.transform.invert(p).rotated(base)).collect::<Ring>();
                shape.boxes[on].extend(area.polygons.iter().flat_map(|p| cover(&ring(&p.outline))));
            }
        }
        for on in [FRONT, BACK] {
            shape.bounds[on] = shape.boxes[on].iter().fold(Rect::EMPTY, |a, b| a.union(*b));
            shape.extent = shape.extent.union(shape.bounds[on]);
        }
        let near_edge = copper.grown(self.edge_clearance);
        if !copper.is_empty() && !shape.boxes[side].iter().any(|b| b.contains(near_edge.min) && b.contains(near_edge.max)) {
            shape.inside.push((side as u8, near_edge));
        }
        if let Some(front) = front {
            let clip = |b: &mut Rect, end: Nm| match front.quarter & 3 {
                0 => b.max.x = b.max.x.min(end),
                1 => b.min.y = b.min.y.max(-end),
                2 => b.min.x = b.min.x.max(-end),
                _ => b.max.y = b.max.y.min(end),
            };
            if !front.is_drawn && !copper.is_empty() {
                front.at = front.at.max(crate::edge::far_side(&near_edge, front.quarter) + YARD_SLACK);
            }
            // A little less, as the raster of the board counts cells that are only touched.
            shape.inside.iter_mut().for_each(|(_, b)| clip(b, front.at - 100_000));
            shape.inside.retain(|(_, b)| b.min.x < b.max.x && b.min.y < b.max.y);
            if !front.is_drawn && !copper.is_empty() {
                shape.inside.push((side as u8, near_edge));
            }
        }
        shape.copper = if copper.is_empty() { shape.extent } else { copper };
        (shape, pads)
    }

    fn poses(&self, first: Shape) -> Vec<Shape> {
        let turn = |s: &Shape, q: usize| {
            let pin = |p: &PinShape| PinShape {
                at: p.at.rotated(Angle(90.0 * q as f64)),
                half: if q % 2 == 1 { (p.half.1, p.half.0) } else { p.half },
                ..*p
            };
            Shape {
                boxes: [0, 1].map(|on| s.boxes[on].iter().map(|b| turned(*b, q)).collect()),
                bounds: s.bounds.map(|b| if b.is_empty() { b } else { turned(b, q) }),
                inside: s.inside.iter().map(|(on, b)| (*on, turned(*b, q))).collect(),
                pins: s.pins.iter().map(pin).collect(),
                extent: if s.extent.is_empty() { s.extent } else { turned(s.extent, q) },
                copper: if s.copper.is_empty() { s.copper } else { turned(s.copper, q) },
            }
        };
        let all = (1u32 << self.track_layers) - 1;
        let other_side = |bits: u32| (bits.reverse_bits() >> (32 - self.track_layers)) & all;
        let flip = |b: &Rect| if b.is_empty() { *b } else { mirrored(*b) };
        let over = Shape {
            boxes: [1, 0].map(|on| first.boxes[on].iter().map(flip).collect()),
            bounds: [flip(&first.bounds[1]), flip(&first.bounds[0])],
            inside: first.inside.iter().map(|(on, b)| (1 - on, flip(b))).collect(),
            pins: first.pins.iter().map(|p| PinShape {
                at: pt(p.at.x, -p.at.y),
                half: p.half,
                layers: other_side(p.layers),
            }).collect(),
            extent: flip(&first.extent),
            copper: flip(&first.copper),
        };
        (0..POSES).map(|i| if i < 4 { turn(&first, i) } else { turn(&over, i - 4) }).collect()
    }
}

/// Leaves out boxes that lie in others.
fn joined(boxes: Vec<Rect>) -> Vec<Rect> {
    let holds = |a: &Rect, b: &Rect| a.contains(b.min) && a.contains(b.max);
    let mut out: Vec<Rect> = Vec::new();
    for b in boxes {
        if !out.iter().any(|o| holds(o, &b)) {
            out.retain(|o| !holds(&b, o));
            out.push(b);
        }
    }
    out
}

/// The nets that a plane or a large fill feeds, and how many copper layers are left for tracks.
fn planes(board: &Board, roles: &Roles, copper: &[Layer], area: f64) -> (Vec<bool>, u32) {
    let mut is_plane = vec![false; board.nets.len()];
    let mut covered = vec![0.0; copper.len()];
    let mut has_fills = false;
    for z in board.zones.iter().filter(|z| z.keepout.is_none() && z.teardrop.is_none()) {
        let Some(outline) = z.outline.first() else { continue };
        let size = ecad_poly::ring_area(&ring_of(outline)).abs() / area.max(1.0);
        let power = roles.kind(z.net) != NetKind::Signal;
        if z.net != NetId::NONE && power && size > 0.3 {
            is_plane[z.net.0 as usize] = true;
            has_fills = true;
            for (i, _) in copper.iter().enumerate().filter(|(_, l)| z.layers.contains(**l)) {
                covered[i] += size;
            }
        }
    }
    let inner = |i: usize| i > 0 && i + 1 < copper.len();
    let is_power = |l: &Layer| board.layers.iter().any(|d| d.layer == *l && d.kind == "power");
    let mut taken = (0..copper.len()).filter(|&i| inner(i) && (covered[i] > 0.6 || is_power(&copper[i]))).count();
    if !has_fills {
        // A board that is only starting. Ground gets a fill on nearly every board, and with inner
        // layers the main supply does too.
        for (net, on) in is_plane.iter_mut().enumerate() {
            *on = roles.kind(NetId(net as u32)) == NetKind::Ground && copper.len() > 1;
        }
        if copper.len() >= 4 {
            let supplies = (0..board.nets.len()).filter(|&n| roles.kind(NetId(n as u32)) == NetKind::Supply);
            if let Some(main) = supplies.max_by_key(|&n| roles.nets[n].pads.len()) {
                is_plane[main] = true;
            }
            taken = taken.max(copper.len() / 2 - 1).min(copper.len() - 2);
        }
    }
    (is_plane, (copper.len() - taken).clamp(1, 31) as u32)
}

/// The limits of height of a board, and how tall its parts are.
struct Heights {
    limits: Vec<Limit>,
    /// All heights that there is a limit for, the lowest first.
    levels: Vec<f64>,
    /// For each footprint, how far it reaches up from its own side and from the other.
    reach: Vec<[f64; 2]>,
}

impl Heights {
    fn new(board: &Board) -> Heights {
        let limits = limits(board);
        let mut levels: Vec<f64> = limits.iter().map(|l| l.mm).collect();
        levels.sort_by(f64::total_cmp);
        levels.dedup();
        let heights = if limits.is_empty() { Vec::new() } else { ecad_space::heights(board) };
        let reach = board.footprints.iter().zip(heights).map(|(f, h)| reach(f, h)).collect();
        Heights { limits, levels, reach }
    }

    /// What is too tall for all of its side goes to the other one, unless a person wants it here. If it is
    /// too tall for both, it stays, and the check of the finished board says so.
    fn choose_sides(&self, parts: &mut [Part]) {
        let most = |side: usize| {
            let whole = self.limits.iter().filter(|l| l.side == side && l.area.is_none());
            whole.map(|l| l.mm).fold(f64::INFINITY, f64::min)
        };
        for (p, reach) in parts.iter_mut().zip(&self.reach) {
            let fits = |own: usize| reach[0] <= most(own) && reach[1] <= most(1 - own);
            let on = p.stands_on();
            if !fits(on) && !p.is_fixed && p.may_flip() && fits(1 - on) {
                p.home.pose ^= 4;
                p.flip = None;
                p.too_tall = Some(most(on));
            } else if fits(on) && !fits(1 - on) {
                p.flip = None;
            }
            let is_lost = !fits(on) && !fits(1 - on) || p.wish.is_some_and(|w| w.side.is_some()) && !fits(on);
            if !is_lost {
                p.over = reach.map(|r| self.levels.iter().filter(|&&l| l < r).count() as u8);
            }
        }
    }

    fn regions(&self, area: &PolySet, blocked: &[(PolySet, [bool; 2])]) -> Vec<Region> {
        let region = |n: usize| {
            let mut blocked = blocked.to_vec();
            for l in self.limits.iter().filter(|l| l.mm <= self.levels[n]) {
                let sides = [l.side == FRONT, l.side == BACK];
                blocked.push((l.area.clone().unwrap_or_else(|| area.clone()), sides));
            }
            Region::new(area, &blocked)
        };
        (0..self.levels.len()).map(region).collect()
    }
}

impl Part {
    /// The side it is going to be on, unless it flips.
    pub fn stands_on(&self) -> usize {
        self.side ^ usize::from(self.home.pose & 4 != 0)
    }

    /// No person said where it has to be.
    pub fn is_free(&self) -> bool {
        self.wish.is_none()
    }

    /// Nothing settles which side it is on.
    fn may_flip(&self) -> bool {
        self.too_tall.is_none() && self.wish.is_none_or(|w| w.side.is_none())
    }
}

impl Problem {
    pub fn new(board: &Board, roles: Roles, options: &Options) -> Problem {
        let rules = Rules::load(board, &NoShapes);
        let setup = &rules.settings.setup;
        let copper: Vec<Layer> = {
            let mut all: Vec<Layer> = board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
            all.sort_by_key(|l| l.copper_depth());
            all
        };
        let mut closed = board_area(board, MAX_ERROR);
        let has_no_outline = !closed.is_good || closed.area.is_empty();
        let size = if has_no_outline { f64::MAX } else { closed.area.area().abs() };
        let (is_plane, track_layers) = planes(board, &roles, &copper, size);
        let class = |net: usize| rules.net_class(NetId(net as u32));
        let clearance = class(0).get(Size::Clearance).unwrap_or(200_000).max(setup.clearance);
        let builder = Builder {
            half_clearance: clearance / 2,
            edge_clearance: setup.edge_clearance.max(0),
            hole_clearance: setup.hole_clearance,
            track_layers,
            via: None,
        };
        let via = class(0).get(Size::ViaDiameter).unwrap_or(600_000).max(setup.via_diameter) + clearance;

        let mut stays = what_stays(board, &roles, options, (!has_no_outline).then_some(&closed.area));
        let cuts = |f: &Footprint| f.shapes.iter().any(|s| s.layers.contains(Layer::EDGE));
        let loose: Vec<usize> = (0..stays.len()).filter(|&i| !stays[i] && cuts(&board.footprints[i])).collect();
        if !loose.is_empty() && !has_no_outline {
            // Slots move with their part. But if a part draws the outline itself, it stays.
            let moves: HashSet<NodeId> = loose.iter().map(|&i| board.footprints[i].node).collect();
            let without = board_area_with(board, |f| !moves.contains(&f.node), MAX_ERROR);
            if without.is_good && !without.area.is_empty() {
                closed = without;
            } else {
                loose.iter().for_each(|&i| stays[i] = true);
            }
        }
        let mut parts = parts_of(board, &roles, options, &stays, &Builder { via: (!options.tight).then_some(via), ..builder }, has_no_outline);
        if options.grown != 1.0 && !has_no_outline {
            closed.area = grown(&closed.area, options.grown);
        }
        let size = size * options.grown.powi(2);
        let heights = Heights::new(board);
        heights.choose_sides(&mut parts);
        let covered = |parts: &[Part]| {
            let on = |side: usize| parts.iter().filter(|p| p.stands_on() == side).map(|p| p.area).sum::<f64>();
            on(FRONT).max(on(BACK)) / (size / f64::from(MM).powi(2))
        };
        if covered(&parts) > CROWDED {
            parts = parts_of(board, &roles, options, &stays, &builder, has_no_outline);
            heights.choose_sides(&mut parts);
            if options.only.is_none() && covered(&parts) > FULL {
                let may = |p: &&mut Part| !p.is_fixed && p.may_flip() && p.area < LIGHT && !matches!(p.kind, Kind::Connector | Kind::Switch | Kind::Battery | Kind::TestPoint | Kind::Led);
                parts.iter_mut().filter(may).for_each(|p| p.flip = Some(FLIPPED));
            }
        }
        if options.only.is_none() {
            join_units(board, &mut parts, has_no_outline);
        }
        let covers = covers(board, &roles, &mut parts);
        let mut pins: Vec<Pin> = Vec::new();
        for i in 0..parts.len() {
            parts[i].first_pin = pins.len() as u32;
            let part = &parts[i];
            let rider = parts.iter().position(|p| p.ride.is_some_and(|r| r.on == i as u32));
            let own = &board.footprints[i].pads;
            let net = |pad: u32| match own.get(pad as usize) {
                Some(p) => p.net.0,
                None => rider.map_or(0, |r| board.footprints[r].pads[pad as usize - own.len()].net.0),
            };
            let at = &part.shapes[usize::from(part.start.pose)];
            pins.extend(at.pins.iter().zip(&part.pads).map(|(p, &pad)| Pin {
                net: Some(net(pad)),
                at: p.at + part.start.at,
                half: p.half,
                layers: p.layers,
            }));
        }

        under_chips(board, &roles, &mut parts);

        // Without parts on the back, the room of pins there says nothing that the front does not.
        for side in [FRONT, BACK] {
            let lives = |p: &Part| p.stands_on() == side && p.kind != Kind::MountingHole && !p.shapes[0].boxes[side].is_empty();
            if parts.iter().all(|p| p.flip.is_none()) && !parts.iter().any(lives) {
                for shape in parts.iter_mut().flat_map(|p| &mut p.shapes) {
                    shape.boxes[side].clear();
                    shape.bounds[side] = Rect::EMPTY;
                }
            }
        }

        let apart = Apart::new(board, &rules, &parts, clearance);
        let mut new_outline = None;
        let area = if has_no_outline {
            let (outline, is_new) = frame(board, &parts, options, apart.as_ref().map_or(0.0, |a| a.room(&parts)));
            new_outline = is_new.then_some(outline);
            outline.polygon()
        } else {
            closed.area
        };
        let fixed = board.footprints.iter().zip(&parts).filter(|(_, p)| p.is_fixed);
        let zones = board.zones.iter().chain(fixed.flat_map(|(f, _)| &f.zones));
        let blocked: Vec<_> = zones.filter_map(keep_out).collect();
        let region = Region::new(&area, &blocked);
        let low = heights.regions(&area, &blocked);
        crate::wish::settle(&mut parts, &region);
        if options.only.is_none() {
            holes_to_corners(&mut parts, &region);
        }
        let intent = Intent::of(board, &roles, &rules);
        let buses: Vec<Bus> = intent.nets.iter().map(|n| if n.kind == NetKind::Signal { n.bus } else { Bus::Slow }).collect();
        let nets = (0..board.nets.len()).map(|n| Net {
            pitch: class(n).get(Size::TrackWidth).unwrap_or(200_000).max(setup.track_width)
                + class(n).get(Size::Clearance).unwrap_or(200_000).max(setup.clearance),
            plane: is_plane[n],
            extra: extra(buses[n]),
        });
        let layout = Layout {
            outline: area.rings().cloned().collect(),
            layers: track_layers,
            nets: nets.collect(),
            pins,
            blocks: Vec::new(),
        };
        let own = |(i, p): (usize, &Part)| (0..p.pads.len()).map(move |k| (i as u32, k as u32)).collect::<Vec<_>>();
        let owner = parts.iter().enumerate().flat_map(own).collect();
        let mut pins_of = vec![Vec::new(); layout.nets.len()];
        for (i, pin) in layout.pins.iter().enumerate() {
            if let Some(net) = pin.net.filter(|&n| !layout.nets[n as usize].plane) {
                pins_of[net as usize].push(i as u32);
            }
        }
        let mut problem = Problem {
            pulls_of: vec![Vec::new(); parts.len()],
            warmings: Vec::new(),
            warmings_of: vec![Vec::new(); parts.len()],
            covers_of: covers_of(&covers, parts.len()),
            covers,
            owner,
            pins_of,
            alike: Alike::new(board, &roles, &parts),
            before: board.footprints.iter().map(|f| f.pads.len() as u32).collect(),
            parts,
            region,
            low,
            layout,
            pulls: Vec::new(),
            roles,
            buses,
            staying: 0.0,
            apart,
            has_no_outline,
            new_outline,
            // A board that is to stay cool keeps its room.
            margin: (options.warmth <= 1.0).then_some(if options.tight { 0 } else { crate::frame::MARGIN }),
        };
        problem.add_pulls();
        // One part alone goes where it was asked to.
        if options.only.as_ref().is_none_or(|o| o.len() > 1) {
            let bonds: HashSet<[u32; 2]> = problem.pulls.iter().map(|p| p.parts).collect();
            problem.warmings = warmings(board, &problem.roles, &intent, &problem.parts, &bonds, options.warmth);
        }
        for (i, w) in problem.warmings.iter().enumerate() {
            w.parts.iter().for_each(|&p| problem.warmings_of[p as usize].push(i as u32));
        }
        problem
    }

    fn add_pulls(&mut self) {
        let on = |part: u32| self.parts[part as usize].ride.map_or(part, |r| r.on);
        let pin = |r: ecad_roles::PadRef| {
            let lead = on(r.part);
            let pad = if lead == r.part { r.pad } else { self.before[lead as usize] + r.pad };
            self.parts[lead as usize].pads.iter().position(|&p| p == pad).map(|i| i as u32)
        };
        let pull = |b: &Bond| {
            let back = b.back.and_then(|(a, b)| Some([pin(a)?, pin(b)?]));
            Some(Pull {
                kind: b.kind,
                parts: [on(b.from.part), on(b.to.part)],
                pins: [pin(b.from)?, pin(b.to)?],
                back,
                weight: weight(b.kind),
            })
        };
        self.pulls = self.roles.bonds.iter().filter_map(pull).filter(|p| p.parts[0] != p.parts[1]).collect();
        for (i, p) in self.pulls.iter().enumerate() {
            for part in p.parts {
                self.pulls_of[part as usize].push(i as u32);
            }
        }
    }

    /// Where a part is when the parts are at these places.
    pub fn place_of(&self, part: usize, places: &[Place]) -> Place {
        self.parts[part].ride.map_or(places[part], |r| r.place(places[r.on as usize]))
    }

    /// How many cells of a box that belongs to a part are off the board, or where the part may not be.
    pub fn outside(&self, part: usize, place: Place, side: usize, r: &Rect) -> i64 {
        let part = &self.parts[part];
        let own = part.side ^ usize::from(place.pose & 4 != 0);
        match part.over[usize::from(side != own)] {
            0 => self.region.outside(side, r),
            n => self.low[usize::from(n) - 1].outside(side, r),
        }
    }

    pub fn shape(&self, part: usize, place: Place) -> &Shape {
        &self.parts[part].shapes[place.pose as usize]
    }
}

/// An area so many times as long and wide, around its middle.
fn grown(area: &PolySet, by: f64) -> PolySet {
    let middle = crate::state::middle(&area.bounds());
    let far = |p: &Pt| {
        let d = *p - middle;
        middle + pt((f64::from(d.x) * by) as Nm, (f64::from(d.y) * by) as Nm)
    };
    let ring = |r: &Ring| r.iter().map(far).collect::<Ring>();
    let mut area = area.clone();
    for p in &mut area.polygons {
        p.outline = ring(&p.outline);
        p.holes = p.holes.iter().map(ring).collect();
    }
    area
}

fn covers_of(covers: &[Cover], parts: usize) -> Vec<Vec<u32>> {
    let mut out = vec![Vec::new(); parts];
    for (k, c) in covers.iter().enumerate() {
        c.parts.iter().for_each(|&p| out[p as usize].push(k as u32));
    }
    out
}

/// The parts as they are before any of them moves.
fn parts_of(board: &Board, roles: &Roles, options: &Options, stays: &[bool], builder: &Builder, is_new: bool) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::with_capacity(board.footprints.len());
    for (f, role) in board.footprints.iter().zip(&roles.parts) {
        let side = if f.side == Layer::B_CU { BACK } else { FRONT };
        let is_fixed = stays[parts.len()];
        let angle = f.transform.rotate.normalized().0;
        // A part that lies aslant stays so if it stays, and is put straight if it moves.
        let quarters = (angle / 90.0).round();
        let stays = is_fixed || options.keep_angles;
        let wish = wish(f).and_then(Result::ok).filter(|_| !is_fixed);
        // On the other side the same angle looks mirrored.
        let is_over = wish.and_then(|w| w.side).is_some_and(|s| s != side);
        let wanted = wish.and_then(|w| w.turned).map(|a| if is_over { -a } else { a }.rem_euclid(90.0));
        let base = wanted.unwrap_or(if stays { angle - (angle / 90.0).floor() * 90.0 } else { 0.0 });
        let turns = if stays { (angle / 90.0).floor() } else { quarters };
        let start = Place { at: f.transform.translate, pose: (turns as u8) % 4 };
        let mut home = Place { pose: start.pose | if is_over { 4 } else { 0 }, ..start };
        if let Some(a) = wish.and_then(|w| w.turned) {
            let turns = ((if is_over { a + base } else { a - base }) / 90.0).round();
            home.pose = home.pose & 4 | turns.rem_euclid(4.0) as u8;
        }
        let mut front = facing(f, role.kind).filter(|_| !is_fixed && base == 0.0);
        let (mut first, pads) = builder.shape(f, role.kind, Angle(base), side, front.as_mut());
        let card = unit::card(f, Angle(base)).filter(|_| is_new && !is_fixed);
        if let Some(card) = card {
            first.inside.push((side as u8, card));
        }
        let edge = match is_fixed || base != 0.0 || card.is_some() {
            true => None,
            false => EdgeWish::new(role.kind, front, &first.extent, crate::state::middle(&first.copper), pads.len()),
        };
        let edge = match wish.and_then(|w| w.spot) {
            Some(Spot::Edge(quarter, _)) => {
                let front = front.filter(|_| wanted.is_none());
                let pose = wanted.map(|_| home.pose);
                Some(EdgeWish::at(quarter, pose, front, &first.extent, crate::state::middle(&first.copper), pads.len()))
            }
            _ => edge,
        };
        let area = |r: &Rect| r.size().0 as f64 * r.size().1 as f64 / f64::from(MM).powi(2);
        let area = first.boxes[side].iter().map(area).sum();
        let shapes = builder.poses(first);
        parts.push(Part {
            node: f.node,
            kind: role.kind,
            reference: role.reference.clone(),
            base: Angle(base),
            angle: Angle(angle),
            side,
            start,
            home,
            wish,
            over: [0; 2],
            too_tall: None,
            edge,
            notch: notch(f).filter(|_| base == 0.0),
            is_fixed: is_fixed || pads.is_empty() && first_is_empty(&shapes[0]),
            ride: None,
            flip: (options.both_sides && !is_fixed && wish.is_none_or(|w| w.side.is_none())).then_some(FLIPPED),
            shapes,
            numbers: pads.iter().map(|&p| f.pads[p as usize].number.clone()).collect(),
            pads,
            first_pin: 0,
            area,
        });
    }
    parts
}

/// What it costs a part to be on the other side than before, in millimetres of track. Parts there are
/// harder to reach and to see, so it has to be worth it.
const FLIPPED: f64 = 4.0;
/// For capacitors under a chip with a field of pins.
const UNDER_CHIP: f64 = 1.0;
/// Chips with a field of at least so many pins get capacitors under them. If the board has parts on both
/// sides anyway, smaller ones do too.
const FIELD: [usize; 2] = [100, 40];

/// Lets capacitors go to the other side of the board, right under the chips that they steady, if the
/// pins of those lie in a field. Around such a chip they are far from the pins in its middle, and in the
/// way of all tracks that come out.
fn under_chips(board: &Board, roles: &Roles, parts: &mut [Part]) {
    let is_small = |p: &&Part| p.kind.is_passive() && !p.pads.is_empty();
    let has_back = [FRONT, BACK].iter().all(|&side| parts.iter().filter(is_small).any(|p| p.stands_on() == side));
    let copper = board.layers.iter().filter(|l| l.layer.is_copper()).count();
    let has_field: Vec<bool> = parts.iter().map(|p| {
        let (pins, r) = (&p.shapes[0].pins, p.shapes[0].copper);
        let is_inside = |q: &&PinShape| {
            let deep = r.size().0.min(r.size().1) as f64 / 5.0;
            let near = [q.at.x - r.min.x, r.max.x - q.at.x, q.at.y - r.min.y, r.max.y - q.at.y];
            f64::from(near.into_iter().min().unwrap_or(0)) > deep
        };
        let is_chip = matches!(p.kind, Kind::Chip | Kind::Regulator);
        is_chip && copper > 2 && pins.len() >= FIELD[usize::from(has_back)] && pins.iter().filter(is_inside).count() * 5 > pins.len()
    }).collect();
    for b in roles.bonds.iter().filter(|b| matches!(b.kind, BondKind::Decoupling | BondKind::Bulk)) {
        let part = &mut parts[b.from.part as usize];
        if has_field[b.to.part as usize] && part.kind == Kind::Capacitor && !part.is_fixed && part.may_flip() && part.flip.is_none() {
            part.flip = Some(UNDER_CHIP);
        }
    }
}

/// Makes one of parts that belong around the same origin.
fn join_units(board: &Board, parts: &mut [Part], is_new: bool) {
    let opening = |i: usize| facing(&board.footprints[i], Kind::Connector).map(|f| f.quarter);
    let units = unit::units(board, parts, opening);
    for (i, ride) in units.into_iter().enumerate() {
        let Some(ride) = ride else { continue };
        let lead = ride.on as usize;
        if parts[i].base.0 != 0.0 || parts[lead].base.0 != 0.0 {
            continue;
        }
        match (parts[lead].is_fixed, parts[i].is_fixed) {
            (true, true) => {}
            (true, false) => {
                parts[i].home = ride.place(parts[lead].start);
                parts[i].is_fixed = true;
            }
            (false, true) => {
                let back = Ride { on: i as u32, turn: (4 - ride.turn) & 3 };
                parts[lead].home = back.place(parts[i].start);
                parts[lead].is_fixed = true;
            }
            (false, false) => {
                let own = &mut parts[i];
                let shapes = std::mem::replace(&mut own.shapes, vec![Shape::default(); POSES]);
                let (pads, numbers) = (std::mem::take(&mut own.pads), std::mem::take(&mut own.numbers));
                let area = std::mem::take(&mut own.area);
                (own.is_fixed, own.ride, own.edge, own.notch) = (true, Some(ride), None, None);
                let first = board.footprints[lead].pads.len() as u32;
                let name = own.reference.clone();
                let part = &mut parts[lead];
                for pose in 0..POSES {
                    let place = ride.place(Place { at: pt(0, 0), pose: pose as u8 });
                    part.shapes[pose].join(&shapes[usize::from(place.pose)]);
                }
                part.pads.extend(pads.iter().map(|p| first + p));
                part.numbers.extend(numbers.iter().map(|n| format!("{n} ({name})")));
                part.area += area;
                if let Some(over) = unit::module(&board.footprints[lead], &board.footprints[i]) {
                    // It is plugged in from above, and lies over the board.
                    part.edge = None;
                    if is_new {
                        let side = part.side as u8;
                        for pose in 0..POSES {
                            let (on, r) = if pose < 4 { (side, over) } else { (1 - side, mirrored(over)) };
                            part.shapes[pose].inside.push((on, turned(r, pose % 4)));
                        }
                    }
                }
            }
        }
    }
}

/// Which parts are not to be moved.
fn what_stays(board: &Board, roles: &Roles, options: &Options, area: Option<&PolySet>) -> Vec<bool> {
    let heaped = heaped(board);
    let is_on_board = |f: &Footprint| {
        let middle = |p: &Pad| p.position;
        let points: Vec<Pt> = f.pads.iter().map(middle).collect();
        let points = if points.is_empty() { vec![f.transform.translate] } else { points };
        // Most pads are enough, as some connectors hang over the edge.
        area.is_some_and(|a| points.iter().filter(|&&p| a.contains(p)).count() * 2 > points.len())
    };
    let stays = |((f, role), heaped): ((&Footprint, &ecad_roles::Part), bool)| {
        if f.locked || options.stay.contains(&f.node) {
            return true;
        }
        if let Some(only) = &options.only {
            return !only.contains(&f.node);
        }
        if matches!(wish(f), Some(Ok(_))) {
            return false;
        }
        if role.kind == Kind::Graphic {
            return true;
        }
        let is_for_hands = matches!(role.kind, Kind::Connector | Kind::Switch | Kind::Battery);
        (role.kind.is_mechanical() || (is_for_hands && !options.move_connectors)) && !heaped && is_on_board(f)
    };
    board.footprints.iter().zip(&roles.parts).zip(heaped).map(stays).collect()
}

fn first_is_empty(s: &Shape) -> bool {
    s.extent.is_empty()
}

/// An area where parts or their pads are forbidden, with the sides that it is on.
fn keep_out(z: &Zone) -> Option<(PolySet, [bool; 2])> {
    let forbids = z.keepout.is_some_and(|k| k.footprints || k.pads);
    let sides = [z.layers.contains(Layer::F_CU), z.layers.contains(Layer::B_CU)];
    Some((keep_out_ring(z).filter(|_| forbids)?, sides))
}

pub(crate) fn keep_out_ring(z: &Zone) -> Option<PolySet> {
    Some(ring_of(z.outline.first()?).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(x: f64, y: f64, half: (f64, f64)) -> PinShape {
        let nm = |v: f64| (v * f64::from(MM)) as Nm;
        PinShape { at: pt(nm(x), nm(y)), half: (nm(half.0), nm(half.1)), layers: 1 }
    }

    fn around(pins: &[PinShape]) -> Rect {
        let one = |p: &PinShape| [p.at - pt(p.half.0, p.half.1), p.at + pt(p.half.0, p.half.1)];
        Rect::of(pins.iter().flat_map(one))
    }

    #[test]
    fn fine_pins_get_room_for_vias() {
        // Eight pins on the left and on the right, and three at the top.
        let sides = |pitch: f64| -> Vec<PinShape> {
            let of = |x: f64| (0..8).map(move |i| pin(x, pitch * f64::from(i), (0.4, 0.1)));
            of(-2.0).chain(of(2.0)).chain((-1..2).map(|i| pin(f64::from(i) * 0.4, -1.0, (0.1, 0.4)))).collect()
        };
        let pins = sides(0.4);
        let room = way_out(Kind::Chip, &pins, around(&pins), 600_000);
        // A via of 0.6 mm for each 0.4 mm takes 0.9 mm.
        let near = |a: Nm, b: Nm| (a - b).abs() < 1_000;
        assert_eq!(room.len(), 2);
        assert!(room.iter().any(|r| near(r.min.x, 2_400_000) && near(r.max.x, 3_300_000) && near(r.max.y, 2_800_000)), "{room:?}");
        assert!(room.iter().any(|r| near(r.max.x, -2_400_000) && near(r.min.x, -3_300_000) && near(r.min.y, 0)), "{room:?}");
        let pins = sides(1.27);
        assert!(way_out(Kind::Chip, &pins, around(&pins), 600_000).is_empty());

        let pins = [pin(-0.5, 0.0, (0.25, 0.3)), pin(0.5, 0.0, (0.25, 0.3))];
        let room = way_out(Kind::Resistor, &pins, around(&pins), 600_000);
        assert_eq!(room, [Rect { min: pt(-1_050_000, -300_000), max: pt(1_050_000, 300_000) }]);
    }
}
