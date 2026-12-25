//! Finds items by place, layer and net.

use crate::hash::FastMap;
use crate::item::{Layers, Net};
use crate::world::ItemId;
use ecad_geom::Rect;
use ecad_shape::Tree;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
struct Entry {
    bounds: Rect,
    layers: Layers,
    net: Net,
    id: ItemId,
}

/// Items sorted into trees, one for each layer and one for those on several layers.
#[derive(Debug, Default)]
struct Sorted {
    trees: Vec<(Tree, Vec<(ItemId, Layers)>)>,
}

/// A branch has few items, which are looked at one after another. Those of the board are in
/// trees, except for the latest.
#[derive(Clone, Debug, Default)]
pub struct Index {
    entries: Vec<Entry>,
    /// This can still have items that were removed.
    sorted: Option<Arc<Sorted>>,
    /// All sorted items of each net.
    nets: FastMap<Net, Vec<ItemId>>,
}

/// So many new items are not sorted in yet.
const FEW: usize = 256;

impl Index {
    pub fn add(&mut self, id: ItemId, bounds: Rect, layers: Layers, net: Net) {
        self.entries.push(Entry { bounds, layers, net, id });
    }

    pub fn remove(&mut self, id: ItemId) {
        if let Some(i) = self.entries.iter().rposition(|e| e.id == id) {
            self.entries.swap_remove(i);
        }
    }

    /// The items that are not in the trees, by age.
    pub fn added(&self) -> Vec<ItemId> {
        let mut ids: Vec<ItemId> = self.entries.iter().map(|e| e.id).collect();
        ids.sort_unstable();
        ids
    }

    /// The items of a net, perhaps with some that were removed.
    pub fn in_net(&self, net: Net) -> impl Iterator<Item = ItemId> + '_ {
        let sorted = self.nets.get(&net).into_iter().flatten().copied();
        self.entries.iter().filter(move |e| e.net == net).map(|e| e.id).chain(sorted)
    }

    /// Sorts new items into the trees, if there are many. `find` gives the place of those that
    /// still exist.
    pub fn build(&mut self, find: impl Fn(ItemId) -> Option<(Rect, Layers)>) {
        if self.entries.len() < FEW {
            return;
        }
        for e in &self.entries {
            self.nets.entry(e.net).or_default().push(e.id);
        }
        let old = self.sorted.take();
        let old = old.iter().flat_map(|s| &s.trees).flat_map(|t| &t.1).map(|i| i.0);
        let ids: Vec<ItemId> = old.chain(self.entries.drain(..).map(|e| e.id)).collect();
        let mut boxes: Vec<Vec<Rect>> = vec![Vec::new()];
        let mut lists: Vec<Vec<(ItemId, Layers)>> = vec![Vec::new()];
        for id in ids {
            let Some((bounds, layers)) = find(id) else { continue };
            let group = if layers.is_several() { 0 } else { layers.start.max(0) as usize + 1 };
            if boxes.len() <= group {
                boxes.resize_with(group + 1, Vec::new);
                lists.resize_with(group + 1, Vec::new);
            }
            boxes[group].push(bounds);
            lists[group].push((id, layers));
        }
        for ids in self.nets.values_mut() {
            ids.retain(|&id| find(id).is_some());
        }
        let trees = boxes.iter().map(|b| Tree::new(b)).zip(lists).collect();
        self.sorted = Some(Arc::new(Sorted { trees }));
    }

    /// Calls `f` with each item that touches a box on any of the layers, until it returns
    /// false. Gives false if it did.
    pub fn visit(&self, near: &Rect, layers: Layers, mut f: impl FnMut(ItemId) -> bool) -> bool {
        for e in &self.entries {
            if e.bounds.touches(near) && e.layers.touch(layers) && !f(e.id) {
                return false;
            }
        }
        let Some(sorted) = &self.sorted else { return true };
        let mut go_on = true;
        for (i, (tree, ids)) in sorted.trees.iter().enumerate() {
            if i > 0 && !layers.has(i as i16 - 1) {
                continue;
            }
            tree.visit(near, |n| {
                let (id, on) = ids[n];
                go_on = !on.touch(layers) || f(id);
                go_on
            });
            if !go_on {
                break;
            }
        }
        go_on
    }
}
