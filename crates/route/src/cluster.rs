//! Groups of things that a track can't pass between, so that it goes around all of them at once.

use crate::hash::{FastMap, FastSet};
use crate::item::{HEAD, Kinds, Net, Thing};
use crate::world::{ItemId, NodeId, ROOT, Search, World};
use ecad_geom::{Nm, Pt, Rect};
use std::collections::VecDeque;
use std::sync::Arc;

/// Which things belong together.
#[derive(Clone, Copy, Debug, Default)]
pub struct Grouping {
    pub layer: i16,
    /// Leave out this net.
    pub skip: Net,
    /// Join what is closer than this, whatever the rules say.
    pub clearance: Option<Nm>,
    /// Stop after this many.
    pub most: Option<usize>,
    /// Also join what may touch, like tracks of one net. The group does not grow from there.
    pub with_exempt: bool,
    /// How many times as large as the first thing the group may get.
    pub growth: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Cluster {
    pub items: Vec<ItemId>,
    /// There are more than `most`.
    pub is_cut: bool,
}

type Order = ([i64; 8], Vec<Pt>, ItemId);

/// Something that belongs to the same group as another thing.
#[derive(Debug)]
pub struct Neighbour {
    order: Order,
    /// The two may touch, so the group does not grow from there.
    is_leaf: bool,
}

/// A thing, and what decides which things are its neighbours.
pub type NeighbourKey = (ItemId, i16, Option<Nm>, bool);

/// So many are remembered.
const MOST_NEIGHBOURS: usize = 500_000;

/// The neighbours of things among all that is on the board. They stay the same during a drag.
#[derive(Debug, Default)]
pub struct Neighbours {
    all: FastMap<NeighbourKey, Arc<Vec<Neighbour>>>,
    count: usize,
}

impl Neighbours {
    pub fn clear(&mut self) {
        if !self.all.is_empty() {
            *self = Neighbours::default();
        }
    }
}

fn size(r: &Rect) -> (i64, i64) {
    (r.max.x as i64 - r.min.x as i64, r.max.y as i64 - r.min.y as i64)
}

/// Things are taken in an order that does not depend on when they were made.
fn order(id: ItemId, thing: &Thing, layer: i16) -> Order {
    let bounds = thing.shape(layer).bounds();
    let (w, h) = size(&bounds);
    let Rect { min, .. } = bounds;
    let layers = thing.layers();
    let net = thing.net().code().map_or(-1, |n| n as i64);
    let kind = thing.kind().bits() as i64;
    let key = [kind, layers.start as i64, layers.end as i64, net, min.x as i64, min.y as i64, w, h];
    let anchors = match thing.is_hole() {
        true => Vec::new(),
        false => (0..thing.item.anchor_count()).map(|i| thing.item.anchor(i)).collect(),
    };
    (key, anchors, id)
}

impl World<'_> {
    /// What is near a thing, sorted. `only_branch` leaves out what is on the board itself.
    fn find_neighbours(
        &self,
        node: NodeId,
        id: ItemId,
        by: &Grouping,
        only_branch: bool,
    ) -> Vec<Neighbour> {
        let fixed = |_: &Thing, _: &Thing| by.clearance;
        let search = Search {
            other_nets_only: false,
            clearance: Some(&fixed),
            override_exempt: by.with_exempt,
            only_branch,
            ..Search::default()
        };
        let thing = self.thing(id);
        let hits = self.hits(node, &thing, &search).into_iter();
        let mut all: Vec<Neighbour> = hits
            .map(|o| {
                let other = self.thing(o.item);
                let is_leaf = by.with_exempt && self.rules.clearance(&thing, &other, true) <= 0;
                Neighbour { order: order(o.item, &other, by.layer), is_leaf }
            })
            .collect();
        all.sort_unstable_by(|a, b| a.order.cmp(&b.order));
        all.dedup_by_key(|n| n.order.2);
        all
    }

    /// The same for what is on the board, which is only looked up once.
    fn board_neighbours(&self, id: ItemId, by: &Grouping) -> Arc<Vec<Neighbour>> {
        let key = (id, by.layer, by.clearance, by.with_exempt);
        if let Some(known) = self.neighbours.borrow().all.get(&key) {
            return known.clone();
        }
        let found = Arc::new(self.find_neighbours(ROOT, id, by, false));
        let mut neighbours = self.neighbours.borrow_mut();
        if neighbours.count > MOST_NEIGHBOURS {
            neighbours.clear();
        }
        neighbours.count += found.len() + 1;
        neighbours.all.insert(key, found.clone());
        found
    }

    /// Everything that has to be gone around together with `first`.
    pub fn cluster(&self, node: NodeId, first: ItemId, by: &Grouping) -> Cluster {
        let mut cluster = Cluster { items: vec![first], is_cut: false };
        let mut pending = VecDeque::from([first]);
        let mut done: FastSet<ItemId> = [first].into_iter().collect();
        let mut leaves: FastSet<ItemId> = FastSet::default();
        let mut bounds = self.thing(first).shape(by.layer).bounds();
        let area = |r: &Rect| {
            let (w, h) = size(r);
            w * h
        };
        let first_area = area(&bounds) as f64;
        while let Some(top) = pending.pop_front() {
            let thing = self.thing(top);
            let on_board = self.board_neighbours(top, by);
            let in_branch = match node {
                ROOT => Vec::new(),
                _ => self.find_neighbours(node, top, by, true),
            };
            let mut near: Vec<&Neighbour> =
                on_board.iter().filter(|n| !self.is_hidden(node, n.order.2)).collect();
            if !in_branch.is_empty() {
                near.extend(&in_branch);
                near.sort_unstable_by(|a, b| a.order.cmp(&b.order));
            }
            for &&Neighbour { order: (_, _, id), is_leaf } in &near {
                if by.growth.is_none() && done.contains(&id) && !leaves.contains(&id) {
                    continue;
                }
                let other = self.thing(id);
                let are_tracks = other.kind() == Kinds::SEGMENT && thing.kind() == Kinds::SEGMENT;
                if (are_tracks && other.net() != thing.net())
                    || (by.skip.is_some() && other.net() == by.skip)
                {
                    continue;
                }
                if let Some(growth) = by.growth {
                    let is_line = other.kind().any_of(Kinds::TRACK) && other.layers().has(by.layer);
                    let more = if is_line {
                        let line = self.line(node, id);
                        line.chain.bounds().grown(line.width)
                    } else {
                        other.shape(by.layer).bounds()
                    };
                    bounds = bounds.union(more);
                    if area(&bounds) as f64 / (first_area + 1.0) > growth {
                        break;
                    }
                }
                if !other.layers().has(by.layer) || other.item.marker & HEAD != 0 {
                    continue;
                }
                if done.insert(id) {
                    cluster.items.push(id);
                    if is_leaf {
                        leaves.insert(id);
                    } else {
                        pending.push_back(id);
                    }
                    if by.most.is_some_and(|most| cluster.items.len() > most) {
                        cluster.is_cut = true;
                        return cluster;
                    }
                } else if !is_leaf && leaves.remove(&id) {
                    pending.push_back(id);
                }
            }
        }
        cluster
    }
}
