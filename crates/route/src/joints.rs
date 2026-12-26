//! What is joined to what: tracks, vias and pads that touch, and the poured copper they are on.

use crate::item::{Item, Kinds, Net, Thing};
use crate::world::{ItemId, NodeId, ROOT, Search, World};
use ecad_geom::{Nm, Pt};
use ecad_shape::Shape;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// One piece of poured copper.
pub type Island = u32;

/// Things with the pieces of poured copper that they are on.
type OnCopper = Vec<(ItemId, Vec<Island>)>;

/// Things of one net that are joined.
pub struct Cluster {
    pub items: Vec<ItemId>,
    /// The first pad that was found.
    pub pad: Option<ItemId>,
    /// The poured copper they are on. What else is on it is not among the things.
    pub islands: Vec<Island>,
}

#[derive(Clone, Debug, Default)]
pub struct Joints {
    /// How many copper layers there are.
    pub layers: i16,
    /// What is on poured copper on the board as it was, for each net.
    known: RefCell<HashMap<Net, Arc<OnCopper>>>,
}

impl Joints {
    pub fn new(layers: i16) -> Joints {
        Joints { layers, known: RefCell::default() }
    }

    /// The poured copper that something is on.
    pub fn islands_at(&self, world: &World, item: &Item) -> Vec<Island> {
        let mut out = Vec::new();
        for layer in item.layers.iter().filter(|&l| l < self.layers) {
            world.rules.islands(item.net, item.shape_on(layer), layer, &mut out);
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Everything of a net that is on poured copper.
    fn on_copper(&self, world: &World, node: NodeId, net: Net) -> OnCopper {
        let look_up = |ids: Vec<ItemId>| -> OnCopper {
            let ids = ids.into_iter().filter(|&id| !id.is_hole() && is_joining(world.item(id)));
            let all = ids.map(|id| (id, self.islands_at(world, world.item(id))));
            all.filter(|(_, islands)| !islands.is_empty()).collect()
        };
        let known = self.known.borrow().get(&net).cloned();
        let old = known.unwrap_or_else(|| {
            let all = Arc::new(look_up(world.in_net(ROOT, net, Kinds::ANY)));
            self.known.borrow_mut().insert(net, all.clone());
            all
        });
        let (gone, new) = world.changes(node);
        let gone: HashSet<ItemId> = gone.into_iter().collect();
        let stays = old.iter().filter(|(id, _)| !gone.contains(id)).cloned();
        let new = new.into_iter().filter(|&id| world.item(id).net == net).collect();
        stays.chain(look_up(new)).collect()
    }

    /// The poured copper that is joined to some of it by single things such as vias.
    pub fn linked(&self, world: &World, node: NodeId, net: Net, from: &[Island]) -> Vec<Island> {
        let mut out = from.to_vec();
        if from.is_empty() {
            return out;
        }
        let mut all = self.on_copper(world, node, net);
        all.retain(|(_, islands)| islands.len() > 1);
        loop {
            let before = out.len();
            all.retain(|(_, islands)| {
                let is_linked = islands.iter().any(|i| out.contains(i));
                if is_linked {
                    let new: Vec<Island> =
                        islands.iter().copied().filter(|i| !out.contains(i)).collect();
                    out.extend(new);
                }
                !is_linked
            });
            if out.len() == before {
                return out;
            }
        }
    }

    /// What is joined to some things, or as far as the first so many pads.
    pub fn cluster(&self, world: &World, node: NodeId, from: &[ItemId], pads: usize) -> Cluster {
        self.spread(world, node, from, pads, None, true)
    }

    /// The same with everything that is only joined by way of poured copper, starting at some
    /// things and pieces of copper.
    pub fn whole(
        &self,
        world: &World,
        node: NodeId,
        net: Net,
        from: &[ItemId],
        islands: &[Island],
    ) -> Cluster {
        let on_copper = self.on_copper(world, node, net);
        self.spread(world, node, from, usize::MAX, Some((islands, on_copper)), true)
    }

    fn spread(
        &self,
        world: &World,
        node: NodeId,
        from: &[ItemId],
        pads: usize,
        mut copper: Option<(&[Island], OnCopper)>,
        goes_through_pads: bool,
    ) -> Cluster {
        const MOST: usize = 20_000;
        let mut out = Cluster { items: from.to_vec(), pad: None, islands: Vec::new() };
        let mut seen: HashSet<ItemId> = from.iter().copied().collect();
        let (mut found, mut next) = (0, 0);
        let touching = |_: &Thing, _: &Thing| Some(1);
        let mut new: Vec<Island> = copper.as_ref().map_or(Vec::new(), |c| c.0.to_vec());
        loop {
            new.retain(|i| !out.islands.contains(i));
            out.islands.extend(&new);
            if let Some((_, all)) = copper.as_mut().filter(|_| !new.is_empty()) {
                all.retain(|(id, islands)| {
                    let is_on = islands.iter().any(|i| new.contains(i));
                    if is_on && seen.insert(*id) {
                        out.items.push(*id);
                    }
                    !is_on
                });
            }
            if next >= out.items.len().min(MOST) {
                return out;
            }
            let id = out.items[next];
            next += 1;
            let item = world.item(id);
            new = self.islands_at(world, item);
            new.dedup();
            if item.kind == Kinds::SOLID {
                out.pad = out.pad.or(Some(id));
                found += 1;
            }
            if found >= pads || (pads < usize::MAX && !new.is_empty()) {
                out.islands.extend(new);
                return out;
            }
            if !goes_through_pads && item.kind == Kinds::SOLID && next > from.len() {
                continue;
            }
            let same = |other: ItemId, t: &Thing| {
                t.net() == item.net && !other.is_hole() && is_joining(t.item) && !seen.contains(&other)
            };
            let search = Search {
                other_nets_only: false,
                override_exempt: true,
                clearance: Some(&touching),
                filter: Some(&same),
                ..Search::default()
            };
            let hits = world.hits(node, &item.into(), &search);
            let mut whole: Vec<ItemId> = hits.into_iter().map(|h| h.item.whole()).collect();
            whole.retain(|&id| {
                let other = world.item(id);
                let mut shared = item.layers.shared(other.layers).iter();
                shared.any(|l| item.shape_on(l).touches(other.shape_on(l), 0))
            });
            out.items.extend(whole.into_iter().filter(|&id| seen.insert(id)));
        }
    }

    /// The width of the thinnest track that leads from some things to the next pads.
    pub fn thinnest(&self, world: &World, node: NodeId, from: &[ItemId]) -> Option<Nm> {
        let all = self.spread(world, node, from, usize::MAX, None, false).items;
        let tracks = all.into_iter().map(|id| world.item(id)).filter(|i| i.is_track());
        tracks.map(Item::width).min()
    }

    /// The poured copper of a net at a point.
    pub fn at_point(&self, world: &World, p: Pt, layer: i16, net: Net) -> Vec<Island> {
        let mut out = Vec::new();
        world.rules.islands(net, &Shape::Circle { center: p, radius: 0 }, layer, &mut out);
        out
    }
}

/// Whether a track can be joined to something.
pub fn is_joining(item: &Item) -> bool {
    (item.kind != Kinds::SOLID || item.routable) && !item.traits.is_virtual
}

/// The things of a net that have copper at a point.
pub fn here(world: &World, node: NodeId, p: Pt, layer: i16, net: Net) -> Vec<ItemId> {
    let mut all: Vec<ItemId> = world.at_point(node, p).into_iter().map(ItemId::whole).collect();
    all.sort_unstable();
    all.dedup();
    all.retain(|&id| {
        let item = world.item(id);
        is_joining(item) && item.net == net && item.layers.has(layer)
    });
    all
}

