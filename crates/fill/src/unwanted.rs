//! Teardrops that are not needed, because a zone already joins the pad and the track.

use crate::islands::{Contacts, remove};
use crate::refill::Kept;
use crate::site::Site;
use crate::{Doubt, Fills, Key};
use ecad_board::{NetId, Pour};
use ecad_connect::{Joins, Piece};
use ecad_poly::PolySet;
use ecad_sexpr::NodeId;
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

impl Site<'_> {
    /// The teardrops where one piece of a zone touches both the pad and the track.
    pub fn unwanted(&self, fills: &Fills, joins: &Joins, doubts: &[Doubt]) -> BTreeSet<usize> {
        if doubts.is_empty() {
            return BTreeSet::new();
        }
        // The same piece of copper may matter to many.
        let mut asked: BTreeMap<Key, Vec<&Doubt>> = BTreeMap::new();
        for d in doubts {
            let own = &self.plots[d.zone];
            let Some(layer) = own.zone.layers.iter().next() else { continue };
            for (i, p) in self.plots_near(own.bounds, layer) {
                let holds_copper = i < self.board.zones.len() && !p.is_teardrop() && !p.is_area();
                if holds_copper && p.is_same_net(own) && fills.contains_key(&(i, layer)) {
                    asked.entry((i, layer)).or_default().push(d);
                }
            }
        }
        let found = asked.into_par_iter().flat_map_iter(|((zone, layer), doubts)| {
            let net = self.plots[zone].zone.net;
            let pieces = fills[&(zone, layer)].polygons.iter().enumerate().flat_map(move |(index, p)| {
                let copper = Arc::new(PolySet::from(p.clone()).into());
                let touched = self.contacts.touched_by(&Piece { zone, net, layer, index, copper }, joins);
                let nodes = touched.into_iter().filter_map(|i| self.contacts.items[i as usize].item.node());
                let nodes: BTreeSet<NodeId> = nodes.collect();
                let joined = doubts.iter().filter(|d| nodes.contains(&d.pad) && nodes.contains(&d.track));
                joined.map(|d| d.zone).collect::<Vec<_>>()
            });
            pieces.collect::<Vec<_>>()
        });
        found.collect()
    }

    /// Removes pieces that only teardrops connected, which are gone from `fills` now.
    pub fn drop_lost(&self, fills: &mut Fills, kept: &mut Kept, joins: &Joins, gone: &BTreeSet<usize>) {
        let nets: BTreeSet<NetId> = gone.iter().map(|&i| self.plots[i].zone.net).collect();
        let is_copper = |k: &Key| k.0 < self.board.zones.len() && self.copper.contains(k.1);
        let mut all: Vec<Key> = fills.keys().copied().filter(is_copper).collect();
        all.sort_unstable();
        all.retain(|k| nets.contains(&self.plots[k.0].zone.net));
        let mut contacts = Contacts::new(self);
        contacts.update(&all, fills, joins);
        let lost = contacts.lost(fills);
        for zone in all.chunk_by(|a, b| a.0 == b.0) {
            let plot = &self.plots[zone[0].0];
            let is_lost = |k: &Key| lost.get(k).map_or(0, Vec::len) == fills[k].polygons.len();
            if plot.is_teardrop() || matches!(plot.zone.pour, Pour::Thieving(_)) || zone.iter().all(is_lost) {
                continue;
            }
            for key in zone {
                let (Some(lost), Some(copper)) = (lost.get(key), fills.get_mut(key)) else { continue };
                kept.insert(*key, remove(plot, copper, lost));
            }
        }
    }
}
