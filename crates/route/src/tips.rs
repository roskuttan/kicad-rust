//! Cuts off what leads nowhere after tracks were taken up or laid anew: ends of tracks, and vias
//! that join nothing.

use crate::carry::taps;
use crate::item::{Item, Kinds};
use crate::joints::{Joints, is_fixed, is_joining, split};
use crate::seg::distance;
use crate::world::{ItemId, NodeId, ROOT, World};
use ecad_geom::{Nm, Pt};
use ecad_poly::Segment;
use ecad_shape::Shape;
use std::collections::HashSet;

/// The ends of a track where nothing else is, by the rule of the design check.
fn loose_ends(world: &World, node: NodeId, id: ItemId) -> Vec<Pt> {
    let item = world.item(id);
    let Segment { a, b } = item.ends();
    let layer = item.layers.start;
    let caps = [a, b].map(|center| Shape::Circle { center, radius: item.width() / 2 });
    let on_copper = |shape: &Shape| {
        let mut out = Vec::new();
        world.rules.islands(item.net, shape, layer, &mut out);
        !out.is_empty()
    };
    let mut held = [on_copper(&caps[0]), on_copper(&caps[1])];
    for other in world.touching(node, item) {
        let other = world.item(other);
        if !is_joining(other) {
            continue;
        }
        let hits = [0, 1].map(|i| other.shape_on(layer).touches(&caps[i], 0));
        if hits != [true; 2] {
            (0..2).for_each(|i| held[i] |= hits[i]);
            continue;
        }
        if !other.is_track() {
            return Vec::new();
        }
        // Another short track can't hold both ends.
        let ends = other.ends();
        let far = |p: Pt| -> Nm { distance(p, ends.a).min(distance(p, ends.b)) };
        held[usize::from(far(a) >= far(b))] = true;
    }
    [a, b].into_iter().zip(held).filter(|(_, held)| !held).map(|(p, _)| p).collect()
}

/// Whether a via joins things on one layer only.
fn is_useless(world: &World, node: NodeId, id: ItemId) -> bool {
    let item = world.item(id);
    let mut layers: Vec<i16> = Vec::new();
    for layer in item.layers.iter() {
        let mut islands = Vec::new();
        world.rules.islands(item.net, item.shape_on(layer), layer, &mut islands);
        if !islands.is_empty() {
            layers.push(layer);
        }
    }
    let others = world.touching(node, item).into_iter().map(|id| world.item(id));
    layers.extend(others.filter(|i| is_joining(i)).map(|i| i.layers.start));
    layers.windows(2).all(|w| w[0] == w[1])
}

/// Whether something led nowhere on the board already.
pub fn was_loose(world: &World, item: &Item, at: Pt) -> bool {
    let mut near = Item::via(at, item.layers, 2, 1, item.net, ecad_board::ViaKind::Through);
    near.hole = None;
    world.touching(ROOT, &near).into_iter().any(|id| match world.item(id) {
        i if i.is_track() => loose_ends(world, ROOT, id).contains(&at),
        i if i.is_via() => i.pos == at && is_useless(world, ROOT, id),
        _ => false,
    })
}

/// Cuts off what leads nowhere, starting at some tracks and vias.
pub fn trim(joints: &Joints, world: &mut World, node: NodeId, from: Vec<ItemId>) {
    let mut queue = from;
    let mut kept: HashSet<ItemId> = HashSet::new();
    while let Some(id) = queue.pop() {
        if !world.shows(node, id) || kept.contains(&id) {
            continue;
        }
        let item = world.item(id);
        if is_fixed(item) || item.is_locked() || item.traits.is_virtual || !item.net.is_some() {
            continue;
        }
        if item.is_track() {
            let ends = loose_ends(world, node, id);
            let Some(end) = ends.into_iter().find(|&p| !was_loose(world, item, p)) else { continue };
            // Only as far as the first thing that is joined to it.
            let Segment { a, b } = item.ends();
            let is_arc = item.kind == Kinds::ARC;
            let line = world.item_line(id);
            let all = taps(world, node, &line, &|other| other != id);
            let first = all.into_iter().filter(|&t| t != a && t != b);
            let first = first.min_by_key(|&t| distance(t, end)).filter(|_| !is_arc);
            if let Some(parts) = first.and_then(|tap| split(world, node, id, tap)) {
                queue.extend(parts);
                continue;
            }
        } else if !is_useless(world, node, id) || was_loose(world, item, item.pos) {
            continue;
        }
        match take_off(joints, world, node, &[id]) {
            Some(others) => queue.extend(others),
            None => {
                kept.insert(id);
            }
        }
    }
}

/// Takes things of one net off, if all that they touch stays joined without them. Gives those.
pub fn take_off(
    joints: &Joints,
    world: &mut World,
    node: NodeId,
    ids: &[ItemId],
) -> Option<Vec<ItemId>> {
    let net = world.item(*ids.first()?).net;
    let mut others: Vec<ItemId> =
        ids.iter().flat_map(|&id| world.touching(node, world.item(id))).collect();
    others.sort_unstable();
    others.dedup();
    others.retain(|o| is_joining(world.item(*o)) && !ids.contains(o));
    let islands: Vec<_> =
        ids.iter().flat_map(|&id| joints.islands_at(world, world.item(id))).collect();
    let without = world.branch(node);
    ids.iter().for_each(|&id| world.remove(without, id));
    let is_joined = others.first().is_none_or(|&first| {
        let rest = joints.cluster(world, without, &[first], usize::MAX).items;
        islands.is_empty() && others.iter().all(|o| rest.contains(o)) || {
            let rest = joints.whole(world, without, net, &[first], &[]);
            others.iter().all(|o| rest.items.contains(o))
                && islands.iter().all(|i| rest.islands.contains(i))
        }
    });
    world.kill(without);
    if !is_joined {
        return None;
    }
    ids.iter().for_each(|&id| world.remove(node, id));
    Some(others)
}

/// Whether one of these tracks has a loose end, or a via joins nothing.
pub fn is_idle(world: &World, node: NodeId, ids: &[ItemId]) -> bool {
    ids.iter().filter(|&&id| world.shows(node, id)).any(|&id| match world.item(id) {
        i if i.is_track() => !loose_ends(world, node, id).is_empty(),
        i => i.is_via() && is_useless(world, node, id),
    })
}
