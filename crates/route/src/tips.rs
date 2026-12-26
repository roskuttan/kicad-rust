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

/// The end of a track where nothing else is, by the rule of the design check.
fn loose_end(world: &World, node: NodeId, id: ItemId) -> Option<Pt> {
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
            return None;
        }
        // Another short track can't hold both ends.
        let ends = other.ends();
        let far = |p: Pt| -> Nm { distance(p, ends.a).min(distance(p, ends.b)) };
        held[usize::from(far(a) >= far(b))] = true;
    }
    held.iter().position(|h| !h).map(|i| [a, b][i])
}

/// Whether a via joins things on one layer only.
fn is_useless(joints: &Joints, world: &World, node: NodeId, id: ItemId) -> bool {
    let item = world.item(id);
    let mut layers: Vec<i16> = Vec::new();
    for layer in item.layers.iter().filter(|&l| l < joints.layers) {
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
fn was_loose(joints: &Joints, world: &World, item: &Item, at: Pt) -> bool {
    let mut near = Item::via(at, item.layers, 2, 1, item.net, ecad_board::ViaKind::Through);
    near.hole = None;
    world.touching(ROOT, &near).into_iter().any(|id| match world.item(id) {
        i if i.is_track() => loose_end(world, ROOT, id) == Some(at),
        i if i.is_via() => i.pos == at && is_useless(joints, world, ROOT, id),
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
            let Some(end) = loose_end(world, node, id) else { continue };
            if was_loose(joints, world, item, end) {
                continue;
            }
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
        } else if !is_useless(joints, world, node, id) || was_loose(joints, world, item, item.pos) {
            continue;
        }
        // What it touches has to stay joined.
        let net = world.item(id).net;
        let mut others = world.touching(node, world.item(id));
        others.retain(|&o| is_joining(world.item(o)));
        let copy = world.item(id).clone();
        let islands = joints.islands_at(world, &copy);
        world.remove(node, id);
        let is_joined = match (others.first(), islands.first()) {
            (None, _) => true,
            (Some(&first), island) => {
                let rest = joints.cluster(world, node, &[first], usize::MAX).items;
                island.is_none() && others.iter().all(|o| rest.contains(o)) || {
                    let rest = joints.whole(world, node, net, &[first], &[]);
                    others.iter().all(|o| rest.items.contains(o))
                        && islands.iter().all(|i| rest.islands.contains(i))
                }
            }
        };
        if is_joined {
            queue.extend(others);
        } else {
            kept.insert(world.add(node, copy));
        }
    }
}
