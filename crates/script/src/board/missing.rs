//! Connections that a board still needs.

use ecad_board::{Board, NetId};
use ecad_connect::{Contacts, Groups, Joins, pieces, pieces_touch};
use ecad_geom::Pt;
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::item::Outlines;
use std::collections::HashMap;

/// Two items of one net that are not connected.
pub struct Missing {
    pub ends: [NodeId; 2],
    /// Between them, in nanometres.
    pub distance: f64,
}

struct Anchor {
    node: NodeId,
    at: Pt,
    group: usize,
}

/// The shortest set of connections that joins everything on a net, or on each, that is not joined
/// yet. The shortest one comes first.
pub fn missing(board: &Board, net: Option<NetId>) -> Vec<Missing> {
    let outlines = Outlines::without_rules(board, super::CURVES);
    let contacts = Contacts::new(&outlines);
    let copper = pieces(board);
    let joins = Joins::of(board);
    let is_wanted = |n: NetId| n != NetId::NONE && net.is_none_or(|w| w == n);
    let count = contacts.items.len();
    let mut groups = Groups::new(count + copper.len());
    for (i, links) in contacts.links.iter().enumerate() {
        for &j in links {
            if contacts.items[i].net == contacts.items[j as usize].net {
                groups.join(i, j as usize);
            }
        }
    }
    let mut of_net: HashMap<NetId, Vec<usize>> = HashMap::new();
    for (i, p) in copper.iter().enumerate().filter(|(_, p)| is_wanted(p.net)) {
        for j in contacts.touched_by(p, &joins) {
            if contacts.items[j as usize].net == p.net {
                groups.join(count + i, j as usize);
            }
        }
        let others = of_net.entry(p.net).or_default();
        for &o in others.iter() {
            if pieces_touch(&copper[o], p) {
                groups.join(count + o, count + i);
            }
        }
        others.push(i);
    }

    let mut nets: HashMap<NetId, Vec<Anchor>> = HashMap::new();
    for (i, c) in contacts.items.iter().enumerate().filter(|(_, c)| is_wanted(c.net)) {
        let group = groups.of(i);
        let ends = match c.item {
            Item::Pad(_, p) => vec![p.position],
            Item::Via(v) => vec![v.position],
            Item::Track(t) => vec![t.start, t.end],
            _ => continue,
        };
        let Some(node) = c.item.node() else { continue };
        let all = nets.entry(c.net).or_default();
        all.extend(ends.into_iter().map(|at| Anchor { node, at, group }));
    }
    let mut out = Vec::new();
    nets.values().for_each(|anchors| join_all(anchors, &mut out));
    out.sort_by(|a, b| a.distance.total_cmp(&b.distance).then(a.ends.cmp(&b.ends)));
    out
}

/// Adds the group that is nearest to those joined so far, until all are in.
fn join_all(anchors: &[Anchor], out: &mut Vec<Missing>) {
    let Some(first) = anchors.first() else { return };
    // For each anchor the nearest one that is joined already.
    let mut near: Vec<(i128, usize)> = vec![(i128::MAX, 0); anchors.len()];
    let mut is_in = vec![false; anchors.len()];
    let mut group = first.group;
    loop {
        let new: Vec<usize> = (0..anchors.len()).filter(|&i| anchors[i].group == group).collect();
        for &i in &new {
            is_in[i] = true;
        }
        let mut best: Option<usize> = None;
        for (i, a) in anchors.iter().enumerate().filter(|(i, _)| !is_in[*i]) {
            for &j in &new {
                let d = a.at.distance_sq(anchors[j].at);
                if d < near[i].0 {
                    near[i] = (d, j);
                }
            }
            if best.is_none_or(|b| near[i].0 < near[b].0) {
                best = Some(i);
            }
        }
        let Some(next) = best else { return };
        let (d, from) = near[next];
        out.push(Missing { ends: [anchors[from].node, anchors[next].node], distance: (d as f64).sqrt() });
        group = anchors[next].group;
    }
}
