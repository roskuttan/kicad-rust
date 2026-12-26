//! What coil the copper of a supply is, from every part on it to every other, with the way back
//! through ground.
//!
//! Fast currents flow back through the plane right below the copper that they come through. The
//! magnetic field between the two makes each square of copper a small coil, the larger the further
//! away the plane is. So currents spread over the squares by the same rules as steady ones do, only
//! with coils in place of resistances, and the same solver finds out how.

use crate::mesh::Mesh;
use crate::net::{Fine, Joints, Layered, Picture, held};
use crate::solve::{Solver, Web};
use ecad_board::{Layer, NetId};
use ecad_geom::{MM, Nm, Pt, pt};
use ecad_roles::PadRef;
use ecad_rules::Item;
use ecad_signal::current::{Bar, Barrel, loop_over_plane};
use rayon::prelude::*;

/// The side of the smallest squares. Coils don't have to be known as well as resistances.
const SIDE: Nm = 250_000;
/// Copper that is this wide, in millimetres, can be the way back for what is above it.
const PLANE: f64 = 3.0;
/// The most that matters of how wide some copper is, in millimetres.
const WIDEST: f64 = 12.0;
/// The part of a current that may be left over.
const GOOD: f64 = 1e-5;
/// Where no ground is above or below, it is about so far away, in millimetres.
const FAR: f64 = 3.0;
/// The way back to vias further away than this, in millimetres, is no better than what is near.
const REACH: f64 = 4.0;
/// How wide the copper between a pad and its via to ground usually is, in millimetres.
const STUB: f64 = 0.5;

/// All ground of a board, as the way back for fast currents.
pub struct Grounds {
    /// Of each copper layer: the squares, and whether they are part of a plane.
    layers: Vec<Option<(Mesh, Vec<bool>)>>,
    /// How far each layer is from the first one, in millimetres.
    depths: Vec<f64>,
    names: Vec<Layer>,
    /// Vias, and pads with holes: the place, the first and last layer, and the size of the hole.
    holes: Vec<(Pt, usize, usize, f64)>,
}

/// The coils between the places of one net.
#[derive(Clone, PartialEq, Debug)]
pub struct Loops {
    /// How many places there are.
    pub count: usize,
    /// How a voltage at place `i` makes the current into place `j` grow: `count` rows, in amperes for
    /// each volt and second. Every row adds up to nothing.
    pub growth: Vec<f64>,
    /// The resistance of this copper compared with how much coil it is, in ohms per henry.
    pub ratio: f64,
}

/// In millimetres.
fn apart(a: Pt, b: Pt) -> f64 {
    (f64::from(a.x) - f64::from(b.x)).hypot(f64::from(a.y) - f64::from(b.y)) / f64::from(MM)
}

impl Grounds {
    /// How far the next plane is above and below a place on a layer, in millimetres.
    fn heights(&self, layer: usize, at: Pt) -> [Option<f64>; 2] {
        let is_plane = |&l: &usize| {
            let Some((mesh, planes)) = &self.layers[l] else { return false };
            mesh.at(at).is_some_and(|n| planes[n as usize])
        };
        let far = |l: usize| (self.depths[l] - self.depths[layer]).abs().max(0.02);
        [
            (0..layer).rev().find(is_plane).map(far),
            (layer + 1..self.depths.len()).find(is_plane).map(far),
        ]
    }

    fn has_plane(&self) -> bool {
        self.layers.iter().flatten().any(|l| l.1.iter().any(|p| *p))
    }

    /// The coil of a square of copper that is so wide, in nanohenries.
    fn square(&self, layer: usize, at: Pt, width: f64) -> f64 {
        let one = |h: f64| loop_over_plane(width, h) * width;
        match self.heights(layer, at) {
            [Some(a), Some(b)] => 1.0 / (1.0 / one(a) + 1.0 / one(b)),
            [Some(h), None] | [None, Some(h)] => one(h),
            [None, None] => one(FAR),
        }
    }

    /// The coil of a hole of a supply, with its way back through the next hole of ground, in
    /// nanohenries.
    fn hole(&self, at: Pt, barrel: Barrel) -> f64 {
        let next = self.holes.iter().map(|h| apart(h.0, at)).fold(REACH, f64::min);
        barrel.loop_inductance(next) / 2.0
    }

    /// The coil from a pad to the planes of ground, in nanohenries.
    fn pad(&self, at: Pt, layer: Layer) -> f64 {
        let Some(from) = self.names.iter().position(|&l| l == layer) else { return 1.0 };
        let [above, below] = self.heights(from, at);
        let Some(height) = above.into_iter().chain(below).reduce(f64::min) else {
            return loop_over_plane(STUB, FAR) * REACH;
        };
        let mut near: Vec<(f64, f64)> = self
            .holes
            .iter()
            .filter(|h| (h.1..=h.2).contains(&from))
            .map(|h| (apart(h.0, at), h.3))
            .filter(|h| h.0 < REACH)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let one = |&(far, hole): &(f64, f64)| {
            let barrel = Barrel { hole, plating: 0.0, length: height };
            // Holes that go by the way there are no longer apart than the pads of a small part.
            loop_over_plane(STUB, height) * far + barrel.loop_inductance(far.max(1.0)) / 2.0
        };
        // Currents share the ways, but those beside each other hinder one another.
        let shared: f64 = near.iter().take(3).map(|h| 1.0 / one(h)).sum();
        if shared > 0.0 { 1.0 / shared } else { loop_over_plane(STUB, height) * REACH }
    }
}

impl Picture<'_> {
    /// All ground of the board. `nets` are those that count as such.
    pub fn grounds(&self, nets: &[NetId]) -> Grounds {
        let board = self.board;
        let is_ground = |i: &Item| i.net().is_some_and(|n| nets.contains(&n));
        let items: Vec<Item> = Item::all(board).filter(is_ground).collect();
        let names: Vec<Layer> = self.stack.copper.iter().map(|c| c.layer).collect();
        let layers = names
            .par_iter()
            .map(|&layer| {
                let (copper, _) = self.copper(&items, layer);
                (!copper.is_empty()).then(|| {
                    let mesh = Mesh::new(&copper, SIDE, &[]);
                    let widths = mesh.widths(WIDEST);
                    let planes = widths.iter().map(|&w| f64::from(w) >= PLANE).collect();
                    (mesh, planes)
                })
            })
            .collect();
        let depth = |&l: &Layer| self.stack.distance(names[0], l).unwrap_or(0.0);
        let depths = names.iter().map(depth).collect();
        let place = |l: Layer| names.iter().position(|&n| n == l);
        let mm = |n: Nm| f64::from(n) / f64::from(MM);
        let mut holes = Vec::new();
        for item in &items {
            match item {
                Item::Via(v) => {
                    let on: Vec<usize> = v.layers().iter().filter_map(|l| place(l)).collect();
                    if let (Some(&a), Some(&b)) = (on.iter().min(), on.iter().max()) {
                        holes.push((v.position, a, b, mm(v.drill).max(0.1)));
                    }
                }
                Item::Pad(_, p) if p.drill.is_some() => {
                    let last = names.len().saturating_sub(1);
                    holes.push((p.position, 0, last, 0.8));
                }
                _ => {}
            }
        }
        Grounds { layers, depths, names, holes }
    }

    /// The coils between places on a net. Each place is given by its pads on the net, which share
    /// the current, and the pads where it goes back to ground. Places that no copper reaches have
    /// nothing in their rows.
    pub fn loops(
        &self,
        grounds: &Grounds,
        net: NetId,
        places: &[(Vec<PadRef>, Vec<PadRef>)],
    ) -> Option<Loops> {
        let Joints { count, layers, holes, pads } = self.joints(net, Fine::Side(SIDE))?;
        let mut links: Vec<(u32, u32, f64)> = Vec::new();
        // The resistances and coils of all squares, for how they compare.
        let mut all = (0.0, 0.0);
        for Layered { layer, mesh, links: own, nodes } in &layers {
            let index = grounds.names.iter().position(|l| l == layer)?;
            let bar = Bar { width: 1.0, thickness: self.stack.thickness(*layer), is_inner: false };
            let ohms = bar.ohms_per_mm(40.0);
            let widths = self.widths(net, *layer, mesh);
            let count = mesh.squares.len() as u32;
            let squares: Vec<f64> = (0..count)
                .into_par_iter()
                .map(|n| grounds.square(index, mesh.center(n), f64::from(widths[n as usize])))
                .collect();
            let coil = |n: u32| squares.get(n as usize).copied();
            for &(a, b, value) in own {
                let henries = match (coil(a), coil(b)) {
                    (Some(a), Some(b)) => (a + b) / 2.0,
                    (Some(one), None) | (None, Some(one)) => one,
                    (None, None) => 0.3,
                } * 1e-9;
                links.push((nodes[a as usize], nodes[b as usize], value / henries));
                all.0 += value * ohms;
                all.1 += value * henries;
            }
        }
        for h in &holes {
            let henries = grounds.hole(h.at, h.barrel).max(0.01) * 1e-9;
            links.push((h.nodes.0, h.nodes.1, 1.0 / henries));
        }
        let (part, ground) = held(count, &links);
        let solver = Solver::new(Web::new(count as usize, &links, ground));

        // The nodes of each place, and the piece of copper that it is on.
        let nodes: Vec<Vec<u32>> = places
            .iter()
            .map(|(own, _)| own.iter().filter_map(|r| pads.get(r).copied()).collect())
            .collect();
        let piece: Vec<Option<u32>> =
            nodes.iter().map(|n: &Vec<u32>| n.first().map(|&n| part[n as usize])).collect();
        let back: Vec<f64> = places.iter().map(|p| self.back(grounds, &p.1) * 1e-9).collect();
        let size = places.len();
        let mut growth = vec![0.0; size * size];
        let mut pieces: Vec<u32> = piece.iter().flatten().copied().collect();
        pieces.sort_unstable();
        pieces.dedup();
        for here in pieces {
            let own: Vec<usize> = (0..size).filter(|&i| piece[i] == Some(here)).collect();
            let Some((&first, others)) = own.split_first() else { continue };
            let is_here = |&&n: &&u32| part[n as usize] == here;
            let at: Vec<Vec<u32>> =
                own.iter().map(|&i| nodes[i].iter().filter(is_here).copied().collect()).collect();
            let mean = |volts: &[f64], i: usize| {
                at[i].iter().map(|&n| volts[n as usize]).sum::<f64>() / at[i].len() as f64
            };
            // Of the loop from each of the others to the first one, and what they share.
            let n = others.len();
            let rows: Vec<Vec<f64>> = (1..own.len())
                .into_par_iter()
                .map(|i| {
                    let mut amps = vec![0.0; count as usize];
                    at[i].iter().for_each(|&n| amps[n as usize] += 1.0 / at[i].len() as f64);
                    at[0].iter().for_each(|&n| amps[n as usize] -= 1.0 / at[0].len() as f64);
                    let volts = solver.solve_until(vec![0.0; count as usize], &amps, GOOD);
                    let zero = mean(&volts, 0);
                    (1..own.len()).map(|j| mean(&volts, j) - zero).collect()
                })
                .collect();
            let mut henries = vec![0.0; n * n];
            for i in 0..n {
                for j in 0..n {
                    henries[i * n + j] = (rows[i][j] + rows[j][i]) / 2.0 + back[first];
                }
                henries[i * n + i] += back[others[i]] + 1e-12;
            }
            let inverse = inverse(henries, n);
            for i in 0..n {
                let sum: f64 = inverse[i * n..(i + 1) * n].iter().sum();
                for j in 0..n {
                    growth[others[i] * size + others[j]] = inverse[i * n + j];
                }
                growth[others[i] * size + first] = -sum;
                growth[first * size + others[i]] = -sum;
                growth[first * size + first] += sum;
            }
        }
        Some(Loops { count: size, growth, ratio: all.0 / all.1.max(1e-30) })
    }

    /// How wide the copper of a net is around each square, in millimetres.
    fn widths(&self, net: NetId, layer: Layer, mesh: &Mesh) -> Vec<f32> {
        let mut widths = mesh.widths(WIDEST);
        // Squares are too large to tell the width of a slanted track well.
        for t in self.board.tracks.iter().filter(|t| t.net == net && t.layer == layer) {
            let width = (f64::from(t.width) / f64::from(MM)) as f32;
            let (a, b) = (t.start, t.end);
            let count = (apart(a, b) / mesh.step() * 2.0).ceil().max(1.0);
            for i in 0..=count as u32 {
                let part = f64::from(i) / count;
                let at = |a: Nm, b: Nm| (f64::from(a) + f64::from(b - a) * part) as Nm;
                let square = mesh.at(pt(at(a.x, b.x), at(a.y, b.y)));
                if let Some(own) = square.map(|n| &mut widths[n as usize])
                    && (width..2.0 * width + mesh.step() as f32).contains(own)
                {
                    *own = width;
                }
            }
        }
        widths
    }

    /// The coil from some pads of a part to the planes of ground, in nanohenries.
    fn back(&self, grounds: &Grounds, pads: &[PadRef]) -> f64 {
        let one = |r: &PadRef| {
            let f = self.board.footprints.get(r.part as usize)?;
            let p = f.pads.get(r.pad as usize)?;
            let item = Item::Pad(f, p);
            let on = |l: &&Layer| item.layers(self.board).contains(**l);
            let mut on = grounds.names.iter().filter(on);
            let (layer, is_through) = (*on.next()?, on.next().is_some());
            // A pin with a hole reaches all planes.
            Some(if is_through && grounds.has_plane() {
                0.1
            } else {
                grounds.pad(p.position, layer)
            })
        };
        let shared: f64 = pads.iter().filter_map(one).map(|l| 1.0 / l.max(0.02)).sum();
        if shared > 0.0 { 1.0 / shared } else { 0.0 }
    }
}

/// The inverse of a matrix that is the same along both sides of its diagonal, all of whose
/// eigenvalues are above zero.
fn inverse(mut m: Vec<f64>, n: usize) -> Vec<f64> {
    // The lower half becomes the root, then its inverse.
    for j in 0..n {
        let (above, below) = m.split_at_mut((j + 1) * n);
        let row = &mut above[j * n..];
        let own = row[..j].iter().map(|v| v * v).sum::<f64>();
        let root = (row[j] - own).max(1e-9 * row[j].abs()).sqrt();
        row[j] = root;
        let row = &*row;
        below.par_chunks_mut(n).for_each(|other| {
            let shared: f64 = other[..j].iter().zip(&row[..j]).map(|(a, b)| a * b).sum();
            other[j] = (other[j] - shared) / root;
        });
    }
    let root = &m;
    // One column of the identity after the other.
    let columns: Vec<Vec<f64>> = (0..n)
        .into_par_iter()
        .map(|c| {
            let mut x = vec![0.0; n];
            for i in c..n {
                let done: f64 = (c..i).map(|k| root[i * n + k] * x[k]).sum();
                x[i] = (f64::from(u8::from(i == c)) - done) / root[i * n + i];
            }
            for i in (0..n).rev() {
                let done: f64 = (i + 1..n).map(|k| root[k * n + i] * x[k]).sum();
                x[i] = (x[i] - done) / root[i * n + i];
            }
            x
        })
        .collect();
    columns.concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverses() {
        let m = vec![4.0, 1.0, 0.5, 1.0, 3.0, 0.2, 0.5, 0.2, 2.0];
        let i = inverse(m.clone(), 3);
        for a in 0..3 {
            for b in 0..3 {
                let sum: f64 = (0..3).map(|k| m[a * 3 + k] * i[k * 3 + b]).sum();
                assert!((sum - f64::from(u8::from(a == b))).abs() < 1e-12);
            }
        }
    }
}
