//! Pieces of copper that no pad is connected to, and pieces outside of the board.

use crate::plot::Plot;
use crate::site::Site;
use crate::{Fills, Key};
use ecad_board::{Islands, NetId, Pour, ZoneCorners};
use ecad_connect::{Groups, Joins, Piece, is_real_pad, pieces_touch};
use ecad_poly::{PolySet, Polygon, ring_area};
use ecad_geom::pt;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// Which pieces of zones touch what.
pub(crate) struct Contacts<'s, 'a> {
    site: &'s Site<'a>,
    /// Each with the items of its net that it touches.
    pieces: BTreeMap<Key, Vec<(Piece, Vec<u32>)>>,
    /// Pieces of two zones that touch each other.
    joints: BTreeMap<(Key, Key), Vec<(usize, usize)>>,
}

impl<'s, 'a> Contacts<'s, 'a> {
    pub fn new(site: &'s Site<'a>) -> Contacts<'s, 'a> {
        Contacts { site, pieces: BTreeMap::new(), joints: BTreeMap::new() }
    }

    /// Takes over the copper of zones that changed.
    pub fn update(&mut self, changed: &[Key], fills: &Fills, joins: &Joins) {
        let site = self.site;
        let cut = |&(zone, layer): &Key| {
            let net = site.plots[zone].zone.net;
            let is_live = net != NetId::NONE && site.copper.contains(layer);
            let copper = fills.get(&(zone, layer)).filter(|_| is_live);
            let pieces = copper.into_iter().flat_map(|c| &c.polygons).enumerate().map(|(index, p)| {
                let copper = Arc::new(PolySet::from(p.clone()).into());
                let piece = Piece { zone, net, layer, index, copper };
                let mut touched = site.contacts.touched_by(&piece, joins);
                touched.retain(|&i| site.contacts.items[i as usize].net == net);
                (piece, touched)
            });
            ((zone, layer), pieces.collect::<Vec<_>>())
        };
        let new: Vec<_> = changed.par_iter().map(cut).collect();
        for (key, pieces) in new {
            self.pieces.insert(key, pieces);
        }
        let all_changed: HashSet<Key> = changed.iter().copied().collect();
        let is_changed = |k: &Key| all_changed.contains(k);
        self.joints.retain(|(a, b), _| !is_changed(a) && !is_changed(b));
        let pieces = &self.pieces;
        let pairs = changed.par_iter().flat_map_iter(|&a| {
            let plot = &site.plots[a.0];
            let near = site.plots_near(plot.bounds.grown(crate::plot::NEIGHBOURS), a.1);
            let same = near.filter(|(_, other)| plot.is_same_net(other)).map(move |(i, _)| (i, a.1));
            same.filter(move |b| a != *b && (!is_changed(b) || a < *b) && pieces.contains_key(b)).map(move |b| (a, b))
        });
        let pairs: Vec<(Key, Key)> = pairs.collect();
        let touching = |(a, b): (Key, Key)| {
            let all = pieces[&a].iter().enumerate().flat_map(|(i, p)| {
                let near = pieces[&b].iter().enumerate();
                near.filter(|(_, q)| pieces_touch(&p.0, &q.0)).map(move |(k, _)| (i, k))
            });
            ((a, b), all.collect::<Vec<_>>())
        };
        self.joints.extend(pairs.into_par_iter().map(touching).collect::<Vec<_>>());
    }

    /// The pieces of each zone that are not connected to a pad.
    pub fn lost(&self, fills: &Fills) -> HashMap<Key, Vec<usize>> {
        let items = &self.site.contacts.items;
        let mut first = BTreeMap::new();
        let mut count = items.len();
        for (key, pieces) in &self.pieces {
            first.insert(key, count);
            count += pieces.len();
        }
        let mut groups = Groups::new(count);
        for (i, links) in self.site.contacts.links.iter().enumerate() {
            let own = links.iter().map(|&k| k as usize).filter(|&k| items[k].net == items[i].net);
            own.for_each(|k| groups.join(i, k));
        }
        for (key, pieces) in &self.pieces {
            for (i, (_, touched)) in pieces.iter().enumerate() {
                touched.iter().for_each(|&k| groups.join(first[key] + i, k as usize));
            }
        }
        for ((a, b), touching) in &self.joints {
            touching.iter().for_each(|(i, k)| groups.join(first[a] + i, first[b] + k));
        }
        let mut has_pad = vec![false; count];
        for (i, c) in items.iter().enumerate() {
            if c.net != NetId::NONE && is_real_pad(self.site.board, c) {
                has_pad[groups.of(i)] = true;
            }
        }
        let mut lost = HashMap::new();
        for (&(zone, layer), copper) in fills {
            let is_own = zone < self.site.board.zones.len() && layer.is_copper();
            let plot = &self.site.plots[zone];
            if !is_own || plot.is_teardrop() || matches!(plot.zone.pour, Pour::Thieving(_)) {
                continue;
            }
            // Pieces without a net are never connected.
            let first = first.get(&(zone, layer)).filter(|_| !self.pieces[&(zone, layer)].is_empty());
            let is_lost = |i: &usize| first.is_none_or(|f| !has_pad[groups.of(f + i)]);
            lost.insert((zone, layer), (0..copper.polygons.len()).filter(is_lost).collect());
        }
        lost
    }
}

/// Takes away the pieces that a zone does not want to keep. Returns the places of the others
/// among `lost`.
pub(crate) fn remove(plot: &Plot, copper: &mut PolySet, lost: &[usize]) -> Vec<usize> {
    let goes = |p: &Polygon| match plot.zone.islands {
        Islands::Remove => true,
        Islands::Keep => false,
        Islands::RemoveBelow(least) => ring_area(&p.outline).abs() < least.trunc(),
    };
    let old = std::mem::take(&mut copper.polygons);
    let mut kept = Vec::new();
    for (i, p) in old.into_iter().enumerate() {
        let is_lost = lost.contains(&i);
        if is_lost && goes(&p) {
            continue;
        }
        if is_lost {
            kept.push(copper.polygons.len());
        }
        copper.polygons.push(p);
    }
    kept
}

impl Site<'_> {
    /// Only cut or rounded corners can bring copper back outside the edge of the board.
    pub fn may_leave_board(&self, plot: &Plot) -> bool {
        self.edge.is_none() || !plot.is_teardrop() && plot.zone.corners != ZoneCorners::Sharp
    }

    /// Whether most of a piece is outside of the board. Small pieces do not count.
    pub fn is_outside(&self, plot: &Plot, piece: &Polygon) -> bool {
        let outline = &piece.outline;
        let area = ring_area(outline).abs();
        let width = plot.zone.min_thickness as f64;
        if area < width * width * 3.0 {
            return false;
        }
        let r = ecad_geom::Rect::of(outline.iter().copied());
        let in_board = |ring: Vec<ecad_geom::Pt>| {
            let mut part = self.board_area.clone();
            part.intersect(&ring.into());
            part.area()
        };
        // Often the box around the piece is enough to know.
        let of_box = in_board(vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]);
        let size = r.max - r.min;
        if size.x as f64 * size.y as f64 - of_box < area / 2.0 {
            return false;
        }
        of_box < area / 2.0 || in_board(outline.clone()) < area / 2.0
    }
}
