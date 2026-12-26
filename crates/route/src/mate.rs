//! Finds the other half of a differential pair on the board.

use crate::chain::Chain;
use crate::gates::Ends;
use crate::item::{Item, Kinds, Net};
use crate::pair::{Dims, N, P, PARALLEL, Pair, facing};
use crate::seg::{Line as _, between, cross, distance, distance_sq};
use crate::world::{Along, ItemId, NodeId, World};
use ecad_geom::{Nm, Pt, pt};
use ecad_poly::{Segment, length};
use ecad_shape::Shape;
use std::collections::BTreeMap;

/// Two lines that are on the board already, with the tracks they are made of.
struct Found {
    pair: Pair,
    links: [Vec<ItemId>; 2],
}

impl World<'_> {
    /// Where a point belongs to a pair: two pads, two vias, the ends of two tracks, or somewhere
    /// along two tracks. The second part is what is there.
    pub fn ends_at(&self, node: NodeId, at: Pt, id: ItemId) -> Option<(Ends, [ItemId; 2])> {
        let nets = self.rules.pair(self.item(id).net)?;
        let own = (nets[N] == self.item(id).net) as usize;
        self.loose_ends(node, at, id, own, nets[1 - own])
            .or_else(|| self.midway(node, at, id, own, nets))
    }

    /// Where something can be joined. For a track that is an end where nothing else is.
    pub fn loose_end(&self, node: NodeId, item: &Item) -> Option<Pt> {
        if !item.is_track() {
            return Some(item.anchor(0));
        }
        let is_loose = |p: &Pt| self.joint_of(node, *p, item).is_some_and(|j| j.links.len() == 1);
        [item.anchor(0), item.anchor(1)].into_iter().find(is_loose)
    }

    fn loose_ends(
        &self,
        node: NodeId,
        at: Pt,
        id: ItemId,
        own: usize,
        other_net: Net,
    ) -> Option<(Ends, [ItemId; 2])> {
        const FAR: Nm = 10_000_000;
        let item = self.item(id);
        let reach = if item.is_track() { item.width() / 2 } else { FAR } as i64;
        let end = self.loose_end(node, item).filter(|&e| distance_sq(e, at) <= reach * reach)?;
        let others = self.in_net(node, other_net, item.kind).into_iter();
        let others = others.filter(|&o| item.is_track() || self.item(o).layers == item.layers);
        let others = others.filter_map(|o| Some((o, self.loose_end(node, self.item(o))?)));
        let (other, other_end) = others.min_by_key(|o| distance(o.1, end))?;
        let both = |a, b| if own == P { [a, b] } else { [b, a] };
        let ids = both(id, other);
        let at = if own == P { [end, other_end] } else { [other_end, end] };
        let items = ids.map(|i| self.item(i).clone());
        Some((Ends { items, at, is_midway: false }, ids))
    }

    /// The two lines that a track is a part of.
    fn pair_along(&self, node: NodeId, id: ItemId, own: usize, nets: [Net; 2]) -> Option<Found> {
        let start = self.item(id);
        if !start.is_track() {
            return None;
        }
        let along = Along { one_width: true, ..Along::default() };
        let others = self.in_net(node, nets[1 - own], Kinds::TRACK);
        let others: Vec<ItemId> =
            others.into_iter().filter(|&o| self.item(o).layers == start.layers).collect();
        let size = start.shape.bounds();
        let middle = size.min + pt((size.max.x - size.min.x) / 2, (size.max.y - size.min.y) / 2);
        // One of some tracks and the one that runs along it.
        let nearest_to = |ids: &[ItemId]| {
            let mut best: Option<(ItemId, ItemId)> = None;
            let mut nearest = (i64::MAX, i64::MAX);
            for (&id, &other) in ids.iter().flat_map(|id| others.iter().map(move |o| (id, o))) {
                let Some(apart) = apart(self.item(id), self.item(other)) else { continue };
                let from_middle = distance_sq_to(self.item(other), middle);
                if apart <= nearest.0 && from_middle < nearest.1 {
                    nearest = (apart, from_middle);
                    best = Some((id, other));
                }
            }
            best
        };
        let best = nearest_to(&[id]).or_else(|| {
            let joints = [0, 1].map(|i| self.joint_of(node, start.anchor(i), start));
            let mut next: Vec<ItemId> =
                joints.into_iter().flatten().flat_map(|j| j.links.iter().copied()).collect();
            next.sort_unstable();
            next.dedup();
            next.retain(|&n| n != id);
            nearest_to(&next)
        });
        // The arrays start with the line that was asked for.
        let (a, b) = best.map(|(a, b)| (self.item(a), (b, self.item(b))))?;
        let lines = [self.line_with(node, id, &along).0, self.line_with(node, b.0, &along).0];
        let gap = match (&a.shape, &b.1.shape) {
            (Shape::Arc(x), Shape::Arc(y)) => (radius(x) - radius(y)).abs(),
            _ => {
                let run = between(a.anchor(0), a.anchor(1));
                let off = cross(run, between(b.1.anchor(1), a.anchor(1)));
                (off / length(a.anchor(1) - a.anchor(0)).max(1) as i64).abs() as Nm
            }
        };
        let width = lines[0].width;
        let dims = Dims { width, gap: gap - width, ..Dims::default() };
        let [mut first, mut second] = lines;
        if own == N {
            (first, second) = (second, first);
        }
        let pair = Pair {
            nets,
            sources: [first.source, second.source],
            layer: start.layers.start,
            dims,
            vias: None,
            chains: [first.chain, second.chain],
        };
        Some(Found { pair, links: [first.links, second.links] })
    }

    fn midway(
        &self,
        node: NodeId,
        at: Pt,
        id: ItemId,
        own: usize,
        nets: [Net; 2],
    ) -> Option<(Ends, [ItemId; 2])> {
        if self.kind(id) != Kinds::SEGMENT {
            return None;
        }
        let Found { pair, links } = self.pair_along(node, id, own, nets)?;
        let own_chain = &pair.chains[own];
        let here = own_chain.nearest(at, true);
        let couplings = pair.couplings();
        let track_on = |i: usize, s: Segment| {
            let is_it = |&&l: &&ItemId| {
                let item = self.item(l);
                item.kind == Kinds::SEGMENT && (item.ends() == s || item.ends() == s.reversed())
            };
            links[i].iter().find(is_it).copied()
        };
        let side = |i: usize, sides: [usize; 2]| pair.chains[i].side(sides[i]);
        let tracks = |sides| [track_on(P, side(P, sides)), track_on(N, side(N, sides))];
        let both = |here: [Pt; 2], tracks: [Option<ItemId>; 2]| Some((here, tracks));
        // First where the tracks are coupled, then beside that, then simply the nearest point.
        let coupled = couplings.iter().find_map(|c| {
            let i = [N, P].into_iter().find(|&i| c.parts[i].has(here))?;
            let mut at = [here; 2];
            at[1 - i] = c.parts[1 - i].project(here);
            both(at, tracks(c.sides))
        });
        let beside = || {
            couplings.iter().find_map(|c| {
                let s = [side(P, c.sides), side(N, c.sides)];
                if crate::dir::Dir::along(&s[P]) != crate::dir::Dir::along(&s[N]) {
                    return None;
                }
                let i = [N, P].into_iter().find(|&i| s[i].has(here))?;
                let mut at = [here; 2];
                at[1 - i] = s[1 - i].nearest(s[1 - i].project(here));
                both(at, tracks(c.sides))
            })
        };
        let nearest = || {
            let mut at = [here; 2];
            at[1 - own] = pair.chains[1 - own].nearest(here, true);
            both(at, [P, N].map(|i| self.track_at(&links[i], at[i])))
        };
        let (at, tracks) = coupled.or_else(beside).or_else(nearest)?;
        let ids = [tracks[P]?, tracks[N]?];
        Some((Ends { items: ids.map(|i| self.item(i).clone()), at, is_midway: true }, ids))
    }

    fn track_at(&self, links: &[ItemId], p: Pt) -> Option<ItemId> {
        let is_it = |&&l: &&ItemId| {
            let item = self.item(l);
            item.kind == Kinds::SEGMENT && item.ends().has(p)
        };
        links.iter().find(is_it).copied()
    }

    /// The width and the gap of the pair that a track belongs to.
    pub fn width_and_gap(&self, node: NodeId, id: ItemId) -> Option<(Nm, Nm)> {
        const ALIKE: Nm = 100;
        let nets = self.rules.pair(self.item(id).net)?;
        let own = (nets[N] == self.item(id).net) as usize;
        let Found { pair, .. } = self.pair_along(node, id, own, nets)?;
        let mut gaps: BTreeMap<Nm, Nm> = BTreeMap::new();
        for c in pair.couplings() {
            let [p, n] = c.parts;
            let gap = n.line_distance(p.a) - pair.dims.width;
            let known = gaps.range_mut(gap - ALIKE..gap + ALIKE).next();
            match known {
                Some((_, sum)) => *sum += n.length(),
                None => {
                    gaps.insert(gap, n.length());
                }
            }
        }
        let mut best = (0, 0);
        for (gap, sum) in gaps {
            if sum > best.1 {
                best = (gap, sum);
            }
        }
        Some((pair.dims.width, best.0))
    }
}

fn radius(arc: &ecad_shape::ArcLine) -> Nm {
    distance(arc.center, arc.arc.start)
}

/// How far apart two tracks are that run side by side, squared.
fn apart(a: &Item, b: &Item) -> Option<i64> {
    if a.width() != b.width() {
        return None;
    }
    match (&a.shape, &b.shape) {
        (Shape::Track { line: a, .. }, Shape::Track { line: b, .. }) => {
            let runs_along = a.is_parallel_within(b, PARALLEL) && facing(a, b).is_some();
            runs_along.then(|| b.distance_sq(a))
        }
        (Shape::Arc(a), Shape::Arc(b)) => {
            let is_around_same = distance_sq(a.center, b.center) <= (PARALLEL * PARALLEL) as i64;
            let off = (radius(a) - radius(b)) as i64;
            is_around_same.then_some(off * off)
        }
        _ => None,
    }
}

/// How far a point is from a track, squared.
fn distance_sq_to(track: &Item, p: Pt) -> i64 {
    let to_middle = match &track.shape {
        Shape::Arc(arc) => Chain::of_arc(arc).iter().map(|s| s.distance_sq_to(p)).min(),
        _ => Some(track.ends().distance_sq_to(p)),
    };
    let to_edge = (to_middle.unwrap_or(0).isqrt() - (track.width() / 2) as i64).max(0);
    to_edge * to_edge
}
