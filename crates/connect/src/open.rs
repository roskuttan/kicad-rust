//! Connections that a board still needs.

use crate::{Contacts, Groups, Joins, pieces, pieces_touch};
use ecad_board::{Board, NetId};
use ecad_geom::{Nm, Pt};
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::item::Outlines;
use rayon::prelude::*;
use std::collections::HashMap;

/// A place where a net can be reached: the middle of a pad or via, or the end of a track.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Anchor {
    pub node: NodeId,
    pub at: Pt,
    /// The same for all that are connected.
    pub group: u32,
    /// A zone is among what it is connected to.
    pub poured: bool,
}

impl Anchor {
    pub fn place(&self) -> Place {
        (self.at, self.group)
    }
}

/// A point and the group that it is in.
pub type Place = (Pt, u32);

/// The places of each net, or of one of them.
pub fn anchors(board: &Board, max_error: Nm, net: Option<NetId>) -> HashMap<NetId, Vec<Anchor>> {
    let outlines = Outlines::without_rules(board, max_error);
    let contacts = Contacts::new(&outlines);
    let is_wanted = |n: NetId| n != NetId::NONE && net.is_none_or(|w| w == n);
    let mut copper = pieces(board);
    copper.retain(|p| is_wanted(p.net));
    let joins = Joins::of(board);
    let count = contacts.items.len();
    let net_of = |i: u32| contacts.items[i as usize].net;
    let mut groups = Groups::new(count + copper.len());
    for (i, links) in contacts.links.iter().enumerate() {
        for &j in links.iter().filter(|&&j| net_of(j) == contacts.items[i].net) {
            groups.join(i, j as usize);
        }
    }
    let touched: Vec<Vec<u32>> =
        copper.par_iter().map(|p| contacts.touched_by(p, &joins)).collect();
    let mut of_net: HashMap<NetId, Vec<usize>> = HashMap::new();
    for (i, (p, touched)) in copper.iter().zip(touched).enumerate() {
        for j in touched.into_iter().filter(|&j| net_of(j) == p.net) {
            groups.join(count + i, j as usize);
        }
        let others = of_net.entry(p.net).or_default();
        for &o in others.iter().filter(|&&o| pieces_touch(&copper[o], p)) {
            groups.join(count + o, count + i);
        }
        others.push(i);
    }
    let mut poured = vec![false; count + copper.len()];
    (0..copper.len()).for_each(|i| poured[groups.of(count + i)] = true);

    let mut nets: HashMap<NetId, Vec<Anchor>> = HashMap::new();
    for (i, c) in contacts.items.iter().enumerate().filter(|(_, c)| is_wanted(c.net)) {
        let ends = match c.item {
            Item::Pad(_, p) => [Some(p.position), None],
            Item::Via(v) => [Some(v.position), None],
            Item::Track(t) => [Some(t.start), Some(t.end)],
            _ => continue,
        };
        let Some(node) = c.item.node() else { continue };
        let group = groups.of(i);
        let anchor = |at| Anchor { node, at, group: group as u32, poured: poured[group] };
        nets.entry(c.net).or_default().extend(ends.into_iter().flatten().map(anchor));
    }
    nets
}

/// The shortest set of connections that joins all groups, each as the places of its ends in the
/// list.
pub fn missing(places: &[Place]) -> Vec<[usize; 2]> {
    let mut out = Vec::new();
    let Some(first) = places.first() else { return out };
    // Those not joined yet, each with the nearest one that is.
    let mut left: Vec<(i128, usize, usize)> =
        (0..places.len()).map(|i| (i128::MAX, i, 0)).collect();
    let mut group = first.1;
    loop {
        let is_new = |i: usize| places[i].1 == group;
        let new: Vec<usize> = left.iter().map(|l| l.1).filter(|&i| is_new(i)).collect();
        left.retain(|l| !is_new(l.1));
        for (d, i, near) in &mut left {
            for &j in &new {
                let to = places[*i].0.distance_sq(places[j].0);
                if to < *d {
                    (*d, *near) = (to, j);
                }
            }
        }
        let Some(&(_, next, from)) = left.iter().min() else { return out };
        out.push([from, next]);
        group = places[next].1;
    }
}
