//! Fills zones again where a zone next to them lost copper, so that they take over its place.

use crate::islands::{Contacts, remove};
use crate::plot::Plot;
use crate::site::Site;
use crate::solid::{Draft, drop_crumbs};
use crate::spokes::TIP;
use crate::{EXTRA_CLEARANCE, Fills, Key};
use ecad_board::{Layer, Pour};
use ecad_connect::Joins;
use ecad_poly::{Corners, PolySet};
use ecad_rules::Kind;
use ecad_shape::{Area, Shape};
use rayon::prelude::*;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Zones that still change after this many rounds stay as they are.
const ROUNDS: usize = 8;

/// The pieces that touch no pad but stay.
pub(crate) type Kept = HashMap<Key, Vec<usize>>;

impl<'a> Site<'a> {
    /// Removes lost pieces, and lets other zones grow into the room they leave.
    pub fn settle_islands(&self, fills: &mut Fills, drafts: &HashMap<Key, Draft>, joins: &Joins) -> Kept {
        let own = self.board.zones.len();
        let mut kept = Kept::new();
        let mut contacts = Contacts::new(self);
        let mut all: Vec<Key> = fills.keys().copied().filter(|k| k.0 < own).collect();
        all.sort_unstable();
        contacts.update(&all, fills, joins);
        let lost = contacts.lost(fills);

        // A zone that is connected nowhere stays. So do layers of others, but not in the first round.
        let is_all_lost = |key: &Key, fills: &Fills| {
            lost.get(key).map_or(0, Vec::len) == fills.get(key).map_or(0, |f| f.polygons.len())
        };
        let mut unconnected: HashSet<Key> = HashSet::new();
        let mut changed: BTreeSet<Key> = BTreeSet::new();
        for zone in 0..own {
            let layers: Vec<Key> = all.iter().copied().filter(|k| k.0 == zone).collect();
            let plot = &self.plots[zone];
            if plot.is_teardrop() || matches!(plot.zone.pour, Pour::Thieving(_)) {
                continue;
            }
            let alone: Vec<Key> = layers.iter().copied().filter(|k| is_all_lost(k, fills)).collect();
            unconnected.extend(&alone);
            if alone.len() == layers.len() {
                continue;
            }
            for key in layers {
                let Some(copper) = fills.get_mut(&key) else { continue };
                let count = copper.polygons.len();
                kept.insert(key, remove(plot, copper, lost.get(&key).map_or(&[], |l| l)));
                if copper.polygons.len() != count {
                    changed.insert(key);
                }
            }
        }
        // Zones first leave out the outlines of zones that rank higher in their net. Here they learn
        // which part of those was filled.
        for &(low, layer) in all.iter().filter(|k| self.copper.contains(k.1)) {
            let plot = &self.plots[low];
            let ranks_higher = |(i, p): (usize, &Plot<'a>)| {
                p.is_same_net(plot)
                    && !p.is_area()
                    && !p.is_teardrop()
                    && p.zone.priority > plot.zone.priority
                    && fills.contains_key(&(i, layer))
            };
            if !plot.is_teardrop() && self.plots_near(plot.bounds, layer).any(ranks_higher) {
                changed.insert((low, layer));
            }
        }

        for _ in 0..ROUNDS {
            let again = self.affected(&changed);
            if again.is_empty() {
                break;
            }
            let grown: Vec<(Key, PolySet)> = again
                .par_iter()
                .with_max_len(1)
                .filter_map(|k| Some((*k, self.pour_again(k.0, k.1, drafts.get(k)?, fills))))
                .collect();
            let before: HashMap<Key, PolySet> =
                grown.into_iter().filter_map(|(k, new)| Some((k, fills.insert(k, new)?))).collect();
            contacts.update(&again, fills, joins);
            let lost = contacts.lost(fills);
            for key in &again {
                let (Some(lost), Some(copper)) = (lost.get(key), fills.get_mut(key)) else { continue };
                if !(unconnected.contains(key) && lost.len() == copper.polygons.len()) {
                    kept.insert(*key, remove(&self.plots[key.0], copper, lost));
                }
            }
            changed = before.into_iter().filter(|(k, old)| fills.get(k) != Some(old)).map(|b| b.0).collect();
            if changed.is_empty() {
                break;
            }
        }
        kept
    }

    /// The zones that a change of others may matter to, those included.
    fn affected(&self, changed: &BTreeSet<Key>) -> Vec<Key> {
        let mut out = BTreeSet::new();
        for &(changed, layer) in changed {
            let source = &self.plots[changed];
            let near = source.bounds.grown(self.worst_clearance);
            for (i, plot) in self.plots.iter().enumerate().take(self.board.zones.len()) {
                if plot.is_area() || plot.is_teardrop() || plot.is_broken || !plot.layers.contains(layer) {
                    continue;
                }
                let is_affected = if i == changed || source.is_same_net(plot) {
                    plot.bounds.touches(&near)
                } else {
                    source.goes_before(plot) && self.may_interact(plot, source)
                };
                if is_affected {
                    out.insert((i, layer));
                }
            }
        }
        out.into_iter().collect()
    }

    /// Fills a zone from its draft and the copper that the zones around it have now.
    fn pour_again(&self, zone: usize, layer: Layer, draft: &Draft, fills: &Fills) -> PolySet {
        let plot = &self.plots[zone];
        let max_error = self.max_error;
        let near = plot.bounds.grown(self.worst_clearance + EXTRA_CLEARANCE);
        let mut others = PolySet::new();
        let mut own = PolySet::new();
        let mut is_cut = false;
        for (i, other) in self.neighbours(plot, layer) {
            let is_same_net = other.is_same_net(plot);
            let is_level = other.zone.priority == plot.zone.priority;
            if i == zone || other.is_area() || other.is_teardrop() || !other.goes_before(plot) || is_same_net && is_level {
                continue;
            }
            let matters = if is_same_net { other.bounds.touches(&near) } else { self.may_interact(plot, other) };
            let Some(copper) = fills.get(&(i, layer)).filter(|c| matters && !c.is_empty()) else { continue };
            if is_same_net {
                let is_open = matches!(other.zone.pour, Pour::Hatch(_));
                own.append(if is_open { other.outline.clone() } else { copper.clone() });
                continue;
            }
            let gap = self.gap(Kind::PhysicalClearance, plot, other.item, layer);
            let gap = gap.max(self.gap(Kind::Clearance, plot, other.item, layer));
            if gap >= 0 {
                let mut copper = copper.clone();
                copper.inflate(gap + EXTRA_CLEARANCE + max_error, Corners::RoundAll, max_error);
                others.append(copper);
                is_cut = true;
            }
        }

        let mut fill = draft.whole.clone();
        // Spokes that ended in other zones may reach the copper now.
        let mut landed = PolySet::new();
        if !draft.missed.is_empty() {
            let (whole, around) = (Area::from(fill.clone()), Area::from(others.clone()));
            for p in &draft.missed.polygons {
                let tip = Shape::Circle { center: p.outline[TIP], radius: 0 };
                if whole.contains(p.outline[TIP]) && !around.touches(&tip, plot.zone.min_thickness / 2) {
                    landed.push(p.outline.clone());
                }
            }
        }
        if !landed.is_empty() {
            landed.intersect(&draft.missed_copper);
            fill.union(&landed);
            is_cut = true;
        }
        if !others.is_empty() {
            fill.subtract(&others);
        }
        if is_cut {
            let mut apron = draft.apron.clone();
            if !apron.is_empty() && !others.is_empty() {
                apron.subtract(&others);
            }
            self.drop_thin_parts(plot, &mut fill, &apron);
        }
        if !own.is_empty() {
            fill.subtract(&own);
        }
        if matches!(plot.zone.pour, Pour::Hatch(_)) {
            // The pattern was made before these cuts, so its border is missing along them.
            let mut cuts = others;
            cuts.append(own);
            if !draft.solid.is_empty() && !cuts.is_empty() {
                let mut border = cuts.clone();
                border.inflate(plot.zone.min_thickness, Corners::RoundAll, max_error);
                border.subtract(&cuts);
                border.intersect(&draft.solid);
                fill.union(&border);
            }
        }
        drop_crumbs(&mut fill, max_error);
        fill.fracture();
        fill
    }

    /// Removes pieces that lie outside of the board.
    pub fn drop_outside(&self, fills: &mut Fills, kept: &mut Kept) {
        let own = self.board.zones.len();
        let may_leave = |k: &Key| k.0 < own && self.copper.contains(k.1) && self.may_leave_board(&self.plots[k.0]);
        let mut all: Vec<_> = fills.iter_mut().filter(|(k, _)| may_leave(k)).collect();
        let gone = |(key, copper): &mut (&Key, &mut PolySet)| {
            let plot = &self.plots[key.0];
            let is_out: Vec<bool> = copper.polygons.iter().map(|p| self.is_outside(plot, p)).collect();
            let mut out = is_out.iter();
            copper.polygons.retain(|_| !out.next().is_some_and(|&o| o));
            (**key, is_out)
        };
        let gone: Vec<(Key, Vec<bool>)> = all.par_iter_mut().map(gone).collect();
        for (key, is_out) in gone {
            let Some(kept) = kept.get_mut(&key) else { continue };
            kept.retain(|&i| !is_out[i]);
            kept.iter_mut().for_each(|i| *i -= is_out[..*i].iter().filter(|&&o| o).count());
        }
    }
}

