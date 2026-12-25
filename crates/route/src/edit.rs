//! Clean-up around new tracks.

use crate::hash::FastSet;
use crate::item::{Item, Kinds};
use crate::line::Line;
use crate::optimize::{Effort, Optimizer};
use crate::seg::{Line as _, seg};
use crate::world::{Along, ItemId, Joint, NodeId, World};
use ecad_geom::{Arc, Nm, Pt};
use ecad_poly::Segment;
use ecad_shape::Shape;
use std::collections::BTreeSet;

fn covers(a: &Segment, b: &Segment) -> bool {
    if b.a == b.b { a.has(b.a) } else { a.in_line(b) && a.has(b.a) && a.has(b.b) }
}

impl World<'_> {
    /// Whether a track or arc is part of a branch, not replaced there.
    fn is_linked(&self, node: NodeId, id: ItemId) -> bool {
        let item = self.item(id);
        self.joint_of(node, item.anchor(0), item).is_some_and(|j| j.links.contains(&id))
    }

    /// Whether something ends at a point already.
    fn is_joint(&self, node: NodeId, p: Pt, item: &Item) -> bool {
        self.joint_of(node, p, item).is_some_and(|j| !j.links.is_empty())
    }

    /// Cuts a track in two, so that another one can start at `p`.
    pub fn split_track(&mut self, node: NodeId, id: ItemId, p: Pt) -> bool {
        const NEAR: Nm = 100;
        let item = self.item(id);
        let parts = match &item.shape {
            _ if self.is_joint(node, p, item) || !self.is_linked(node, id) => return false,
            Shape::Track { line, width } => {
                if line.distance_to(p) > NEAR {
                    return false;
                }
                [seg(line.a, p), seg(p, line.b)].map(|line| Shape::Track { line, width: *width })
            }
            Shape::Arc(arc) => {
                let center = arc.center;
                let clockwise = crate::chain::is_clockwise(&arc.arc);
                let Arc { start, end, .. } = arc.arc;
                [(start, p), (p, end)].map(|(a, b)| {
                    Shape::Arc(crate::chain::arc_about(center, a, b, clockwise, arc.width))
                })
            }
            _ => return false,
        };
        let parts = parts.map(|shape| Item { shape, marker: 0, ..item.clone() });
        self.remove(node, id);
        for part in parts {
            let ends = part.ends();
            if ends.a != ends.b {
                self.add(node, part);
            }
        }
        true
    }

    /// Removes new tracks that run exactly along others. They come from lines that go back the way
    /// they came.
    pub fn remove_doubles(&mut self, node: NodeId) {
        let mut seen = BTreeSet::new();
        for id in self.changes(node).1.into_iter().filter(|id| !id.is_hole()) {
            let item = self.item(id);
            let ends = item.ends();
            let key = (ends.a.min(ends.b), ends.a.max(ends.b), item.layers.start, item.width());
            if item.kind == Kinds::SEGMENT && !item.traits.is_virtual && !seen.insert(key) {
                self.remove(node, id);
            }
        }
    }

    /// Joins the parts of a new line that lie in one line, and removes ends of tracks that
    /// stick out where it covers others.
    pub fn simplify_line(&mut self, node: NodeId, latest: ItemId) {
        let added = self.changes(node).1;
        let mut useless: BTreeSet<ItemId> = BTreeSet::new();
        for id in added {
            if id.is_hole() || self.kind(id) != Kinds::SEGMENT || useless.contains(&id) {
                continue;
            }
            for end in 0..2 {
                self.find_useless(node, id, end, &mut useless);
            }
        }
        for id in useless {
            self.remove(node, id);
        }
        let along = Along { one_width: true, ..Along::default() };
        let (mut old, _) = self.line_with(node, latest, &along);
        let mut new = old.clone();
        let effort = Effort { merge_in_line: true, ..Effort::default() };
        let is_changed = Optimizer::new(self, node, effort).run(&mut new);
        new.chain.simplify(0);
        if is_changed || new.chain.len() != old.chain.len() {
            self.remove_line(node, &mut old);
            self.add_line(node, &mut new, false);
        }
    }

    fn find_useless(&self, node: NodeId, id: ItemId, end: usize, found: &mut BTreeSet<ItemId>) {
        let item = self.item(id);
        let Some(joint) = self.joint_of(node, item.anchor(end), item) else { return };
        if self.is_corner(joint, false) {
            return;
        }
        // Whether a track has one end here, and a loose one.
        let is_loose = |item: &Item| {
            let ends = [0, 1].map(|i| self.joint_of(node, item.anchor(i), item));
            let [Some(a), Some(b)] = ends else { return false };
            (a == joint && b.links.len() == 1) || (b == joint && a.links.len() == 1)
        };
        for &link in &joint.links {
            let other = self.item(link);
            if link == id
                || other.kind != Kinds::SEGMENT
                || !other.layers.touch(item.layers)
                || other.width() != item.width()
            {
                continue;
            }
            if covers(&item.ends(), &other.ends()) {
                if is_loose(other) {
                    found.insert(link);
                }
            } else if covers(&other.ends(), &item.ends()) && is_loose(item) {
                found.insert(id);
                return;
            }
        }
    }

    /// The lines from one joint to another.
    fn lines_between(&self, node: NodeId, a: &Joint, b: &Joint) -> Vec<Line> {
        let tracks = a.links.iter().filter(|&&l| self.item(l).is_track());
        let lines = tracks.map(|&l| self.line(node, l)).filter(|l| l.layers.touch(b.layers));
        let cut = lines.filter_map(|mut line| {
            let (i, j) = (line.chain.find(a.pos)?, line.chain.find(b.pos)?);
            line.clip(i.min(j), i.max(j));
            Some(line)
        });
        cut.collect()
    }

    /// Removes the tracks that a new line takes the place of. The line itself is not added.
    pub fn remove_loops(&mut self, node: NodeId, new: &Line) {
        if new.chain.sides() == 0 || new.chain.first() == new.chain.last() {
            return;
        }
        let mut new = new.clone();
        new.links.clear();
        self.add_line(node, &mut new, true);
        let mut useless: BTreeSet<ItemId> = BTreeSet::new();
        for &track in &new.links {
            let own = self.line(node, track);
            let ends = |line: &Line| {
                let joint = |p| self.joint_of_line(node, p, line);
                joint(line.chain.first()).zip(joint(line.chain.last()))
            };
            let is_ring = |(a, b): &(&Joint, &Joint)| a.pos == b.pos && a.net == b.net;
            let own_ends = ends(&own).filter(|e| !is_ring(e)).or_else(|| ends(&new));
            let Some((a, b)) = own_ends else { continue };
            for line in self.lines_between(node, a, b) {
                let is_other = !line.links.contains(&track) && line.chain.sides() > 0;
                if is_other && !line.links.iter().any(|&l| self.item(l).is_locked()) {
                    useless.extend(line.links);
                }
            }
        }
        for id in useless {
            self.remove(node, id);
        }
        self.remove_line(node, &mut new);
    }

    /// Whether a pad or via can be reached from a joint without passing `gate`.
    fn is_held(
        &self,
        node: NodeId,
        from: Option<&Joint>,
        gate: Pt,
        rule: &dyn Fn(&Item) -> bool,
    ) -> bool {
        let mut open: Vec<&Joint> = from.into_iter().collect();
        let mut seen: FastSet<(Pt, i16)> = FastSet::default();
        while let Some(joint) = open.pop() {
            if joint.pos == gate || !seen.insert((joint.pos, joint.layers.start)) {
                continue;
            }
            for item in joint.links.iter().map(|&l| self.item(l)) {
                if item.traits.is_virtual || !rule(item) {
                    continue;
                }
                if !item.is_track() {
                    return true;
                }
                let ends = [0, 1].map(|i| item.anchor(i)).into_iter().filter(|&p| p != joint.pos);
                open.extend(ends.filter_map(|p| self.joint_of(node, p, item)));
            }
        }
        false
    }

    /// When a new line ends on an old track, one part of that may no longer lead anywhere.
    /// Removes such parts.
    pub fn remove_loose_ends(&mut self, node: NodeId, target: ItemId, at: Pt) {
        if !self.exists(target) {
            return;
        }
        let old = self.item(target);
        let parent = old.parent;
        if old.kind != Kinds::SEGMENT
            || parent.is_none()
            || old.is_locked()
            || at == old.anchor(0)
            || at == old.anchor(1)
        {
            return;
        }
        let Some(joint) = self.joint_of(node, at, old) else { return };
        let is_new = |i: &&Item| i.is_track() && i.parent.is_none() && !i.traits.is_virtual;
        let is_held = |item: &Item, rule: &dyn Fn(&Item) -> bool| {
            let mut ends = [0, 1].map(|i| item.anchor(i)).into_iter().filter(|&p| p != at);
            ends.any(|p| self.is_held(node, self.joint_of(node, p, item), at, rule))
        };
        let mut new = joint.links.iter().map(|&l| self.item(l)).filter(is_new);
        if !new.any(|item| is_held(item, &|i| i.parent != parent)) {
            return;
        }
        let mut loose: Vec<Vec<ItemId>> = Vec::new();
        let mut is_any_held = false;
        let mut sides = 0;
        for &link in &joint.links {
            let item = self.item(link);
            if !item.is_track() || item.parent != parent {
                continue;
            }
            sides += 1;
            if item.anchor(0) != at && item.anchor(1) != at {
                continue;
            }
            if is_held(item, &|i| i.parent.is_some()) {
                is_any_held = true;
                continue;
            }
            let (branch, is_in_zone) = self.follow_branch(node, link, at);
            loose.extend(branch);
            is_any_held |= is_in_zone;
        }
        if (sides == 2 && is_any_held) || sides == 1 {
            for id in loose.into_iter().flatten() {
                self.remove(node, id);
            }
        }
    }

    /// Follows old tracks up to a loose end. Or finds out that they touch a zone.
    fn follow_branch(
        &self,
        node: NodeId,
        first: ItemId,
        mut from: Pt,
    ) -> (Option<Vec<ItemId>>, bool) {
        let mut branch: Vec<ItemId> = Vec::new();
        let mut next = Some(first);
        while let Some(id) = next.filter(|id| !branch.contains(id)) {
            let item = self.item(id);
            let ends = [item.anchor(0), item.anchor(1)];
            if item.parent.is_none()
                || item.is_locked()
                || item.traits.is_virtual
                || !ends.contains(&from)
            {
                break;
            }
            if self.rules.touches_zone(&item.into()) {
                return (None, true);
            }
            branch.push(id);
            from = if ends[0] == from { ends[1] } else { ends[0] };
            let Some(joint) = self.joint_of(node, from, item) else { break };
            match joint.links.len() {
                1 => return (Some(branch), false),
                2 => {}
                _ => break,
            }
            next = joint.links.iter().copied().rfind(|&l| l != id && self.item(l).is_track());
        }
        (None, false)
    }
}
