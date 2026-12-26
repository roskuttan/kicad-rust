//! Tracks and vias that follow one another without a branch.

use ecad_board::{Board, Track};
use ecad_connect::{Contacts, Joins, pieces};
use ecad_geom::Pt;
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::Shape;
use ecad_shape::item::Outlines;
use std::collections::{BTreeSet, HashMap};

/// How exactly curves are followed, in nanometres.
const CURVES: i32 = 5_000;

/// The way from one pad or branch to the next that `from` is a part of. Locked copper ends it.
pub(crate) fn strand(board: &Board, from: NodeId) -> Vec<NodeId> {
    let outlines = Outlines::without_rules(board, CURVES);
    let contacts = Contacts::new(&outlines);
    let joins = Joins::of(board);
    let in_zones: BTreeSet<u32> =
        pieces(board).iter().flat_map(|p| contacts.touched_by(p, &joins)).collect();
    let nodes = contacts.items.iter().enumerate().filter_map(|(i, c)| Some((c.item.node()?, i)));
    let place_of: HashMap<NodeId, usize> = nodes.collect();
    let Some(&start) = place_of.get(&from) else { return Vec::new() };

    let (mut found, mut next) = (vec![start], vec![start]);
    while let Some(i) = next.pop() {
        let own = &contacts.items[i];
        let near: Vec<usize> = contacts.links[i]
            .iter()
            .map(|&j| j as usize)
            .filter(|&j| contacts.items[j].net == own.net)
            .collect();
        let ways: Vec<Vec<usize>> = match own.item {
            Item::Track(t) => [t.start, t.end]
                .map(|p| {
                    near.iter()
                        .copied()
                        .filter(|&j| meets(&outlines, t, p, contacts.items[j].item))
                        .collect()
                })
                .into(),
            // A via has two sides, and copper around it is a third one.
            Item::Via(_) if in_zones.contains(&(i as u32)) || near.len() > 2 => Vec::new(),
            Item::Via(_) => near.iter().map(|&j| vec![j]).collect(),
            _ => Vec::new(),
        };
        for way in ways {
            let [j] = way[..] else { continue };
            let goes_on = match contacts.items[j].item {
                Item::Track(t) => {
                    !t.locked && [t.start, t.end].iter().any(|&p| meets(&outlines, t, p, own.item))
                }
                Item::Via(v) => !v.locked,
                _ => false,
            };
            if goes_on && !found.contains(&j) {
                found.push(j);
                next.push(j);
            }
        }
    }
    found.into_iter().filter_map(|i| contacts.items[i].item.node()).collect()
}

/// Whether a track has this end at something, and does not only pass by.
fn meets(outlines: &Outlines<'_>, t: &Track, end: Pt, other: Item<'_>) -> bool {
    let tip = Shape::Circle { center: end, radius: t.width / 2 };
    outlines.shape(other, t.layer).touches(&tip, 0)
}
