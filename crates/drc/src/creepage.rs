//! How far the copper of two nets is apart along the board's surface, around slots and holes.

use crate::Kind;
use crate::pile::{Gap, Pile, between, pieces_of};
use crate::report::{Broken, Report};
use crate::sheet::Sheet;
use crate::site::Site;
use crate::surface::{Corner, FINE, Surface};
use ecad_board::{Layer, NetId};
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt, Rect, round};
use ecad_rules::{self as rules, Item, Limit};
use ecad_shape::{Shape, Tree};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

/// Copper on one layer for which the same rules apply: that of a net, or of a single item if rules
/// ask for more than nets.
struct Group<'a> {
    net: NetId,
    item: Item<'a>,
    copper: Pile,
}

/// The copper of a group that is nearest to a corner.
#[derive(Clone, Copy)]
struct Seen {
    group: u32,
    distance: f64,
    end: (Pt, u32),
}

/// Two nets that are too close to each other on a layer.
struct Short<'a> {
    nets: [NetId; 2],
    layer: Layer,
    distance: Nm,
    limit: Limit<'a>,
    ends: [(Pt, Item<'a>); 2],
}

struct Ground {
    surface: Surface,
    /// From each corner to the others.
    ways: Vec<Vec<(u32, f64)>>,
}

pub(crate) fn creepage(site: &Site) -> Vec<Finding<Kind>> {
    let Some(worst) = site.rules.worst(rules::Kind::Creepage) else { return Vec::new() };
    let surface = Surface::new(site.board);
    let ways = surface.ways(f64::from(worst));
    let ground = Ground { surface, ways };
    let mut found: Vec<Short> = site.sheets.iter().flat_map(|s| on_layer(site, &ground, s, worst)).collect();
    found.sort_by_key(|s| (s.nets.map(|n| n.0), s.layer.copper_depth()));
    let mut report = Report::new(site);
    let mut seen = HashSet::new();
    for Short { layer, distance, limit, ends: [from, to], .. } in found {
        // What goes through the board is often too close on all layers.
        if seen.insert([from.1.node(), to.1.node()]) {
            let size = Broken { source: &limit.title(), name: "creepage", wanted: limit.min(), actual: distance, more: "" };
            report.add_size(Kind::Creepage, &limit, size, to.0, Some(layer), &[to.1, from.1]);
        }
    }
    report.found
}

fn on_layer<'a>(site: &Site<'a>, ground: &Ground, sheet: &Sheet<'a>, worst: Nm) -> Vec<Short<'a>> {
    let (items, groups) = groups(site, ground, sheet);
    let near = neighbours(site, &groups, sheet.layer, worst);
    let mut is_used = vec![false; groups.len()];
    for (i, others) in near.iter().enumerate().filter(|n| !n.1.is_empty()) {
        is_used[i] = true;
        others.iter().for_each(|o| is_used[o.0 as usize] = true);
    }
    let seen = from_corners(ground, &groups, &is_used, f64::from(worst));
    let mut starts: Vec<Vec<(u32, Seen)>> = vec![Vec::new(); groups.len()];
    for (corner, all) in (0..).zip(&seen) {
        all.iter().for_each(|s| starts[s.group as usize].push((corner, *s)));
    }
    let too_close = |i: usize| {
        let around = around(ground, &seen, &starts[i], &near[i]);
        let mut found = Vec::new();
        for (j, limit) in &near[i] {
            let around = around.get(j).copied();
            let reach = around.map_or(f64::from(limit.min()), |g| g.distance);
            let is_open = |a: Pt, b: Pt| ground.surface.is_open(a, b);
            let other = &groups[*j as usize];
            let Some(gap) = groups[i].copper.gap(&other.copper, reach, is_open).or(around) else { continue };
            let distance = round(gap.distance);
            if distance < limit.min() {
                let nets = [groups[i].net, other.net];
                let ends = gap.ends.map(|(at, owner)| (at, items[owner as usize]));
                found.push(Short { nets, layer: sheet.layer, distance, limit: limit.clone(), ends });
            }
        }
        found
    };
    let mut found: Vec<Short> = (0..groups.len()).into_par_iter().flat_map_iter(too_close).collect();
    found.sort_by_key(|s| (s.nets.map(|n| n.0), s.distance));
    found.dedup_by_key(|s| s.nets);
    found
}

/// All copper on a layer that could conduct, and the items by their numbers. Ordered by nets.
fn groups<'a>(site: &Site<'a>, ground: &Ground, sheet: &Sheet<'a>) -> (Vec<Item<'a>>, Vec<Group<'a>>) {
    let things = sheet.things.iter().filter(|t| t.has_copper);
    let things = things.filter_map(|t| Some((t.net?, t.item, vec![t.shape.clone()])));
    let pours = sheet.pours.iter().map(|p| {
        (p.net, p.zone, p.parts.iter().map(|a| Shape::Area((**a).clone())).collect())
    });
    let mut all: Vec<(NetId, Item, Vec<Shape>)> = things.chain(pours).collect();
    all.sort_by_key(|i| i.0.0);
    let pieces = all.par_iter().zip(0..all.len() as u32).map(|((_, _, shapes), owner)| {
        let mut pieces = Vec::new();
        for shape in shapes.iter().filter_map(|s| ground.surface.cut(s)) {
            pieces_of(&shape, FINE.max_error, owner, &mut pieces);
        }
        pieces
    });
    let pieces: Vec<_> = pieces.collect();
    let by_item = site.rules.needs_items(rules::Kind::Creepage);
    let mut groups: Vec<(NetId, Item, Vec<_>)> = Vec::new();
    for ((net, item, _), more) in all.iter().zip(pieces).filter(|i| !i.1.is_empty()) {
        match groups.last_mut().filter(|g| g.0 == *net && !by_item) {
            Some(group) => group.2.extend(more),
            None => groups.push((*net, *item, more)),
        }
    }
    let groups = groups.into_par_iter().map(|(net, item, pieces)| Group { net, item, copper: Pile::new(pieces) });
    (all.iter().map(|i| i.1).collect(), groups.collect())
}

/// For each group, those after it that some rule wants to be further away than they could be.
fn neighbours<'a>(site: &Site<'a>, groups: &[Group<'a>], layer: Layer, worst: Nm) -> Vec<Vec<(u32, Limit<'a>)>> {
    let boxes: Vec<Rect> = groups.iter().map(|g| g.copper.bounds()).collect();
    let tree = Tree::new(&boxes);
    let near = |i: usize| {
        let near = tree.find(&boxes[i].grown(worst)).into_iter().filter(|&j| j > i && groups[j].net != groups[i].net);
        let wanted = near.filter_map(|j| {
            let limit = site.check.eval(rules::Kind::Creepage, groups[i].item, Some(groups[j].item), Some(layer))?;
            let is_near = between(&boxes[i], &boxes[j]) < f64::from(limit.min());
            is_near.then_some((j as u32, limit))
        });
        wanted.collect()
    };
    (0..groups.len()).into_par_iter().map(near).collect()
}

/// For each corner, how far it is straight to each group.
fn from_corners(ground: &Ground, groups: &[Group], is_used: &[bool], reach: f64) -> Vec<Vec<Seen>> {
    let used = groups.iter().zip(is_used).enumerate().filter(|(_, g)| *g.1);
    let mut group_of = HashMap::new();
    let mut pieces = Vec::new();
    for (i, (group, _)) in used {
        for piece in &group.copper.pieces {
            group_of.insert(piece.owner, i as u32);
            pieces.push(*piece);
        }
    }
    let copper = Pile::new(pieces);
    let seen = |corner: &Corner| {
        let mut all: Vec<Seen> = Vec::new();
        let from = corner.at.vec();
        let at = Rect::of([corner.at]);
        let wanted = |r: &Rect| between(&at, r) < reach && !corner.turns_from(r);
        copper.visit(&wanted, &mut |piece| {
            let (distance, end) = piece.from(from);
            if distance < reach && (distance == 0.0 || corner.bends(end.vec() - from)) {
                all.push(Seen { group: group_of[&piece.owner], distance, end: (end, piece.owner) });
            }
        });
        all.sort_by(|a, b| (a.group.cmp(&b.group)).then(a.distance.total_cmp(&b.distance)));
        let mut last = None;
        all.retain(|s| {
            let is_new = last != Some(s.group) && ground.surface.is_open(corner.at, s.end.0);
            last = if is_new { Some(s.group) } else { last };
            is_new
        });
        all
    };
    ground.surface.corners.par_iter().map(seen).collect()
}

/// The shortest ways from a group around corners to others.
fn around(ground: &Ground, seen: &[Vec<Seen>], starts: &[(u32, Seen)], others: &[(u32, Limit)]) -> HashMap<u32, Gap> {
    let mut found: HashMap<u32, Gap> = HashMap::new();
    let limits: HashMap<u32, f64> = others.iter().map(|o| (o.0, f64::from(o.1.min()))).collect();
    let reach = limits.values().copied().fold(0.0, f64::max);
    // The nearest corners come first. Positive numbers have the same order as their bits.
    let mut queue = BinaryHeap::new();
    for (i, (corner, start)) in starts.iter().enumerate().filter(|s| s.1.1.distance < reach) {
        queue.push(Reverse((start.distance.to_bits(), *corner, i)));
    }
    let mut done = HashSet::new();
    while let Some(Reverse((bits, corner, i))) = queue.pop() {
        if !done.insert(corner) {
            continue;
        }
        let far = f64::from_bits(bits);
        for end in &seen[corner as usize] {
            let Some(limit) = limits.get(&end.group) else { continue };
            let distance = far + end.distance;
            if distance < *limit && found.get(&end.group).is_none_or(|g| distance < g.distance) {
                found.insert(end.group, Gap { distance, ends: [starts[i].1.end, end.end] });
            }
        }
        for (next, way) in &ground.ways[corner as usize] {
            if far + way < reach && !done.contains(next) {
                queue.push(Reverse(((far + way).to_bits(), *next, i)));
            }
        }
    }
    found
}
