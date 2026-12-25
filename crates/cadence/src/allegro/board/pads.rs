//! Pads and vias, both of which are made from padstacks.

use super::Converter;
use super::draw::{self, ERROR, angle};
use crate::allegro::blocks::{self, Block, Shape, Stack as Padstack};
use crate::allegro::file::File;
use crate::allegro::reader::Version::V172;
use ecad_geom::{Angle, Chain, Geometry, Nm, Pt, pt};
use ecad_import::Level;
use ecad_import::board::*;
use ecad_import::outline::solid;
use ecad_poly::PolySet;
use std::collections::{HashMap, HashSet};

/// What a padstack has besides copper: solder mask and paste, on both sides.
#[derive(Clone, Copy, Debug)]
struct Openings {
    mask: [Shape; 2],
    paste: [Shape; 2],
}

fn openings(file: &File, s: &Padstack) -> Openings {
    let at = |i: usize| s.fixed.get(i).copied().unwrap_or_default();
    if file.head.version >= V172 {
        Openings { mask: [at(14), at(15)], paste: [at(16), at(17)] }
    } else {
        Openings { mask: [at(1), at(5)], paste: [at(6), at(7)] }
    }
}

/// The largest holes that are made with a laser.
const LASER: Nm = 150_000;

const MASKS: [Layer; 2] = [Layer::F_MASK, Layer::B_MASK];
const PASTES: [Layer; 2] = [Layer::F_PASTE, Layer::B_PASTE];

/// A regular octagon as a rectangle whose corners are cut off.
const OCTAGON: f64 = 1.0 - std::f64::consts::FRAC_1_SQRT_2;

/// The shape of a symbol that a padstack uses, around the place of the pad.
fn symbol(file: &File, key: blocks::Key) -> Vec<Chain> {
    let Some(Block::Area(first)) = file.get(key) else { return Vec::new() };
    let mut all = Vec::new();
    for (key, b) in file.from(key, first.parent) {
        if let Block::Area(a) = b {
            let chains = draw::outlines(file, key, a);
            if chains.len() == 1 {
                all.extend(chains);
            } else {
                let mut own = draw::solid(&chains);
                own.fracture();
                all.extend(own.polygons.into_iter().map(|p| Chain::from_points(p.outline)));
            }
        }
    }
    all
}

/// Copper of any shape.
fn custom(chains: Vec<Chain>, hole: Pt) -> Option<Copper> {
    let mut all = PolySet::new();
    chains.iter().for_each(|c| all.push(c.flat(ERROR)));
    all.simplify();
    let zero = Pt::default();
    // KiCad joins the shapes with a small round pad, which must not reach out of them.
    let near = all.polygons.iter().filter(|p| p.contains(zero)).flat_map(|p| p.rings());
    let near = near.flat_map(|r| ecad_poly::edges(r)).map(|e| e.distance_to(zero)).min();
    let across = near.map_or(0, |n| (i64::from(n) * 9 / 5) as Nm).min(2_000_000);
    let across = across.max(hole.x.min(hole.y)).max(1_000);
    let shapes: Vec<Drawing> = if all.polygons.len() == chains.len() {
        chains.into_iter().map(|c| Drawing::filled(Geometry::Polygon(c), Layer::F_CU)).collect()
    } else {
        all.polygons.iter().flat_map(|p| solid(p, Layer::F_CU)).collect()
    };
    let shape = PadShape::Custom { round_anchor: true, shapes };
    (!all.is_empty()).then_some(Copper { shape, size: pt(across, across), offset: zero })
}

/// How a pad would have to grow to be like an opening. `None` if it has another shape.
fn growth(pad: &Copper, opening: &Copper) -> Option<Nm> {
    if (pad.offset - opening.offset).distance(Pt::default()) > 1_000.0 {
        return None;
    }
    let even = |a: Pt, b: Pt| {
        let d = b - a;
        ((d.x - d.y).abs() <= 2_000).then_some((d.x + d.y) / 4)
    };
    match (&pad.shape, &opening.shape) {
        (PadShape::Custom { shapes: a, .. }, PadShape::Custom { shapes: b, .. }) => {
            let [a, b] = [a, b].map(|all| match &all[..] {
                [Drawing { geometry: Geometry::Polygon(c), .. }] => Some(c),
                _ => None,
            });
            let (a, b) = (a?, b?);
            let (p, q) = (a.bounds(), b.bounds());
            let same = a.points().len() == b.points().len() && a.arc_count() == b.arc_count();
            let middle = (p.min + p.max) - (q.min + q.max);
            let size = |r: ecad_geom::Rect| r.max - r.min;
            even(size(p), size(q)).filter(|_| same && middle.distance(Pt::default()) <= 4_000.0)
        }
        (PadShape::Circle, PadShape::Circle) | (PadShape::Rect, PadShape::Rect) => {
            even(pad.size, opening.size)
        }
        (PadShape::Oval, PadShape::Oval) => even(pad.size, opening.size),
        // Round corners grow with the pad.
        (PadShape::RoundRect { .. }, PadShape::RoundRect { .. }) => even(pad.size, opening.size),
        (PadShape::Rect, PadShape::RoundRect { .. }) => None,
        (a, b) if a == b => even(pad.size, opening.size),
        _ => None,
    }
}

impl Converter<'_> {
    /// The copper of a shape. `None` if there is none.
    fn copper(&mut self, s: &Shape, hole: Pt, name: &str) -> Option<Copper> {
        let length = |v: i32| self.file.length(v.into()).abs();
        let mut size = pt(length(s.size[0]), length(s.size[1]));
        let offset = self.file.place(s.offset);
        let short = size.x.min(size.y).max(1);
        let part = |corner: i32| (f64::from(length(corner)) / f64::from(short)).min(0.5);
        let all =
            Corners { top_left: true, top_right: true, bottom_left: true, bottom_right: true };
        let polygon = |points: &[(f64, f64)]| {
            let at = |(x, y): &(f64, f64)| {
                pt((x * f64::from(size.x)).round() as Nm, (y * f64::from(size.y)).round() as Nm)
            };
            custom(vec![Chain::from_points(points.iter().map(at).collect())], hole)
        };
        let shape = match s.kind {
            0 => return None,
            2 => PadShape::Circle,
            3 => PadShape::Chamfered { radius: 0.0, chamfer: OCTAGON, corners: all },
            5 => {
                size.y = size.x;
                PadShape::Rect
            }
            6 => PadShape::Rect,
            0x0b | 0x0c => PadShape::Oval,
            0x1b => PadShape::RoundRect { radius: part(s.corner) },
            0x1c => PadShape::Chamfered { radius: 0.0, chamfer: part(s.corner), corners: all },
            0x16 | 0x17 => {
                let copper = custom(symbol(self.file, s.drawing), hole);
                return copper.map(|c| Copper { offset, ..c }).or_else(|| {
                    let text = "Pads whose shape is missing in the file";
                    self.report.item(Level::Lost, text, name);
                    None
                });
            }
            7 => {
                let own = polygon(&[(0.0, -0.5), (0.5, 0.0), (0.0, 0.5), (-0.5, 0.0)]);
                return own.map(|c| Copper { offset, ..c });
            }
            0x0f => {
                let own = [
                    (-0.5, 0.0),
                    (-0.25, -0.5),
                    (0.25, -0.5),
                    (0.5, 0.0),
                    (0.25, 0.5),
                    (-0.25, 0.5),
                ];
                return polygon(&own).map(|c| Copper { offset, ..c });
            }
            0x10 => {
                let own = [
                    (0.0, -0.5),
                    (0.5, -0.25),
                    (0.5, 0.25),
                    (0.0, 0.5),
                    (-0.5, 0.25),
                    (-0.5, -0.25),
                ];
                return polygon(&own).map(|c| Copper { offset, ..c });
            }
            0x12 => {
                let own = polygon(&[(0.0, -0.5), (0.5, 0.5), (-0.5, 0.5)]);
                return own.map(|c| Copper { offset, ..c });
            }
            0x0a => {
                let own = [
                    (0.0, -0.5),
                    (0.5, -1.0 / 6.0),
                    (1.0 / 3.0, 0.5),
                    (-1.0 / 3.0, 0.5),
                    (-0.5, -1.0 / 6.0),
                ];
                return polygon(&own).map(|c| Copper { offset, ..c });
            }
            _ => {
                let text = "Pads with a shape that is not known here became rectangles";
                self.report.item(Level::Changed, text, name);
                PadShape::Rect
            }
        };
        if size.x <= 0 {
            return None;
        }
        if size.y <= 0 || shape == PadShape::Circle {
            size.y = size.x;
        }
        Some(Copper { shape, size, offset })
    }

    fn hole(&self, s: &Padstack) -> Option<Hole> {
        let length = |v: i32| self.file.length(v.into()).abs();
        let size = if s.slot[1] > 0 {
            pt(length(s.slot[0]), length(s.slot[1]))
        } else {
            pt(length(s.drill), length(s.drill))
        };
        (size.x > 0 && size.y > 0).then_some(Hole { size, slot: size.x != size.y })
    }

    /// The pads that a padstack makes, as seen when its part is on the front: one with copper, and
    /// others for openings that have another shape.
    pub fn pad(&mut self, s: &Padstack, number: &str, at: &blocks::Pad, net: Net) -> Vec<Pad> {
        let name = self.file.string(s.name).to_owned();
        let turn = angle(at.angle);
        let hole = self.hole(s).filter(|_| s.layers.len() != 1);
        let drill = hole.map(|h| h.size).unwrap_or_default();
        // The hole can be off the middle, and a pad lies where its hole is.
        let off = if hole.is_some() { self.file.place(s.offset) } else { Pt::default() };
        let position = self.file.place(at.at) + off.rotated(turn);
        let moved = |c: Copper| Copper { offset: c.offset - off, ..c };
        let mut all: Vec<Option<Copper>> = Vec::new();
        for l in &s.layers {
            all.push(self.copper(&l[2], drill, &name).map(moved));
        }
        let round = PadShape::Circle;
        let bare = Copper {
            shape: if drill.x == drill.y { round } else { PadShape::Oval },
            size: drill,
            offset: Pt::default(),
        };
        let count = self.layers.copper_len();
        let start = usize::from(s.start);
        let on = |i: usize| {
            if s.layers.len() == count {
                self.layers.copper(i)
            } else {
                self.layers.copper(start + i)
            }
        };
        let mut present: Vec<(Layer, Copper)> =
            (0..).zip(&all).filter_map(|(i, c)| Some((on(i)?, c.clone()?))).collect();
        if hole.is_some() && !s.plated {
            // Copper that the drill takes away completely.
            let gone = |c: &Copper| c.size.x < drill.x && c.size.y < drill.y;
            present.iter_mut().filter(|(_, c)| gone(c)).for_each(|(_, c)| *c = bare.clone());
        }
        let Openings { mask, paste } = openings(self.file, s);
        let through = hole.is_some();
        let mut layers: LayerSet = if through {
            self.board.copper_set()
        } else {
            present.iter().map(|(l, _)| *l).collect()
        };
        let front = match present.first() {
            Some((_, c)) => c.clone(),
            None => bare.clone(),
        };
        let copper = if !through || s.layers.len() < 2 {
            Stack::Same(front.clone())
        } else {
            stack(self.board.copper_layers().map(|l| {
                let own = present.iter().find(|(p, _)| *p == l).map(|(_, c)| c.clone());
                (l, own.unwrap_or_else(|| bare.clone()))
            }))
        };
        let first = |l: Layer| match present.iter().find(|(p, _)| *p == l) {
            Some((_, c)) => c.clone(),
            None => front.clone(),
        };
        let mut out = Vec::new();
        let mut margins = [Vec::new(), Vec::new()];
        for (kind, (shapes, on)) in [(mask, MASKS), (paste, PASTES)].into_iter().enumerate() {
            for (side, (shape, layer)) in shapes.iter().zip(on).enumerate() {
                let outer = [Layer::F_CU, Layer::B_CU][side];
                let has_copper = layers.contains(outer) && (through || !present.is_empty());
                let Some(opening) = self.copper(shape, Pt::default(), &name).map(moved) else {
                    continue;
                };
                let grown = has_copper.then(|| growth(&first(outer), &opening)).flatten();
                match grown {
                    Some(g) if margins[kind].iter().all(|m: &Nm| (m - g).abs() <= 1_000) => {
                        margins[kind].push(g);
                        layers.insert(layer);
                    }
                    _ => out.push(Pad {
                        angle: turn,
                        copper: Stack::Same(opening),
                        ..Pad::smd("", position, Pt::default(), LayerSet::of(&[layer]))
                    }),
                }
            }
        }
        if s.array.0 > 1 || s.array.1 > 1 {
            let text = "Pads with several holes now have one";
            self.report.item(Level::Lost, text, name.as_str());
        }
        if !through && present.is_empty() {
            return out;
        }
        let kind = match hole {
            None => PadKind::Smd,
            Some(_) if s.plated => PadKind::ThroughHole,
            Some(_) => PadKind::Mechanical,
        };
        if kind == PadKind::Mechanical && net != 0 {
            let text = "Pads with a net whose hole has no copper";
            self.report.item(Level::Changed, text, name.as_str());
        }
        let [mask, paste] = margins.map(|m| m.first().copied());
        out.insert(
            0,
            Pad {
                kind,
                angle: turn,
                hole,
                net: if kind == PadKind::Mechanical { 0 } else { net },
                copper,
                mask_margin: mask,
                paste_margin: paste,
                unconnected: match kind {
                    PadKind::ThroughHole => self.unconnected(0),
                    _ => Unconnected::Keep,
                },
                ..Pad::smd(number, position, Pt::default(), layers)
            },
        );
        out
    }

    /// What laser vias need: a layer that was pressed on, and copper inside if one lies on
    /// another.
    pub fn laser_vias(&mut self) {
        let mut at: HashMap<Pt, Vec<usize>> = HashMap::new();
        for (i, v) in self.board.vias.iter().enumerate().filter(|(_, v)| v.micro) {
            at.entry(v.position).or_default().push(i);
        }
        let mut filled = 0;
        for i in at.into_values().filter(|all| all.len() > 1).flatten() {
            self.board.vias[i].filled = true;
            filled += 1;
        }
        if filled > 0 {
            let text = "Laser vias on top of each other are now marked as filled with copper, as they have to be";
            self.report.item(Level::Info, text, format!("{filled} of them"));
        }
        let gaps: HashSet<Layer> =
            self.board.vias.iter().filter(|v| v.micro).map(|v| v.top).collect();
        let mut above = None;
        for l in &mut self.board.stackup {
            match &l.kind {
                StackKind::Copper(layer) => above = Some(*layer),
                StackKind::Core if above.is_some_and(|a| gaps.contains(&a)) => {
                    l.kind = StackKind::Prepreg;
                }
                _ => {}
            }
        }
    }

    fn unconnected(&self, at: usize) -> Unconnected {
        if self.layers.leaves_out_pads()[at] { Unconnected::KeepEnds } else { Unconnected::Keep }
    }

    /// A via. `None` if its padstack is missing or has no hole.
    pub fn via(&mut self, v: &blocks::Via, net: Net) -> Option<Via> {
        let Some(Block::Stack(s)) = self.file.get(v.stack) else { return None };
        let name = self.file.string(s.name).to_owned();
        let hole = self.hole(s)?;
        let count = self.layers.copper_len();
        let start = if s.layers.len() == count { 0 } else { usize::from(s.start) };
        let end = start + s.layers.len().max(1) - 1;
        let (top, bottom) = match (self.layers.copper(start), self.layers.copper(end)) {
            (Some(a), Some(b)) if s.layers.len() > 1 => (a, b),
            _ => (Layer::F_CU, Layer::B_CU),
        };
        let drill = hole.size.x.min(hole.size.y);
        let mut sizes = Vec::new();
        for (i, l) in s.layers.iter().enumerate() {
            let Some(c) = self.copper(&l[2], Pt::default(), &name) else { continue };
            let size = match c.shape {
                PadShape::Custom { .. } => self.file.length(l[2].size[0].min(l[2].size[1]).into()),
                _ => c.size.x.min(c.size.y),
            };
            if c.shape != PadShape::Circle {
                let text = "Vias that are not round now are";
                self.report.item(Level::Changed, text, name.as_str());
            }
            if let Some(layer) = self.layers.copper(start + i) {
                sizes.push((layer, size));
            }
        }
        let size = sizes.first().map_or(drill * 2, |s| s.1).max(drill);
        sizes.retain(|s| s.1 != size);
        // Holes this small between neighbours are made with a laser.
        let micro = end == start + 1 && count > 2 && drill <= LASER;
        let Openings { mask, .. } = openings(self.file, s);
        let covered = |side: usize| {
            Some(mask[side].kind == 0 || self.layers.via_openings[side] == Some(false))
        };
        Some(Via {
            position: self.file.place(v.at),
            hole: drill,
            size,
            sizes,
            top,
            bottom,
            micro,
            net,
            locked: false,
            tented: (covered(0), covered(1)),
            filled: false,
            capped: false,
            unconnected: self.unconnected(1),
            group: None,
        })
    }
}

/// The copper of a pad that has some on all layers.
fn stack(all: impl Iterator<Item = (Layer, Copper)>) -> Stack {
    let all: Vec<(Layer, Copper)> = all.collect();
    let same = |part: &[(Layer, Copper)]| part.windows(2).all(|w| w[0].1 == w[1].1);
    match &all[..] {
        [(_, one), ..] if same(&all) => Stack::Same(one.clone()),
        [(_, front), inner @ .., (_, back)] if !inner.is_empty() && same(inner) => {
            let [front, inner, back] = [front, &inner[0].1, back].map(Copper::clone);
            Stack::FrontInnerBack { front, inner, back }
        }
        [(_, front), (_, back)] => {
            let [front, back] = [front, back].map(Copper::clone);
            Stack::FrontInnerBack { inner: front.clone(), front, back }
        }
        _ => Stack::Custom(all),
    }
}

/// A pad with copper that lies on the board without a part.
pub fn lone(pad: Pad, count: usize) -> Footprint {
    let back = pad.layers.contains(Layer::B_CU) && !pad.layers.contains(Layer::F_CU);
    let field =
        |name: &str, text: String| Field { name: name.to_owned(), text: Text::hidden(text, back) };
    let position = pad.position;
    let turn = pad.angle;
    Footprint {
        key: format!("pad {count}"),
        name: "Pad".to_owned(),
        position,
        angle: Angle::ZERO,
        back,
        fields: vec![field("Reference", format!("PAD{count}")), field("Value", "Pad".to_owned())],
        pads: vec![Pad { position: Pt::default(), angle: turn, ..pad }],
        board_only: true,
        not_in_bom: true,
        not_in_positions: true,
        ..Footprint::default()
    }
}
