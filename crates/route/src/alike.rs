//! Finds the tracks that are best laid together with one: those beside it that go to the same
//! part.

use crate::item::{Item, Kinds, Net};
use crate::pick::Spot;
use crate::places::Place;
use crate::router::Router;
use crate::seg::distance_sq;
use crate::world::{ItemId, ROOT};
use ecad_board::{Layer, PadKind};
use ecad_geom::{Nm, Pt};
use std::collections::{HashMap, HashSet};

/// The parts that a net has pads on. Nets on more parts than this are supplies and such.
const MOST_PARTS: usize = 4;
/// What belongs together is at most so many times as far apart as pads of the part usually are.
const APART: f64 = 3.3;

impl Router<'_> {
    /// Where tracks could start that go the same way as one from here: at the pads of the same row
    /// whose nets lead to the same part, or at vias or loose ends of tracks beside it. The nearest
    /// ones come first, after the one that this is about.
    pub fn alike(&self, from: Spot, layer: Layer) -> Vec<Spot> {
        const FAR: Nm = 3_000_000;
        let Some(id) = from.item else { return Vec::new() };
        let own = self.world.item(id);
        let Some(at) = self.world.loose_end(ROOT, own) else { return vec![from] };
        let first = Spot { at, item: Some(id) };
        let layer = self.layers.number(layer).filter(|&l| own.layers.has(l));
        let layer = layer.unwrap_or(own.layers.start);
        let part = self.part_of(id);
        let parts = self.parts_of_nets();
        let goes_to = |net: Net| {
            let all = parts.get(&net).filter(|all| all.len() <= MOST_PARTS);
            all.map(|all| all.iter().copied().filter(|&p| Some(p) != part).collect::<HashSet<_>>())
        };
        let Some(goals) = goes_to(own.net).filter(|g| !g.is_empty()) else { return vec![first] };
        let half = |i: &Item| {
            let b = i.shape_on(layer).bounds();
            (b.max.x - b.min.x, b.max.y - b.min.y)
        };
        let is_far = |a: Nm, b: Nm| (a - b).abs() > a.max(b) / 10;
        let is_like = |i: &Item| {
            let ((w, h), (x, y)) = (half(own), half(i));
            let is_same_kind = i.kind == own.kind || i.is_track() && own.is_track();
            // The pads of the next side of a chip are turned.
            is_same_kind
                && i.layers.has(layer)
                && (own.is_track() || !is_far(w, x) && !is_far(h, y))
        };
        let has_track = |id: ItemId, at: Pt| {
            let joint = self.world.joint_of(ROOT, at, self.world.item(id));
            joint.is_some_and(|j| self.world.count(j, Kinds::TRACK) > usize::from(own.is_track()))
        };
        let is_laid = has_track(id, at);
        let mut nets = HashSet::from([own.net]);
        let mut left: Vec<(Pt, ItemId)> = Vec::new();
        let mut pitch = i64::MAX;
        for other in self.world.placed().filter(|&o| o != id && !o.is_hole()) {
            let item = self.world.item(other);
            if item.traits.is_virtual || !item.routable || self.part_of(other) != part {
                continue;
            }
            let Some(end) = is_like(item).then(|| self.world.loose_end(ROOT, item)).flatten()
            else {
                continue;
            };
            if part.is_some() {
                pitch = pitch.min(distance_sq(end, at)).max(1);
            }
            let goes_there = || goes_to(item.net).is_some_and(|g| !g.is_disjoint(&goals));
            if item.net != own.net && goes_there() && has_track(other, end) == is_laid {
                left.push((end, other));
            }
        }
        if part.is_none() {
            let nearest = left.iter().map(|o| distance_sq(o.0, at)).min();
            pitch = nearest.unwrap_or(0).min(i64::from(FAR) * i64::from(FAR));
        }
        let reach = (pitch as f64 * APART * APART) as i64;
        // From one to the next, as long as they are near each other.
        let mut found = vec![first];
        let mut next = 0;
        while next < found.len() {
            let here = found[next].at;
            next += 1;
            left.sort_by_key(|o| distance_sq(o.0, here));
            left.retain(|&(end, id)| {
                let is_near = distance_sq(end, here) <= reach;
                if is_near && nets.insert(self.world.item(id).net) {
                    found.push(Spot { at: end, item: Some(id) });
                }
                !is_near
            });
        }
        found[1..].sort_by_key(|s| distance_sq(s.at, at));
        found
    }

    /// The footprint of a pad.
    fn part_of(&self, id: ItemId) -> Option<u32> {
        match self.place(id)? {
            Place::Pad(f, _) => Some(f),
            _ => None,
        }
    }

    fn parts_of_nets(&self) -> HashMap<Net, HashSet<u32>> {
        let mut out: HashMap<Net, HashSet<u32>> = HashMap::new();
        for (f, footprint) in self.checker.board.footprints.iter().enumerate() {
            for pad in footprint.pads.iter().filter(|p| p.kind != PadKind::Mechanical) {
                if pad.net.0 > 0 {
                    out.entry(Net::new(pad.net.0)).or_default().insert(f as u32);
                }
            }
        }
        out
    }
}
