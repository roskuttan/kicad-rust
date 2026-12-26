//! All the copper of one net: a mesh for each layer, joined by vias and by the pads of parts.

use crate::mesh::{Mesh, NONE, outline};
use crate::solve::{Solver, Web};
use ecad_board::{Board, Layer, NetId};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_poly::{Fit, PolySet, Segment, edges};
use ecad_roles::PadRef;
use ecad_rules::Item;
use ecad_shape::item::{Outlines, pad_copper};
use ecad_shape::{Shape, Tree};
use ecad_signal::current::{Bar, Barrel, PLATING};
use ecad_signal::{Known, Stack};
use rayon::prelude::*;
use std::collections::HashMap;

/// How far a curve may be off.
const ERROR: Nm = 5000;
/// The usual side of the smallest squares, and the smallest ever used.
const STEP: Nm = 100_000;
const FINEST: Nm = 40_000;
/// The least number of squares across a track.
const ACROSS: f64 = 2.5;
/// Each step along an edge takes about so many squares.
const PER_EDGE: f64 = 4.0;
/// A net gets larger squares rather than more than this.
const MOST: f64 = 600_000.0;
/// The most of the smallest squares that fit into the box around the copper of a layer.
const MOST_IN_BOX: f64 = 25e6;

/// The part of all currents that may be left over. Drops are right to a much smaller part than what is
/// known about copper.
const GOOD: f64 = 1e-6;

/// Inner copper of boards that say nothing about it. Many makers use half of the outer thickness if
/// nothing else is ordered.
const INNER: f64 = 0.0175;

/// What all nets of a board have in common.
pub struct Picture<'a> {
    pub board: &'a Board,
    pub stack: Stack,
    outlines: Outlines<'a>,
}

/// The copper of a net on one layer.
#[derive(Debug)]
pub struct Sheet {
    pub layer: Layer,
    pub mesh: Mesh,
    /// The resistance of a square of any size.
    pub ohms: f64,
    /// The node of each square. Squares under the same contact share one.
    pub nodes: Vec<u32>,
}

/// A via between two layers that follow each other.
#[derive(Clone, Copy, Debug)]
pub struct Hole {
    pub at: Pt,
    pub barrel: Barrel,
    pub from: Layer,
    pub to: Layer,
    ohms: f64,
    pub(crate) nodes: (u32, u32),
}

/// The copper of a net, ready for any currents.
pub struct Net {
    pub net: NetId,
    pub sheets: Vec<Sheet>,
    pub holes: Vec<Hole>,
    pub pads: HashMap<PadRef, u32>,
    /// Which nodes hang together.
    part: Vec<u32>,
    solver: Solver,
}

/// What some currents do in the copper of a net.
#[derive(Clone, Debug)]
pub struct Flow {
    /// Of each node, compared with the pad that everything comes from.
    pub volts: Vec<f64>,
    /// Pads that should get a current, but have no copper to the pad where it comes from.
    pub apart: Vec<PadRef>,
}

/// The copper of a net on one layer, before it is said what it does to currents.
pub(crate) struct Layered {
    pub layer: Layer,
    pub mesh: Mesh,
    pub links: Vec<(u32, u32, f64)>,
    /// The node of each square, and after those of each contact.
    pub nodes: Vec<u32>,
}

/// The copper of a net, before it is said what it does to currents.
pub(crate) struct Joints {
    pub count: u32,
    pub layers: Vec<Layered>,
    /// Without their resistance.
    pub holes: Vec<Hole>,
    pub pads: HashMap<PadRef, u32>,
}

/// How fine the squares are.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Fine {
    /// As fine as tracks need it.
    Tracks,
    /// The smallest ones have this side.
    Side(Nm),
}

/// Groups that grow together.
struct Groups(Vec<u32>);

impl Groups {
    pub fn new(count: usize) -> Groups {
        Groups((0..count as u32).collect())
    }

    pub fn of(&mut self, i: u32) -> u32 {
        let mut root = i;
        while self.0[root as usize] != root {
            root = self.0[root as usize];
        }
        let mut at = i;
        while self.0[at as usize] != root {
            at = std::mem::replace(&mut self.0[at as usize], root);
        }
        root
    }

    pub fn join(&mut self, a: u32, b: u32) {
        let (a, b) = (self.of(a), self.of(b));
        self.0[a.max(b) as usize] = a.min(b);
    }
}

/// Something at the same voltage all over that touches a layer.
struct Contact {
    layer: usize,
    joint: u32,
    shape: Shape,
}

/// Places along the edge of a shape, so that squares are small where currents crowd.
fn rim(shape: &Shape, apart: f64) -> Vec<Pt> {
    let Rect { min, max } = shape.bounds();
    let corners = [min, pt(max.x, min.y), max, pt(min.x, max.y)];
    let mut out = Vec::new();
    for side in edges(&corners) {
        let (dx, dy) = (f64::from(side.b.x - side.a.x), f64::from(side.b.y - side.a.y));
        let count = (dx.hypot(dy) / apart).ceil().max(1.0) as i32;
        out.extend((0..count).map(|i| {
            let t = f64::from(i) / f64::from(count);
            pt(side.a.x + (dx * t) as Nm, side.a.y + (dy * t) as Nm)
        }));
    }
    out
}

impl<'a> Picture<'a> {
    pub fn new(board: &'a Board) -> Picture<'a> {
        let mut stack = Stack::of(board);
        if stack.known == Known::Assumed {
            let last = stack.copper.len().saturating_sub(1);
            let inner = stack.copper.iter_mut().enumerate().filter(|c| c.0 != 0 && c.0 != last);
            inner.for_each(|c| c.1.thickness = INNER);
        }
        Picture { board, stack, outlines: Outlines::without_rules(board, ERROR) }
    }

    /// Whether the net has areas on a board where none was ever filled, so that copper is missing.
    pub fn is_unfilled(&self, net: NetId) -> bool {
        let mut zones = self.board.zones.iter().filter(|z| z.net == net && z.keepout.is_none());
        zones.any(|z| z.layers.iter().any(Layer::is_copper))
            && self.board.zones.iter().all(|z| z.fills.is_empty())
    }

    /// The copper of a net on a layer, and how wide its narrowest track is.
    pub(crate) fn copper(&self, items: &[Item<'a>], layer: Layer) -> (PolySet, Nm) {
        let mut out = PolySet::new();
        let mut narrowest = Nm::MAX;
        for &item in items.iter().filter(|i| i.layers(self.board).contains(layer)) {
            if matches!(item, Item::Pad(..) | Item::Via(_))
                && !self.outlines.has_copper(item, layer)
            {
                continue;
            }
            if let Item::Track(t) = item {
                narrowest = narrowest.min(t.width);
            }
            out.append(self.outlines.polygons(item, layer, 0, Fit::Inside));
        }
        out.simplify();
        (out, narrowest)
    }

    /// How near the copper of some nets comes to that of all others on the same layer, and where. `None`
    /// if they share no layer.
    pub fn gap(&self, nets: &[NetId]) -> Option<(Nm, Layer, Pt)> {
        let all: Vec<Item<'a>> = Item::all(self.board).collect();
        let is_own = |i: &Item| i.net().is_some_and(|n| nets.contains(&n));
        let (own, others): (Vec<Item>, Vec<Item>) = all.into_iter().partition(is_own);
        let of = |layer: Layer| {
            let sides = |items: &[Item<'a>]| -> Vec<Segment> {
                self.copper(items, layer).0.rings().flat_map(|r| edges(r)).collect()
            };
            let (own, others) = (sides(&own), sides(&others));
            let nearest = |a: &Segment| others.iter().map(|b| a.distance_sq(b)).min();
            let best = own.par_iter().filter_map(|a| Some((nearest(a)?, a.a))).min_by_key(|b| b.0)?;
            Some((((best.0 as f64).sqrt()) as Nm, layer, best.1))
        };
        self.stack.copper.iter().filter_map(|c| of(c.layer)).min_by_key(|g| g.0)
    }

    /// The copper of a net at a temperature. `None` if there is none.
    pub fn net(&self, net: NetId, celsius: f64) -> Option<Net> {
        let Joints { count, layers, mut holes, pads } = self.joints(net, Fine::Tracks)?;
        let mut links: Vec<(u32, u32, f64)> = Vec::new();
        let mut sheets = Vec::new();
        for Layered { layer, mesh, links: own, mut nodes } in layers {
            let bar = Bar { width: 1.0, thickness: self.stack.thickness(layer), is_inner: false };
            let ohms = bar.ohms_per_mm(celsius);
            let node = |n: u32| nodes[n as usize];
            links.extend(own.iter().map(|&(a, b, value)| (node(a), node(b), value / ohms)));
            nodes.truncate(mesh.squares.len());
            sheets.push(Sheet { layer, mesh, ohms, nodes });
        }
        for h in &mut holes {
            h.ohms = h.barrel.ohms(celsius);
            links.push((h.nodes.0, h.nodes.1, 1.0 / h.ohms));
        }
        let (part, ground) = held(count, &links);
        let solver = Solver::new(Web::new(count as usize, &links, ground));
        Some(Net { net, sheets, holes, pads, part, solver })
    }

    /// The copper of a net with everything that hangs together in it. `None` if there is none.
    pub(crate) fn joints(&self, net: NetId, fine: Fine) -> Option<Joints> {
        let board = self.board;
        let items: Vec<Item<'a>> = Item::all(board).filter(|i| i.net() == Some(net)).collect();
        let layers: Vec<Layer> = self.stack.copper.iter().map(|c| c.layer).collect();
        let copper: Vec<(PolySet, Nm)> =
            layers.par_iter().map(|&layer| self.copper(&items, layer)).collect();

        let mut contacts: Vec<Contact> = Vec::new();
        let mut pads: Vec<(PadRef, u32)> = Vec::new();
        let mut joints = 0_u32;
        let mut holes = Vec::new();
        for (part, f) in board.footprints.iter().enumerate() {
            for (pad, p) in f.pads.iter().enumerate().filter(|(_, p)| p.net == net) {
                let item = Item::Pad(f, p);
                let on = layers.iter().enumerate();
                let mut on = on.filter(|&(_, &l)| self.outlines.has_copper(item, l)).peekable();
                if on.peek().is_none() {
                    continue;
                }
                for (layer, &l) in on {
                    let shape = Shape::Group(pad_copper(p, p.stack.on(l), ERROR));
                    contacts.push(Contact { layer, joint: joints, shape });
                }
                pads.push((PadRef { part: part as u32, pad: pad as u32 }, joints));
                joints += 1;
            }
        }
        for v in board.vias.iter().filter(|v| v.net == net) {
            let hole = (f64::from(v.drill) / f64::from(MM)).max(0.05 + 2.0 * PLATING);
            let shape = Shape::Circle { center: v.position, radius: (v.drill / 2).max(FINEST) };
            let on = v.layers();
            let mut last: Option<Layer> = None;
            for (layer, &l) in layers.iter().enumerate().filter(|(_, l)| on.contains(**l)) {
                contacts.push(Contact { layer, joint: joints, shape: shape.clone() });
                if let Some(above) = last {
                    let barrel = Barrel {
                        hole: hole - 2.0 * PLATING,
                        plating: PLATING,
                        // The copper of a layer belongs to both barrels that it joins.
                        length: self.stack.distance(above, l).unwrap_or(0.2)
                            + (self.stack.thickness(above) + self.stack.thickness(l)) / 2.0,
                    };
                    holes.push(Hole {
                        at: v.position,
                        barrel,
                        from: above,
                        to: l,
                        ohms: 0.0,
                        nodes: (joints - 1, joints),
                    });
                }
                last = Some(l);
                joints += 1;
            }
        }
        if joints == 0 && copper.iter().all(|c| c.0.is_empty()) {
            return None;
        }

        // How fine each layer has to be, and what can be paid for.
        let mut steps: Vec<f64> = copper
            .iter()
            .map(|(copper, narrowest)| {
                let bounds = copper.bounds();
                let box_size = |a: Nm, b: Nm| (f64::from(b) - f64::from(a)).max(0.0);
                let area =
                    box_size(bounds.min.x, bounds.max.x) * box_size(bounds.min.y, bounds.max.y);
                let side = match fine {
                    Fine::Side(side) => f64::from(side),
                    Fine::Tracks => {
                        (f64::from(*narrowest) / ACROSS).clamp(f64::from(FINEST), f64::from(STEP))
                    }
                };
                side.max((area / MOST_IN_BOX).sqrt())
            })
            .collect();
        let mut edges: Vec<f64> = copper.iter().map(|c| outline(&c.0)).collect();
        // Squares are small on both sides of the rim of a contact.
        for c in &contacts {
            let Rect { min, max } = c.shape.bounds();
            edges[c.layer] +=
                4.0 * (f64::from(max.x - min.x) + f64::from(max.y - min.y)) / f64::from(MM);
        }
        let count: f64 =
            edges.iter().zip(&steps).map(|(e, step)| PER_EDGE * e * f64::from(MM) / step).sum();
        steps.iter_mut().for_each(|s| *s *= (count / MOST).max(1.0));

        // Contacts that touch each other are one.
        let mut groups = Groups::new(joints as usize);
        let mut on_layer: Vec<Vec<usize>> = vec![Vec::new(); layers.len()];
        contacts.iter().enumerate().for_each(|(i, c)| on_layer[c.layer].push(i));
        for own in &on_layer {
            let boxes: Vec<Rect> = own.iter().map(|&i| contacts[i].shape.bounds()).collect();
            let tree = Tree::new(&boxes);
            for (i, bounds) in boxes.iter().enumerate() {
                let one = &contacts[own[i]];
                tree.visit(bounds, |j| {
                    let other = &contacts[own[j]];
                    if j < i && one.shape.touches(&other.shape, 0) {
                        groups.join(one.joint, other.joint);
                    }
                    true
                });
            }
        }

        let bodies: Vec<(usize, Vec<(u32, Shape)>)> = on_layer
            .iter()
            .enumerate()
            .filter(|(layer, _)| !copper[*layer].0.is_empty())
            .map(|(layer, own)| {
                let mut by_joint: Vec<(u32, Vec<Shape>)> = Vec::new();
                let mut place: HashMap<u32, usize> = HashMap::new();
                for &i in own {
                    let joint = groups.of(contacts[i].joint);
                    let place = *place.entry(joint).or_insert_with(|| {
                        by_joint.push((joint, Vec::new()));
                        by_joint.len() - 1
                    });
                    by_joint[place].1.push(contacts[i].shape.clone());
                }
                (layer, by_joint.into_iter().map(|(j, s)| (j, Shape::Group(s))).collect())
            })
            .collect();
        let meshes: Vec<_> = bodies
            .into_par_iter()
            .map(|(layer, bodies)| {
                let step = steps[layer];
                let marks: Vec<Pt> =
                    bodies.iter().flat_map(|(_, shape)| rim(shape, 2.0 * step)).collect();
                let mesh = Mesh::new(&copper[layer].0, step as Nm, &marks);
                let (numbers, shapes): (Vec<u32>, Vec<Shape>) = bodies.into_iter().unzip();
                let joined = mesh.with_contacts(&shapes);
                (layers[layer], mesh, numbers, joined)
            })
            .collect();

        let mut count = joints;
        let mut out = Vec::new();
        for (layer, mesh, numbers, joined) in meshes {
            let mut nodes: Vec<u32> = joined
                .under
                .iter()
                .map(|&contact| {
                    if contact != NONE {
                        return numbers[contact as usize];
                    }
                    count += 1;
                    count - 1
                })
                .collect();
            nodes.extend(numbers);
            out.push(Layered { layer, mesh, links: joined.links, nodes });
        }
        for h in &mut holes {
            h.nodes = (groups.of(h.nodes.0), groups.of(h.nodes.1));
        }
        let pads = pads.into_iter().map(|(pad, joint)| (pad, groups.of(joint))).collect();
        Some(Joints { count, layers: out, holes, pads })
    }
}

/// Which nodes hang together, and the way to ground of each node: each piece of copper is held at
/// one place, through which nothing flows in the end.
fn held(count: u32, links: &[(u32, u32, f64)]) -> (Vec<u32>, Vec<f64>) {
    let mut pieces = Groups::new(count as usize);
    let mut all = vec![0.0; count as usize];
    for &(a, b, value) in links.iter().filter(|l| l.0 != l.1) {
        pieces.join(a, b);
        all[a as usize] += value;
        all[b as usize] += value;
    }
    let part: Vec<u32> = (0..count).map(|i| pieces.of(i)).collect();
    let ground = (0..count as usize)
        .map(|i| match (part[i] as usize == i, all[i] > 0.0) {
            (true, true) => all[i],
            (true, false) => 1.0,
            _ => 0.0,
        })
        .collect();
    (part, ground)
}

impl Net {
    /// The number of voltages that are solved for.
    pub fn size(&self) -> usize {
        self.part.len()
    }

    /// Whether copper joins two pads.
    pub fn is_joined(&self, a: PadRef, b: PadRef) -> bool {
        let part = |r: PadRef| self.pads.get(&r).map(|&n| self.part[n as usize]);
        part(a).is_some() && part(a) == part(b)
    }

    /// Currents that pads take out of the copper. All of it comes in at `from`. `before` is a flow
    /// that is nearly the same, if there is one.
    pub fn flow(&self, takes: &[(PadRef, f64)], from: PadRef, before: Option<Flow>) -> Flow {
        let mut amps = vec![0.0; self.size()];
        let mut apart = Vec::new();
        let Some(&source) = self.pads.get(&from) else {
            return Flow { volts: amps, apart: takes.iter().map(|t| t.0).collect() };
        };
        for &(pad, taken) in takes.iter().filter(|t| t.0 != from) {
            match self.pads.get(&pad) {
                Some(&node) if self.is_joined(pad, from) => {
                    amps[node as usize] -= taken;
                    amps[source as usize] += taken;
                }
                _ if taken != 0.0 => apart.push(pad),
                _ => {}
            }
        }
        let mut volts = match before {
            Some(mut before) => {
                // Each piece is at zero where it is held.
                let held: Vec<f64> = self.part.iter().map(|&p| before.volts[p as usize]).collect();
                before.volts.iter_mut().zip(held).for_each(|(v, held)| *v -= held);
                self.solver.solve_until(before.volts, &amps, GOOD)
            }
            None => self.solver.solve_until(vec![0.0; amps.len()], &amps, GOOD),
        };
        let at_source = volts[source as usize];
        volts.iter_mut().for_each(|v| *v -= at_source);
        Flow { volts, apart }
    }

    /// The current down through a via, in amperes.
    pub fn through(&self, hole: &Hole, flow: &Flow) -> f64 {
        let (from, to) = hole.nodes;
        (flow.volts[from as usize] - flow.volts[to as usize]) / hole.ohms
    }

    /// The voltage lost on the way down through a via.
    pub fn over(&self, hole: &Hole, flow: &Flow) -> f64 {
        self.through(hole, flow) * hole.ohms
    }

    /// The voltage on a layer. `None` where there is no copper.
    pub fn at(&self, p: Pt, layer: Layer, flow: &Flow) -> Option<f64> {
        let sheet = self.sheets.iter().find(|s| s.layer == layer)?;
        Some(flow.volts[sheet.nodes[sheet.mesh.at(p)? as usize] as usize])
    }

    /// Where the copper turns how many watts into heat, gathered in squares of a fifth of a
    /// millimetre. What a via turns into heat is shared by the two layers.
    pub fn warms(&self, flow: &Flow) -> Vec<(Layer, Pt, f64)> {
        const SIDE: Nm = 200_000;
        let on_sheet = |sheet: &Sheet| {
            let mut found: HashMap<(Nm, Nm), f64> = HashMap::new();
            let volts = |n: u32| flow.volts[sheet.nodes[n as usize] as usize];
            for &(a, b, value) in &sheet.mesh.links {
                let over = volts(a) - volts(b);
                let watts = value / sheet.ohms * over * over / 2.0;
                for n in [a, b].into_iter().filter(|_| watts > 0.0) {
                    let at = sheet.mesh.center(n);
                    *found.entry((at.x.div_euclid(SIDE), at.y.div_euclid(SIDE))).or_default() +=
                        watts;
                }
            }
            let middle = |n: Nm| n * SIDE + SIDE / 2;
            let mut found: Vec<_> = found.into_iter().collect();
            found.sort_by_key(|f| f.0);
            let place = |((x, y), watts)| (sheet.layer, pt(middle(x), middle(y)), watts);
            found.into_iter().map(place).collect::<Vec<_>>()
        };
        let mut out: Vec<(Layer, Pt, f64)> = self.sheets.par_iter().flat_map(on_sheet).collect();
        for h in &self.holes {
            let half = self.over(h, flow) * self.through(h, flow) / 2.0;
            out.extend([h.from, h.to].map(|layer| (layer, h.at, half)));
        }
        out
    }

    /// All that the copper turns into heat, in watts.
    pub fn watts(&self, takes: &[(PadRef, f64)], flow: &Flow) -> f64 {
        let at = |r: &PadRef| self.pads.get(r).map_or(0.0, |&n| flow.volts[n as usize]);
        takes.iter().filter(|t| !flow.apart.contains(&t.0)).map(|(r, amps)| -at(r) * amps).sum()
    }
}

impl Sheet {
    /// What flows in each square, across and down, in amperes for each millimetre of width.
    pub fn currents(&self, flow: &Flow) -> Vec<[f64; 2]> {
        let step = self.mesh.step();
        let mut sum = vec![[0.0; 2]; self.nodes.len()];
        let mut open = vec![[0.0; 2]; self.nodes.len()];
        let volts = |n: u32| flow.volts[self.nodes[n as usize] as usize];
        for &(a, b, value) in self.mesh.links.iter().filter(|l| l.2 > 0.0) {
            let (one, other) = (self.mesh.squares[a as usize], self.mesh.squares[b as usize]);
            let middle = |at: u32, side: u32| f64::from(2 * at + side) / 2.0;
            let dx = middle(other.x, other.side) - middle(one.x, one.side);
            let dy = middle(other.y, other.side) - middle(one.y, one.side);
            let way = usize::from(dx.abs() < dy.abs());
            let ahead = [dx, dy][way];
            let amps = (volts(a) - volts(b)) * value / self.ohms * ahead.signum();
            for n in [a, b] {
                sum[n as usize][way] += amps;
                open[n as usize][way] += value * ahead.abs() * step;
            }
        }
        for (sum, open) in sum.iter_mut().zip(open) {
            for way in 0..2 {
                sum[way] /= open[way].max(1e-9);
            }
        }
        sum
    }

    /// The current across a line, from its left to its right for someone who walks from `a` to `b`
    /// on a board seen from the front. `currents` are those of [`Sheet::currents`].
    pub fn across(&self, a: Pt, b: Pt, currents: &[[f64; 2]]) -> f64 {
        const PLACES: i32 = 32;
        let (dx, dy) = (f64::from(b.x) - f64::from(a.x), f64::from(b.y) - f64::from(a.y));
        let at = |i: i32| {
            let t = (f64::from(i) + 0.5) / f64::from(PLACES);
            pt((f64::from(a.x) + dx * t) as Nm, (f64::from(a.y) + dy * t) as Nm)
        };
        let part = f64::from(PLACES) * f64::from(MM);
        let found = (0..PLACES).filter_map(|i| self.mesh.at(at(i))).map(|n| currents[n as usize]);
        found.map(|[x, y]| (y * dx - x * dy) / part).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_smallest_gap() {
        let track = |net: u32, y: f64| {
            format!(r#"(segment (start 0 {y}) (end 10 {y}) (width 1) (layer "F.Cu") (net {net}))"#)
        };
        let board = Board::parse(format!(
            r#"(kicad_pcb (version 20240108) (generator "test") (layers (0 "F.Cu" signal) (31 "B.Cu" signal))
            (net 0 "") (net 1 "L") (net 2 "N") (net 3 "GND") {} {} {})"#,
            track(1, 0.0),
            track(2, 3.0),
            track(3, 7.0)
        ))
        .unwrap();
        let net = |name: &str| NetId(board.nets.iter().position(|n| &**n == name).unwrap() as u32);
        let gap = |nets: &[NetId]| Picture::new(&board).gap(nets).unwrap().0;
        assert!((gap(&[net("L")]) - 2 * MM).abs() < 100);
        assert!((gap(&[net("L"), net("N")]) - 3 * MM).abs() < 100);
    }
}
