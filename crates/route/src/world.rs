//! The items the router works on, and branches of the board to try changes in.
//!
//! The first node holds the board. A branch only holds what was added to it and what it hides
//! from the board, so it is cheap to make and to throw away.

use crate::chain::Chain;
use crate::cluster::Neighbours;
use crate::hash::FastMap;
use crate::index::Index;
use crate::item::{HEAD, Item, Kinds, LOCKED, Layers, Net, Origin, Thing, VIOLATION};
use crate::line::{Line, LineVia};
use crate::seg::seg;
use ecad_geom::{self as geom, Nm, Pt, Rect};
use ecad_shape::{ArcLine, Shape};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::Arc;

/// An item in the world, or the hole in it. They are ordered by age, which is the upper half of
/// the number. The lower half is twice the place in the store. It is odd for the hole.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub struct ItemId(u64);

impl ItemId {
    fn new(age: u32, index: u32) -> ItemId {
        ItemId(((age as u64) << 32) | (2 * index as u64))
    }

    fn age(self) -> u32 {
        (self.0 >> 32) as u32
    }

    fn index(self) -> usize {
        self.0 as u32 as usize / 2
    }

    pub fn is_hole(self) -> bool {
        self.0 % 2 == 1
    }

    pub fn hole(self) -> ItemId {
        ItemId(self.0 | 1)
    }

    /// The item, if this is its hole.
    pub fn whole(self) -> ItemId {
        ItemId(self.0 & !1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NodeId(u32);

/// The board itself.
pub const ROOT: NodeId = NodeId(0);

#[derive(Debug)]
struct Slot {
    age: u32,
    /// The node that the item was added to. None if it was removed there.
    owner: Option<NodeId>,
    item: Item,
}

/// A place where tracks, vias and pads of one net meet.
#[derive(Clone, PartialEq, Debug)]
pub struct Joint {
    pub pos: Pt,
    pub net: Net,
    pub layers: Layers,
    pub links: Vec<ItemId>,
    /// Lines end here even if only two tracks meet.
    pub locked: bool,
}

type Place = (Pt, Net);

#[derive(Clone, Debug, Default)]
struct Node {
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    /// On a branch: the places that differ from the board. The latest joint of a place comes
    /// first.
    joints: FastMap<Place, Vec<Joint>>,
    /// What a branch takes away from the board.
    hidden: BTreeSet<ItemId>,
    index: Index,
}

/// Answers what may be how close to what.
pub trait Rules {
    /// The distance two things must keep. Negative if they may touch.
    fn clearance(&self, a: &Thing, b: &Thing, with_epsilon: bool) -> Nm;

    /// Whether `other` may touch `tie`, part of a footprint that connects nets, at a point.
    fn is_tied(&self, _tie: &Thing, _other: &Thing, _at: Pt) -> bool {
        false
    }

    /// Whether a track is on copper of its net that is no pad or track.
    fn touches_zone(&self, _track: &Thing) -> bool {
        false
    }

    /// Finds the pieces of poured copper of a net that something touches. Each has its own number.
    fn islands(&self, _net: Net, _shape: &Shape, _layer: i16, _out: &mut Vec<u32>) {}

    /// Whether a point is in an area of another net.
    fn is_plane(&self, _net: Net, _at: Pt, _layer: i16) -> bool {
        false
    }

    /// The diameter and the drill of a new via. None if there can be none.
    fn via_size(&self, _net: Net) -> Option<(Nm, Nm)> {
        None
    }

    /// Whether rules ask for distances that also count within a net.
    fn has_physical(&self) -> bool {
        false
    }

    /// The nets of the differential pair that a net belongs to, the positive one first.
    fn pair(&self, _net: Net) -> Option<[Net; 2]> {
        None
    }

    /// Makes these nets pairs, too, unless they are in one already.
    fn add_pairs(&mut self, _pairs: &[[Net; 2]]) {}

    /// The least width of a track there.
    fn least_width(&self, _net: Net, _at: Pt, _layer: i16) -> Nm {
        0
    }
}

/// Which things may be reported as in the way.
pub type Filter<'a> = &'a dyn Fn(ItemId, &Thing) -> bool;

/// Another clearance than the one from the rules.
pub type Override<'a> = &'a dyn Fn(&Thing, &Thing) -> Option<Nm>;

/// How to search for things in the way.
#[derive(Clone, Copy)]
pub struct Search<'a> {
    /// Leave out what has the same net.
    pub other_nets_only: bool,
    /// How far two tracks may intrude because outlines are rounded.
    pub rounding: Nm,
    /// Stop after this many.
    pub limit: Option<usize>,
    /// With a limit, report what was placed first. This takes a little longer.
    pub oldest: bool,
    pub kinds: Kinds,
    pub with_epsilon: bool,
    pub filter: Option<Filter<'a>>,
    /// Asked for a clearance other than the one from the rules.
    pub clearance: Option<Override<'a>>,
    /// Leave out what is on the board itself, and only look at what a branch added.
    pub only_branch: bool,
    /// Use that clearance also where things may touch.
    pub override_exempt: bool,
}

impl Default for Search<'_> {
    fn default() -> Self {
        Search {
            other_nets_only: true,
            rounding: 0,
            limit: None,
            oldest: false,
            kinds: Kinds::ANY,
            with_epsilon: true,
            filter: None,
            clearance: None,
            only_branch: false,
            override_exempt: false,
        }
    }
}

impl Search<'_> {
    pub fn any(kinds: Kinds) -> Search<'static> {
        Search { limit: Some(1), kinds, ..Search::default() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Obstacle {
    /// Which part of the searched thing is in the way.
    part: u8,
    pub item: ItemId,
    pub clearance: Nm,
    /// Where a line first meets the outline around it, and how far along the line that is.
    pub at: Pt,
    pub distance: Nm,
}

impl Obstacle {
    /// Whether it is in the way of the hole of what was searched for.
    pub fn is_of_hole(&self) -> bool {
        self.part == HOLE
    }
}

struct Found<'a> {
    search: &'a Search<'a>,
    /// Added to the part numbers. Temporary things come after placed ones.
    part: u8,
    all: Vec<Obstacle>,
}

/// Placed things come before their holes, temporary ones after.
const PLACED: u8 = 0;
const HOLE: u8 = 1;
const TEMPORARY: u8 = 2;

type HullKey = (ItemId, Nm, Nm, i16);

/// What was nearer than the rules want before any branch changed the board.
#[derive(Default)]
struct Start {
    ids: FastMap<u64, ItemId>,
    /// By the number of a thing and by nets that are near it.
    gaps: FastMap<(u64, Net), Option<Nm>>,
}

pub struct World<'a> {
    slots: Vec<Option<Slot>>,
    free: Vec<u32>,
    next_age: u32,
    nodes: Vec<Option<Box<Node>>>,
    /// Items that were removed from the branch they were added to. Lines may still refer to them.
    garbage: Vec<ItemId>,
    /// What branches that became part of the board have changed.
    lost: BTreeSet<Origin>,
    new: BTreeSet<ItemId>,
    /// What the world was filled with and is no longer there.
    gone: Vec<Item>,
    /// The largest distance that has to be searched.
    pub max_clearance: Nm,
    pub rules: Box<dyn Rules + Send + 'a>,
    /// Places at the edge of the board where copper may cross it.
    pub edge_gaps: Vec<Shape>,
    /// Outlines follow the box around an item, for tracks that only turn by 90 degrees.
    pub square_hulls: bool,
    hulls: RefCell<FastMap<HullKey, Arc<Chain>>>,
    start: RefCell<Start>,
    pub neighbours: RefCell<Neighbours>,
}

impl<'a> World<'a> {
    pub fn new(rules: Box<dyn Rules + Send + 'a>, max_clearance: Nm) -> World<'a> {
        World {
            slots: Vec::new(),
            free: Vec::new(),
            next_age: 0,
            nodes: vec![Some(Box::default())],
            garbage: Vec::new(),
            lost: BTreeSet::new(),
            new: BTreeSet::new(),
            gone: Vec::new(),
            max_clearance,
            rules,
            edge_gaps: Vec::new(),
            square_hulls: false,
            hulls: RefCell::default(),
            start: RefCell::default(),
            neighbours: RefCell::default(),
        }
    }

    fn slot(&self, id: ItemId) -> Option<&Slot> {
        self.slots.get(id.index())?.as_ref().filter(|s| s.age == id.age())
    }

    fn slot_mut(&mut self, id: ItemId) -> Option<&mut Slot> {
        self.slots.get_mut(id.index())?.as_mut().filter(|s| s.age == id.age())
    }

    /// How many branches a branch is away from the board. None for an item that was removed.
    pub fn depth_of(&self, id: ItemId) -> Option<usize> {
        self.owner(id).map(|node| self.depth(node))
    }

    pub fn depth(&self, node: NodeId) -> usize {
        std::iter::successors(self.parent(node), |&n| self.parent(n)).count()
    }

    pub fn exists(&self, id: ItemId) -> bool {
        self.slot(id).is_some()
    }

    /// Whether a branch shows something.
    pub fn shows(&self, node: NodeId, id: ItemId) -> bool {
        match self.owner(id) {
            None => false,
            Some(ROOT) => !self.is_hidden(node, id),
            Some(_) => {
                let item = self.item(id);
                let near = item.shape_on(item.layers.start).bounds();
                let mut is_there = false;
                self.node(node).index.visit(&near, item.layers, |found| {
                    is_there |= found == id;
                    !is_there
                });
                is_there
            }
        }
    }

    /// The item, also if the number stands for its hole.
    pub fn item(&self, id: ItemId) -> &Item {
        match self.slot(id) {
            Some(slot) => &slot.item,
            None => panic!("the item was thrown away"),
        }
    }

    pub fn item_mut(&mut self, id: ItemId) -> &mut Item {
        match self.slot_mut(id) {
            Some(slot) => &mut slot.item,
            None => panic!("the item was thrown away"),
        }
    }

    pub fn thing(&self, id: ItemId) -> Thing<'_> {
        let item = self.item(id);
        match id.is_hole() {
            true => Thing { item, hole: item.hole.as_ref() },
            false => item.into(),
        }
    }

    pub fn kind(&self, id: ItemId) -> Kinds {
        if id.is_hole() { Kinds::HOLE } else { self.item(id).kind }
    }

    pub fn owner(&self, id: ItemId) -> Option<NodeId> {
        self.slot(id)?.owner
    }

    fn node(&self, id: NodeId) -> &Node {
        match self.nodes.get(id.0 as usize) {
            Some(Some(node)) => node,
            _ => panic!("the branch was thrown away"),
        }
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node {
        match self.nodes.get_mut(id.0 as usize) {
            Some(Some(node)) => node,
            _ => panic!("the branch was thrown away"),
        }
    }

    pub fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.node(node).parent
    }

    pub fn is_alive(&self, node: NodeId) -> bool {
        matches!(self.nodes.get(node.0 as usize), Some(Some(_)))
    }

    /// Makes a branch that starts out like `node`.
    pub fn branch(&mut self, node: NodeId) -> NodeId {
        let mut child = if node == ROOT { Node::default() } else { self.node(node).clone() };
        child.parent = Some(node);
        child.children.clear();
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Some(Box::new(child)));
        self.node_mut(node).children.push(id);
        id
    }

    /// The next branch will have this number.
    pub fn next_node(&self) -> usize {
        self.nodes.len()
    }

    /// Throws away all branches from a number on.
    pub fn kill_since(&mut self, first: usize) {
        for i in first..self.nodes.len() {
            let id = NodeId(i as u32);
            if self.is_alive(id) {
                self.kill(id);
            }
        }
    }

    pub fn kill_children(&mut self, node: NodeId) {
        for child in std::mem::take(&mut self.node_mut(node).children) {
            self.kill(child);
        }
    }

    /// Throws a branch away, with its own branches and all items that were added there.
    pub fn kill(&mut self, id: NodeId) {
        self.kill_children(id);
        let Some(node) = self.nodes[id.0 as usize].take() else { return };
        if let Some(Some(parent)) = node.parent.map(|p| &mut self.nodes[p.0 as usize]) {
            parent.children.retain(|&c| c != id);
        }
        for item in node.index.added() {
            if !item.is_hole() && self.owner(item) == Some(id) {
                self.drop_item(item);
            }
        }
        while self.nodes.last().is_some_and(Option::is_none) {
            self.nodes.pop();
        }
    }

    fn drop_item(&mut self, id: ItemId) {
        if self.exists(id) {
            self.slots[id.index()] = None;
            self.free.push(id.index() as u32);
        }
    }

    /// Fixes the items' place in time. Items made later come later wherever the order matters.
    fn store(&mut self, item: Item, owner: NodeId) -> ItemId {
        let age = self.next_age;
        self.next_age += 1;
        let slot = Some(Slot { age, owner: Some(owner), item });
        let index = match self.free.pop() {
            Some(index) => {
                self.slots[index as usize] = slot;
                index
            }
            None => {
                self.slots.push(slot);
                self.slots.len() as u32 - 1
            }
        };
        ItemId::new(age, index)
    }

    // Joints

    /// The joint at a point that has a layer, or none if nothing of that net is there.
    pub fn joint(&self, node: NodeId, pos: Pt, layer: i16, net: Net) -> Option<&Joint> {
        let place = (pos, net);
        let own = self.node(node).joints.get(&place);
        let all = own.or_else(|| self.node(ROOT).joints.get(&place))?;
        all.iter().find(|j| j.layers.has(layer))
    }

    /// The joint of an item at a point.
    pub fn joint_of(&self, node: NodeId, pos: Pt, item: &Item) -> Option<&Joint> {
        self.joint(node, pos, item.layers.start, item.net)
    }

    pub fn joint_of_line(&self, node: NodeId, pos: Pt, line: &Line) -> Option<&Joint> {
        self.joint(node, pos, line.layers.start, line.net)
    }

    /// The joint that covers all of `layers`. Joints it touches are joined into it.
    fn touch_joint(&mut self, node: NodeId, pos: Pt, layers: Layers, net: Net) -> &mut Joint {
        let place = (pos, net);
        if node != ROOT && !self.node(node).joints.contains_key(&place) {
            let copy = self.node(ROOT).joints.get(&place);
            let copy = copy.map(|j| j.iter().rev().cloned().collect()).unwrap_or_default();
            self.node_mut(node).joints.insert(place, copy);
        }
        let all = self.node_mut(node).joints.entry(place).or_default();
        let mut joint = Joint { pos, net, layers, links: Vec::new(), locked: false };
        while let Some(i) = all.iter().position(|j| j.layers.touch(layers)) {
            let old = all.remove(i);
            joint.layers = joint.layers.joined(old.layers);
            joint.locked |= old.locked;
            joint.links.extend(old.links);
        }
        all.insert(0, joint);
        &mut all[0]
    }

    fn link_joint(&mut self, node: NodeId, pos: Pt, layers: Layers, net: Net, item: ItemId) {
        let joint = self.touch_joint(node, pos, layers, net);
        if !joint.links.contains(&item) {
            joint.links.push(item);
        }
    }

    fn unlink_joint(&mut self, node: NodeId, pos: Pt, layers: Layers, net: Net, item: ItemId) {
        let joint = self.touch_joint(node, pos, layers, net);
        if let Some(i) = joint.links.iter().position(|&l| l == item) {
            joint.links.remove(i);
        }
        if joint.links.is_empty() {
            joint.layers = Layers::NONE;
        }
    }

    pub fn lock_joint(&mut self, node: NodeId, pos: Pt, layers: Layers, net: Net, locked: bool) {
        self.touch_joint(node, pos, layers, net).locked = locked;
    }

    /// Takes a pad or via out of its joint. What is left may fall apart into several.
    fn leave_joint(&mut self, node: NodeId, id: ItemId) {
        let (pos, net, layers) = {
            let item = self.item(id);
            (item.pos, item.net, item.layers)
        };
        let Some(joint) = self.joint(node, pos, layers.start, net) else { return };
        let links = joint.links.clone();
        let place = (pos, net);
        let joints = &mut self.node_mut(node).joints;
        if let Some(all) = joints.get_mut(&place) {
            all.retain(|j| !j.layers.touch(layers));
        }
        // The empty list hides the joints of the board.
        let is_gone = node != ROOT && joints.get(&place).is_none_or(Vec::is_empty);
        if is_gone {
            joints.insert(place, Vec::new());
        }
        for link in links {
            let layers = self.item(link).layers;
            if link != id {
                self.link_joint(node, pos, layers, net, link);
            } else if !is_gone {
                self.unlink_joint(node, pos, layers, net, link);
            }
        }
    }

    pub fn count(&self, joint: &Joint, kinds: Kinds) -> usize {
        joint.links.iter().filter(|&&l| self.kind(l).any_of(kinds)).count()
    }

    /// Whether two tracks of one width meet here, and nothing else.
    pub fn is_corner(&self, joint: &Joint, allow_locked: bool) -> bool {
        if self.count(joint, Kinds::TRACK) != 2 {
            return false;
        }
        let real = joint.links.iter().map(|&l| self.item(l));
        let mut real = real.filter(|i| joint.links.len() == 2 || !i.traits.is_virtual);
        if joint.links.len() > 2 && (!allow_locked || real.clone().any(|i| !i.is_track())) {
            return false;
        }
        let (Some(a), Some(b)) = (real.next(), real.next()) else { return false };
        (allow_locked || (!a.is_locked() && !b.is_locked())) && a.width() == b.width()
    }

    pub fn via_at(&self, joint: &Joint) -> Option<ItemId> {
        joint.links.iter().copied().find(|&l| self.kind(l) == Kinds::VIA)
    }

    /// The only other track that a line can go on with.
    fn next_track(&self, joint: &Joint, current: ItemId, allow_locked: bool) -> Option<ItemId> {
        let from = self.item(current);
        let mut other = None;
        for &link in joint.links.iter().filter(|&&l| l != current) {
            let item = self.item(link);
            if item.is_track() {
                if item.net == from.net && item.layers.touch(from.layers) {
                    if other.is_some() {
                        return None;
                    }
                    if !item.is_locked() || allow_locked {
                        other = Some(link);
                    }
                }
            } else if !(item.is_via() && item.traits.is_virtual && allow_locked) {
                return None;
            }
        }
        other
    }

    // Adding and removing

    /// Adds a pad, a track or a via.
    pub fn add(&mut self, node: NodeId, item: Item) -> ItemId {
        let id = self.store(item, node);
        self.place(node, id);
        id
    }

    fn place(&mut self, node: NodeId, id: ItemId) {
        let item = self.item(id);
        let (layers, net, pos, ends) = (item.layers, item.net, item.pos, item.ends());
        let (whole, hole) = (Thing::from(item), Thing::hole_of(item));
        let entries = [(id, Some(whole)), (id.hole(), hole)];
        let entries = entries.map(|(id, t)| t.map(|t| (id, t.bounds(), t.layers())));
        if item.is_track() {
            self.link_joint(node, ends.a, layers, net, id);
            self.link_joint(node, ends.b, layers, net, id);
        } else if item.routable || item.is_via() {
            self.link_joint(node, pos, layers, net, id);
        }
        if let Some(slot) = self.slot_mut(id) {
            slot.owner = Some(node);
        }
        if node == ROOT {
            self.neighbours.get_mut().clear();
        }
        let index = &mut self.node_mut(node).index;
        for (id, bounds, layers) in entries.into_iter().flatten() {
            index.add(id, bounds, layers, net);
        }
    }

    /// Adds a track unless there is one just like it.
    pub fn add_track(&mut self, node: NodeId, item: Item) -> Option<ItemId> {
        let ends = item.ends();
        if (item.kind == Kinds::SEGMENT && ends.a == ends.b)
            || self.same_track(node, item.kind, ends.a, ends.b, item.layers, item.net).is_some()
        {
            return None;
        }
        Some(self.add(node, item))
    }

    fn same_track(
        &self,
        node: NodeId,
        kind: Kinds,
        a: Pt,
        b: Pt,
        layers: Layers,
        net: Net,
    ) -> Option<ItemId> {
        let joint = self.joint(node, a, layers.start, net)?;
        joint.links.iter().copied().find(|&l| {
            let item = self.item(l);
            let ends = item.ends();
            item.kind == kind
                && item.layers.start == layers.start
                && (ends == seg(a, b) || ends == seg(b, a))
        })
    }

    /// Adds the tracks of a line and links them to it. Where the same track exists already, that
    /// is linked, unless `allow_same`.
    pub fn add_line(&mut self, node: NodeId, line: &mut Line, allow_same: bool) {
        for track in line.tracks() {
            let ends = track.ends();
            let same = || self.same_track(node, track.kind, ends.a, ends.b, line.layers, line.net);
            let same = if allow_same { None } else { same() };
            line.link(same.unwrap_or_else(|| self.add(node, track)));
        }
    }

    pub fn remove(&mut self, node: NodeId, id: ItemId) {
        if id.is_hole() {
            return;
        }
        let item = self.item(id);
        if item.is_track() {
            let (ends, layers, net) = (item.ends(), item.layers, item.net);
            self.unlink_joint(node, ends.a, layers, net, id);
            self.unlink_joint(node, ends.b, layers, net, id);
        } else if item.routable || item.is_via() {
            self.leave_joint(node, id);
        }
        let has_hole = self.item(id).hole.is_some();
        let owner = self.owner(id);
        if node == ROOT {
            self.neighbours.get_mut().clear();
        }
        let entry = self.node_mut(node);
        if node != ROOT && owner == Some(ROOT) {
            entry.hidden.insert(id);
            if has_hole {
                entry.hidden.insert(id.hole());
            }
        } else {
            entry.index.remove(id);
            entry.index.remove(id.hole());
        }
        if owner == Some(node) {
            if let Some(slot) = self.slot_mut(id) {
                slot.owner = None;
            }
            self.garbage.push(id);
        }
    }

    pub fn remove_line(&mut self, node: NodeId, line: &mut Line) {
        for id in std::mem::take(&mut line.links) {
            self.remove(node, id);
        }
    }

    pub fn replace(&mut self, node: NodeId, old: ItemId, new: Item) -> ItemId {
        self.remove(node, old);
        self.add(node, new)
    }

    pub fn replace_line(&mut self, node: NodeId, old: &mut Line, new: &mut Line, allow_same: bool) {
        self.remove_line(node, old);
        self.add_line(node, new, allow_same);
    }

    /// What a branch takes away from the board and what it adds. Both by age.
    pub fn changes(&self, node: NodeId) -> (Vec<ItemId>, Vec<ItemId>) {
        if node == ROOT {
            return Default::default();
        }
        let node = self.node(node);
        (node.hidden.iter().copied().collect(), node.index.added())
    }

    /// How a branch differs from what the world was filled with: the things that lost a part,
    /// and all that is new, by age.
    pub fn since_start(&self, node: NodeId) -> (BTreeSet<Origin>, BTreeSet<ItemId>) {
        let (hidden, added) = self.changes(node);
        let (mut lost, mut new) = (self.lost.clone(), self.new.clone());
        for id in hidden.into_iter().filter(|id| !id.is_hole()) {
            lost.extend(self.item(id).parent);
            new.remove(&id);
        }
        new.extend(added.into_iter().filter(|id| !id.is_hole()));
        (lost, new)
    }

    /// Makes the changes of a branch to the board. All branches are thrown away.
    pub fn commit(&mut self, node: NodeId) {
        if node == ROOT {
            return;
        }
        let (hidden, added) = self.changes(node);
        let is_first = |id: &&ItemId| !id.is_hole() && !self.new.contains(id);
        let gone: Vec<Item> =
            hidden.iter().filter(is_first).map(|&id| self.item(id).clone()).collect();
        self.gone.extend(gone);
        (self.lost, self.new) = self.since_start(node);
        for id in hidden {
            self.remove(ROOT, id);
        }
        for id in added.into_iter().filter(|id| !id.is_hole()) {
            let item = self.item_mut(id);
            item.rank = -1;
            item.marker = 0;
            self.place(ROOT, id);
        }
        self.settle();
    }

    /// Whether nothing has become part of the board since the world was filled.
    pub fn is_untouched(&self) -> bool {
        self.new.is_empty() && self.gone.is_empty()
    }

    /// Goes back to what the world was filled with.
    pub fn start_over(&mut self) {
        for id in std::mem::take(&mut self.new) {
            self.remove(ROOT, id);
        }
        for item in std::mem::take(&mut self.gone) {
            self.add(ROOT, item);
        }
        self.lost.clear();
        self.settle();
    }

    fn settle(&mut self) {
        self.kill_children(ROOT);
        for id in std::mem::take(&mut self.garbage) {
            if self.owner(id) != Some(ROOT) {
                self.drop_item(id);
            }
        }
        self.hulls.get_mut().clear();
        *self.start.get_mut() = Start::default();
        self.tidy();
    }

    /// Sorts the board's items for a fast search. To be called after many were added.
    pub fn tidy(&mut self) {
        let mut index = std::mem::take(&mut self.node_mut(ROOT).index);
        index.build(|id| {
            let slot = self.slot(id).filter(|s| s.owner == Some(ROOT))?;
            let thing = match id.is_hole() {
                true => Thing::hole_of(&slot.item)?,
                false => (&slot.item).into(),
            };
            Some((thing.bounds(), thing.layers()))
        });
        self.node_mut(ROOT).index = index;
    }

    /// Everything of a net, by age.
    pub fn in_net(&self, node: NodeId, net: Net, kinds: Kinds) -> Vec<ItemId> {
        let is_wanted = |id: &ItemId| self.kind(*id).any_of(kinds) && self.item(*id).routable;
        let own = self.node(node);
        let mut found: Vec<ItemId> = own.index.in_net(net).filter(is_wanted).collect();
        if node != ROOT {
            let root = self.node(ROOT).index.in_net(net);
            found.extend(root.filter(|id| !own.hidden.contains(id)).filter(is_wanted));
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// What a branch shows in place of an item: itself, or the part of a cut track that is
    /// nearest to `at`.
    pub fn shown(&self, node: NodeId, id: ItemId, at: Pt) -> Option<ItemId> {
        let item = self.slot(id).map(|s| &s.item)?;
        if !self.is_hidden(node, id) {
            return Some(id);
        }
        let parts = self.in_net(node, item.net, Kinds::ANY).into_iter();
        let parts = parts.filter(|&p| item.parent.is_some() && self.item(p).parent == item.parent);
        parts.min_by_key(|&p| self.item(p).ends().distance_sq_to(at))
    }

    /// The items on the board that belong to one thing.
    pub fn of_origin(&self, origin: Origin) -> Vec<ItemId> {
        let is_it = |id: &ItemId| self.item(*id).parent == Some(origin);
        let mut ids: Vec<ItemId> = self.placed().filter(is_it).collect();
        ids.sort_unstable();
        ids
    }

    /// All pads, tracks and vias on the board.
    pub fn placed(&self) -> impl Iterator<Item = ItemId> + '_ {
        self.slots.iter().enumerate().filter_map(|(i, slot)| {
            let slot = slot.as_ref().filter(|s| s.owner == Some(ROOT))?;
            Some(ItemId::new(slot.age, i as u32))
        })
    }

    pub fn clear_ranks(&mut self, node: NodeId) {
        for id in self.node(node).index.added() {
            let item = self.item_mut(id);
            item.rank = -1;
            item.marker &= !(HEAD | VIOLATION);
        }
    }

    // Lines

    pub fn via_of<'b>(&'b self, line: &'b Line) -> Option<&'b Item> {
        match line.via.as_ref()? {
            LineVia::New(via) => Some(via),
            LineVia::Placed(id) => Some(self.item(*id)),
        }
    }

    pub fn rank(&self, line: &Line) -> i32 {
        line.links.iter().map(|&l| self.item(l).rank).min().unwrap_or(line.rank)
    }

    pub fn set_rank(&mut self, line: &mut Line, rank: i32) {
        line.rank = rank;
        for &id in &line.links {
            self.item_mut(id).rank = rank;
        }
    }

    pub fn has_locked(&self, line: &Line) -> bool {
        line.links.iter().any(|&l| self.item(l).marker & LOCKED != 0)
    }

    /// Whether a track or via is there on a branch, and was neither taken away nor changed.
    pub fn is_on(&self, node: NodeId, id: ItemId) -> bool {
        self.exists(id) && {
            let item = self.item(id);
            let joint = self.joint_of(node, item.anchor(0), item);
            joint.is_some_and(|j| j.links.contains(&id))
        }
    }

    /// A line with nothing but one track.
    pub fn item_line(&self, track: ItemId) -> Line {
        let item = self.item(track);
        let mut line = Line { width: item.width(), layers: item.layers, net: item.net, ..Line::default() };
        let ends = item.ends();
        if let Shape::Arc(arc) = &item.shape {
            line.chain.push_arc(arc);
        } else {
            line.chain = Chain::from([ends.a, ends.b]);
        }
        line
    }

    /// The line that a track is part of: all tracks up to the next pad, via or branching.
    pub fn line(&self, node: NodeId, track: ItemId) -> Line {
        self.line_with(node, track, &Along::default()).0
    }

    /// The same, with the number of the side that the track is.
    pub fn line_with(&self, node: NodeId, track: ItemId, along: &Along) -> (Line, usize) {
        let first = self.item(track);
        let mut line = Line {
            width: first.width(),
            layers: first.layers,
            net: first.net,
            source: first.source.or(first.parent),
            rank: -1,
            ..Line::default()
        };
        let (mut steps, is_ring) = self.follow(node, track, false, along);
        steps.reverse();
        if !is_ring {
            steps.extend(self.follow(node, track, true, along).0);
        }
        let mut origin = None;
        let mut before = None;
        for step in steps {
            let item = self.item(step.track);
            let arc = match &item.shape {
                Shape::Arc(arc) => Some(arc),
                _ => None,
            };
            if arc.is_none() {
                line.chain.push(step.at);
            }
            if before == Some(step.track) {
                continue;
            }
            if let Some(arc) = arc {
                let geom::Arc { start, mid, end } = arc.arc;
                line.chain.push_arc(&match step.backwards {
                    true => ArcLine::new(geom::Arc { start: end, mid, end: start }, arc.width),
                    false => *arc,
                });
            }
            line.link(step.track);
            if step.track == track && origin.is_none() {
                origin = Some(line.chain.len() - 1);
            }
            before = Some(step.track);
        }
        line.chain.drop_repeated();
        let last = line.chain.sides().saturating_sub(1);
        (line, origin.unwrap_or(0).min(last))
    }

    fn follow(&self, node: NodeId, track: ItemId, ahead: bool, along: &Along) -> (Vec<Step>, bool) {
        const MOST: usize = 8192;
        let first = self.item(track);
        let guard = first.anchor(ahead as usize);
        let mut steps = Vec::new();
        let (mut current, mut is_turned) = (track, false);
        for count in 0.. {
            let item = self.item(current);
            let p = item.anchor((ahead ^ is_turned) as usize);
            let Some(joint) = self.joint_of(node, p, item) else { break };
            let backwards =
                item.kind == Kinds::ARC && joint.pos == item.anchor(if ahead { 0 } else { 1 });
            steps.push(Step { at: joint.pos, track: current, backwards });
            if count > 0 && guard == p {
                return (steps, true);
            }
            if (along.stop_at_locks && joint.locked) || steps.len() > MOST {
                break;
            }
            let Some(next) = self.next_track(joint, current, along.follow_locked) else { break };
            let item = self.item(next);
            if along.one_width && item.width() != first.width() {
                break;
            }
            current = next;
            is_turned = joint.pos == item.anchor(ahead as usize);
        }
        (steps, false)
    }

    // Collisions

    pub fn clearance(&self, a: &Thing, b: &Thing, search: &Search) -> Nm {
        if a.is_virtual() || b.is_virtual() {
            return 0;
        }
        let ruled = self.rules.clearance(a, b, search.with_epsilon);
        match search.clearance {
            Some(f) if ruled > 0 || search.override_exempt => f(a, b).unwrap_or(ruled),
            _ => ruled,
        }
    }

    /// The distance to check for. None if the two may touch.
    fn effective_clearance(&self, item: &Thing, head: &Thing, search: &Search) -> Option<Nm> {
        let both_holes = item.is_hole() && head.is_hole();
        let is_exempt = item.net() == head.net() && head.net().is_some()
            || item.item.traits.free_pad
            || head.item.traits.free_pad;
        if search.other_nets_only && !both_holes && is_exempt && !self.rules.has_physical() {
            return None;
        }
        if let Some(is_forbidden) = item.forbids(head).or_else(|| head.forbids(item)) {
            return is_forbidden.then_some(0);
        }
        if !item.is_flashed(head.layers()) || !head.is_flashed(item.layers()) {
            return None;
        }
        Some(self.clearance(item, head, search)).filter(|&c| c >= 0)
    }

    /// The distance that rules ask for between something on the board and what is to be laid. None
    /// if the two may touch.
    pub fn gap_to(&self, item: &Thing, head: &Thing, search: &Search) -> Option<Nm> {
        self.effective_clearance(item, head, search)
    }

    /// Adds `item` to the obstacles if it is closer to `head` than allowed, also if only their
    /// holes are.
    fn collide(
        &self,
        id: ItemId,
        item: &Thing,
        head: &Thing,
        layer: i16,
        found: &mut Found,
    ) -> bool {
        if item.is_same(head) || !item.can_hit(head) {
            return false;
        }
        let search = found.search;
        let has_physical = self.rules.has_physical();
        let mut any = false;
        if !head.is_hole()
            && let Some(hole) = Thing::hole_of(head.item)
            && item.can_hit(&hole)
            && (item.is_hole() || item.net() != hole.net() || has_physical)
        {
            any |= self.collide(id, item, &hole, layer, found);
        }
        if !item.is_hole()
            && let Some(hole) = Thing::hole_of(item.item)
            && hole.can_hit(head)
        {
            any |= self.collide(id.hole(), &hole, head, layer, found);
        }
        if !item.layers().touch(head.layers()) {
            return false;
        }
        let Some(clearance) = self.effective_clearance(item, head, search) else { return any };
        let (a, b) = (item.shape(layer), head.shape(layer));
        let traits = &item.item.traits;
        let at_edge = traits.outline && !item.is_hole() || traits.bare_slot && item.is_hole();
        if at_edge || traits.net_tie {
            let Some(hit) = b.hit(a, clearance - 1) else { return any };
            if (at_edge && self.edge_gaps.iter().any(|g| g.contains(hit.at)))
                || (traits.net_tie && self.rules.is_tied(item, head, hit.at))
            {
                return false;
            }
        } else {
            let mut least = clearance;
            if let (Shape::Track { line, .. }, Shape::Track { .. }) = (a, b)
                && search.rounding > 0
                && item.kind() == Kinds::SEGMENT
                && head.kind() == Kinds::SEGMENT
                && crate::hull::is_long(line, clearance)
            {
                least = (clearance - search.rounding + 1).max(0);
            }
            if !b.touches(a, least - 1) {
                return any;
            }
        }
        let part = if head.is_hole() { HOLE } else { found.part };
        if !found.all.iter().any(|o| o.part == part && o.item == id) {
            found.all.push(Obstacle { part, item: id, clearance, at: Pt::default(), distance: 0 });
        }
        true
    }

    fn search(&self, node: NodeId, head: &Thing, found: &mut Found) {
        if head.is_virtual() {
            return;
        }
        let search = found.search;
        let near = head.bounds().grown(self.max_clearance);
        let layers = head.layers();
        let own = self.node(node);
        let mut visit = |id: ItemId, is_root: bool| -> bool {
            if is_root && self.owner(id) != Some(ROOT) {
                return true;
            }
            let item = self.item(id);
            let thing = Thing { item, hole: item.hole.as_ref().filter(|_| id.is_hole()) };
            if !thing.kind().any_of(search.kinds)
                || thing.is_same(head)
                || search.filter.is_some_and(|f| !f(id, &thing))
                || (is_root && node != ROOT && own.hidden.contains(&id))
            {
                return true;
            }
            let is_hit = if thing.is_layered() || head.is_layered() {
                let mut hit = false;
                for layer in thing.layers().shared(layers).iter() {
                    hit |= self.collide(id, &thing, head, layer, found);
                }
                hit
            } else {
                self.collide(id, &thing, head, layers.start, found)
            };
            !is_hit || search.limit.is_none_or(|n| found.all.len() < n)
        };
        let root = (node != ROOT && !search.only_branch).then(|| &self.node(ROOT).index);
        if !search.oldest {
            if own.index.visit(&near, layers, |id| visit(id, node == ROOT))
                && let Some(root) = root
            {
                root.visit(&near, layers, |id| visit(id, true));
            }
            return;
        }
        for (index, is_root) in [(Some(&own.index), node == ROOT), (root, true)] {
            let Some(index) = index else { continue };
            // KiCad goes on with the next layer after it has found something.
            let mut all_clear = true;
            for layer in layers.iter() {
                let mut ids = Vec::new();
                index.visit(&near, Layers::one(layer), |id| {
                    ids.push(id);
                    true
                });
                ids.sort_unstable();
                all_clear &= ids.into_iter().all(|id| visit(id, is_root));
            }
            if !all_clear {
                return;
            }
        }
    }

    fn sorted(found: Found) -> Vec<Obstacle> {
        let mut all = found.all;
        all.sort_by_key(|o| (o.part, o.item));
        all
    }

    /// Everything in the way of a thing.
    pub fn hits(&self, node: NodeId, head: &Thing, search: &Search) -> Vec<Obstacle> {
        self.hits_as(PLACED, node, head, search)
    }

    /// The same, but what is in the way of its hole comes first.
    pub fn hits_hole_first(&self, node: NodeId, head: &Thing, search: &Search) -> Vec<Obstacle> {
        self.hits_as(TEMPORARY, node, head, search)
    }

    fn hits_as(&self, part: u8, node: NodeId, head: &Thing, search: &Search) -> Vec<Obstacle> {
        let mut found = Found { search, part, all: Vec::new() };
        self.search(node, head, &mut found);
        World::sorted(found)
    }

    /// Everything that can matter to a track in a box, and holes.
    pub fn around(&self, node: NodeId, area: &Rect, layer: i16) -> Vec<ItemId> {
        let (area, layers) = (area.grown(self.max_clearance), Layers::one(layer));
        let own = self.node(node);
        let mut found = Vec::new();
        own.index.visit(&area, layers, |id| {
            // The board's trees can still hold some that were removed.
            if node != ROOT || self.owner(id) == Some(ROOT) {
                found.push(id);
            }
            true
        });
        if node != ROOT {
            self.node(ROOT).index.visit(&area, layers, |id| {
                if self.owner(id) == Some(ROOT) && !own.hidden.contains(&id) {
                    found.push(id);
                }
                true
            });
        }
        found
    }

    /// How near something was to a net on the board, before any branch changed it. None if it was
    /// as far away as the rules want. What touched may still come as near as it can without that.
    pub fn gap_at_start(&self, uid: u64, net: Net) -> Option<Nm> {
        if let Some(gap) = self.start.borrow().gaps.get(&(uid, net)) {
            return *gap;
        }
        if self.start.borrow().ids.is_empty() {
            let ids = self.placed().filter(|id| !id.is_hole());
            let ids = ids.map(|id| (self.item(id).uid, id)).collect();
            self.start.borrow_mut().ids = ids;
        }
        let id = self.start.borrow().ids.get(&uid).copied();
        let gap = id.and_then(|id| {
            let own = [Some(self.thing(id)), Thing::hole_of(self.item(id))];
            let is_of_net = |_: ItemId, t: &Thing| t.item.net == net;
            let near = |gap: &dyn Fn(&Thing, &Thing) -> Option<Nm>| {
                let search = Search {
                    filter: Some(&is_of_net),
                    clearance: Some(gap),
                    ..Search::any(Kinds::ANY)
                };
                let hits = own.iter().flatten().flat_map(|t| self.hits(ROOT, t, &search));
                hits.map(|h| h.clearance).max()
            };
            let mut far = near(&|_, _| None)?;
            let mut good = 1;
            while far - good > 1 {
                let middle = (good + far) / 2;
                if near(&|_, _| Some(middle)).is_some() { far = middle } else { good = middle }
            }
            Some(good)
        });
        self.start.borrow_mut().gaps.insert((uid, net), gap);
        gap
    }

    /// How far two things may be from each other instead of what the rules want, because one of
    /// them was as near as that to the net of the other one from the start.
    pub fn old_gap(&self, a: &Thing, b: &Thing, is_known: impl Fn(u64) -> bool) -> Option<Nm> {
        let gap = |a: &Thing, b: &Thing| {
            is_known(a.item.uid).then(|| self.gap_at_start(a.item.uid, b.item.net)).flatten()
        };
        match (gap(a, b), gap(b, a)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// How far a track of another net has to stay away from something. None if it may touch.
    pub fn distance_for(&self, id: ItemId, track: &Thing) -> Option<Nm> {
        let thing = self.thing(id);
        self.effective_clearance(&thing, track, &Search::default())
    }

    /// The first thing found in the way of a line, if any.
    pub fn line_hit(&self, node: NodeId, line: &Line, search: &Search) -> Option<Obstacle> {
        let tracks = line.chain.iter().map(|s| line.track(s));
        let mut hits =
            tracks.filter_map(|t| self.hits(node, &(&t).into(), search).into_iter().next());
        let hit = hits.next();
        hit.or_else(|| self.hits(node, &self.via_of(line)?.into(), search).into_iter().next())
    }

    /// Whether anything is in the way of a line.
    pub fn is_blocked(&self, node: NodeId, line: &Line) -> bool {
        self.line_hit(node, line, &Search::any(Kinds::ANY)).is_some()
    }

    /// Whether a branch has removed something that is on the board.
    pub fn is_hidden(&self, node: NodeId, id: ItemId) -> bool {
        node != ROOT && self.node(node).hidden.contains(&id)
    }

    /// The outline around a placed item. They are kept, because the same ones are needed again
    /// and again.
    pub fn hull(&self, id: ItemId, clearance: Nm, thickness: Nm, layer: i16) -> Arc<Chain> {
        let key = (id, clearance, thickness, layer);
        if let Some(hull) = self.hulls.borrow().get(&key) {
            return hull.clone();
        }
        let hull = Arc::new(self.thing(id).hull(clearance, thickness, layer));
        let mut hulls = self.hulls.borrow_mut();
        if hulls.len() > 100_000 {
            hulls.clear();
        }
        hulls.insert(key, hull.clone());
        hull
    }

    /// The same, as a line can follow it.
    pub fn walk_hull(&self, id: ItemId, clearance: Nm, thickness: Nm, layer: i16) -> Arc<Chain> {
        let hull = self.hull(id, clearance, thickness, layer);
        if self.square_hulls { Arc::new(crate::walk::boxed(&hull)) } else { hull }
    }

    /// Whether two things are too close to each other, looking at one layer.
    pub fn things_meet(&self, a: &Thing, b: &Thing, layer: i16) -> bool {
        let search = Search { with_epsilon: false, ..Search::default() };
        let mut found = Found { search: &search, part: PLACED, all: Vec::new() };
        self.collide(ItemId::default(), a, b, layer, &mut found)
    }

    /// Whether a line is too close to a thing.
    pub fn line_meets(&self, line: &Line, thing: &Thing, search: &Search) -> bool {
        let mut any = false;
        let layer = line.layer();
        if let Some(via) = self.via_of(line) {
            let mut found = Found { search, part: PLACED, all: Vec::new() };
            any |= self.collide(ItemId::default(), &via.into(), thing, layer, &mut found);
        }
        if !thing.is_hole()
            && let Some(hole) = Thing::hole_of(thing.item)
        {
            any |= self.line_meets(line, &hole, search);
        }
        if !line.layers.touch(thing.layers()) {
            return false;
        }
        let whole = line.as_item();
        let clearance = self.effective_clearance(&(&whole).into(), thing, search);
        let gap = |c: Nm| c + line.width / 2 - 1;
        any || clearance.is_some_and(|c| line.chain.touches(thing.shape(layer), gap(c)))
    }

    /// Whether two lines are too close to each other.
    pub fn lines_meet(&self, a: &Line, b: &Line) -> bool {
        self.do_lines_meet(a, b, &Search { with_epsilon: false, ..Search::default() })
    }

    /// The same, but a few nanometres of rounding don't count.
    pub fn lines_clash(&self, a: &Line, b: &Line) -> bool {
        self.do_lines_meet(a, b, &Search::default())
    }

    fn do_lines_meet(&self, a: &Line, b: &Line, search: &Search) -> bool {
        let meets = |line, other| {
            self.via_of(other).is_some_and(|via| self.line_meets(line, &via.into(), search))
        };
        let any = meets(b, a) | meets(a, b);
        if !a.layers.touch(b.layers) {
            return false;
        }
        let (x, y) = (a.as_item(), b.as_item());
        let clearance = self.effective_clearance(&(&x).into(), &(&y).into(), search);
        let gap = |c: Nm| c + a.width / 2 + b.width / 2 - 1;
        any || clearance.is_some_and(|c| a.chain.is_near(&b.chain, gap(c)))
    }

    /// The first thing that a line runs into, seen from its start.
    pub fn nearest_hit(&self, node: NodeId, line: &Line, search: &Search) -> Option<Obstacle> {
        let mut found = Found { search, part: TEMPORARY, all: Vec::new() };
        for s in line.chain.iter() {
            self.search(node, &(&line.track(s)).into(), &mut found);
        }
        let via = self.via_of(line);
        if let Some(via) = via {
            found.part = PLACED;
            self.search(node, &via.into(), &mut found);
        }
        let all = World::sorted(found);
        let whole = line.as_item();
        let layer = line.layer();
        let mut best: Option<Obstacle> = None;
        let mut done: Vec<ItemId> = Vec::with_capacity(all.len());
        for &obstacle in &all {
            // A thing can be in the way of both the tracks and the via.
            if done.contains(&obstacle.item) {
                continue;
            }
            done.push(obstacle.item);
            let thing = self.thing(obstacle.item);
            let mut nearest: Option<(Nm, Pt)> = None;
            let heads =
                [(Some(&whole), line.width / 2), (via, via.map_or(0, |v| v.diameter(layer) / 2))];
            for (head, half) in heads {
                let Some(head) = head else { continue };
                let clearance = self.clearance(&thing, &head.into(), search) + half;
                let hull = self.walk_hull(obstacle.item, clearance, 0, layer);
                for c in crate::hull::meet_hull(&hull, &line.chain) {
                    let distance = line.chain.length_to(c.at, Some(c.theirs)).unwrap_or(-1);
                    if nearest.is_none_or(|n| distance < n.0) {
                        nearest = Some((distance, c.at));
                    }
                }
            }
            if let Some((distance, at)) = nearest
                && best.is_none_or(|b| distance < b.distance)
            {
                best = Some(Obstacle { at, distance, ..obstacle });
                if distance == 0 {
                    break;
                }
            }
        }
        best.or(all.first().copied())
    }

    /// Everything a point lies on, by age.
    pub fn at_point(&self, node: NodeId, p: Pt) -> Vec<ItemId> {
        let near = Rect { min: p, max: p };
        let mut found = Vec::new();
        let own = self.node(node);
        for (from, is_root) in [(node, node == ROOT), (ROOT, true)] {
            self.node(from).index.visit(&near, Layers::ALL, |id| {
                let is_there = !is_root || self.owner(id) == Some(ROOT);
                if is_there && !own.hidden.contains(&id) && self.thing(id).shape(0).contains(p) {
                    found.push(id);
                }
                true
            });
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The things of the same net with copper that touches something.
    pub fn touching(&self, node: NodeId, item: &Item) -> Vec<ItemId> {
        let near = item.layers.iter().fold(Rect::EMPTY, |r, l| r.union(item.shape_on(l).bounds()));
        let mut found = Vec::new();
        let own = self.node(node);
        for (from, is_root) in [(node, node == ROOT), (ROOT, true)] {

            self.node(from).index.visit(&near, item.layers, |id| {
                let is_there = !is_root || self.owner(id) == Some(ROOT);
                if id.is_hole() || !is_there || own.hidden.contains(&id) {
                    return true;
                }
                let other = self.item(id);
                let mut shared = item.layers.shared(other.layers).iter();
                if other.net == item.net
                    && !std::ptr::eq(other, item)
                    && shared.any(|l| item.shape_on(l).touches(other.shape_on(l), 0))
                {
                    found.push(id);
                }
                true
            });
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// Marks where tracks of different width or more than two of them meet, so that nobody takes
    /// such a place for the corner of a line.
    pub fn mark_junctions(&mut self) {
        const MARGIN: Nm = 10;
        let mut vias = Vec::new();
        for joint in self.node(ROOT).joints.values().flatten() {
            if joint.layers.is_several() {
                continue;
            }
            let is_free = self.count(joint, Kinds::VIA.or(Kinds::SOLID)) == 0;
            let links = joint.links.iter().map(|&l| self.item(l));
            let tracks: Vec<&Item> = links.filter(|i| i.is_track()).collect();
            let size = tracks.iter().map(|t| t.width()).max().unwrap_or(-1) + 2 * MARGIN;
            let locked = tracks.iter().rfind(|t| t.is_locked());
            let mut straight = tracks.iter().filter(|t| t.kind == Kinds::SEGMENT);
            let first = straight.next().map(|t| (t.width(), t.traits.mask));
            let differs = straight.any(|t| Some((t.width(), t.traits.mask)) != first);
            let layer = joint.layers.start;
            if is_free && (differs || tracks.len() >= 3 || locked.is_some()) {
                vias.push((joint.pos, layer, size, joint.net));
            }
            if let Some(locked) = locked {
                let ends = locked.ends();
                let other = if ends.a == joint.pos { ends.b } else { ends.a };
                vias.push((other, layer, size, joint.net));
            }
        }
        vias.sort_unstable();
        for (pos, layer, size, net) in vias {
            self.add(ROOT, Item::virtual_via(pos, layer, size, net));
        }
    }
}

/// How far to follow the tracks of a line.
#[derive(Clone, Copy, Default, Debug)]
pub struct Along {
    pub stop_at_locks: bool,
    pub follow_locked: bool,
    pub one_width: bool,
}

struct Step {
    at: Pt,
    track: ItemId,
    /// An arc that is passed from its end to its start.
    backwards: bool,
}
