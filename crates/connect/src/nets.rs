use crate::{Conductor, Contacts, Groups, Joins, Piece, pieces};
use ecad_board::{Board, NetId, Pad, Pour};
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::item::Outlines;
use rayon::prelude::*;
use std::collections::HashMap;

/// Gives tracks, vias and copper drawings the net of the pads they are connected to, and vias that
/// only touch zones that of a zone. KiCad does this whenever it opens a board, so it shows and
/// checks these nets, not those in the file.
pub fn settle_nets(board: &mut Board) {
    let changed = {
        let outlines = Outlines::without_rules(board, 5000);
        let mut contacts = Contacts::new(&outlines);
        let pieces = pieces(board);
        follow_zones(&mut contacts, &pieces, &Joins::of(board));
        follow_pads(&mut contacts);
        let node = |c: &Conductor| Some((c.item.node()?, c.net));
        contacts.items.iter().filter(|c| !c.fixed).filter_map(node).collect::<HashMap<NodeId, NetId>>()
    };
    let set = |node: NodeId, net: &mut NetId| {
        if let Some(&new) = changed.get(&node) {
            *net = new;
        }
    };
    board.tracks.iter_mut().for_each(|t| set(t.node, &mut t.net));
    board.vias.iter_mut().for_each(|v| set(v.node, &mut v.net));
    board.shapes.iter_mut().for_each(|s| set(s.node, &mut s.net));
}

/// Vias that touch zones and nothing else.
pub(crate) fn follow_zones(contacts: &mut Contacts, pieces: &[Piece], joins: &Joins) {
    let zones = &contacts.outlines.board.zones;
    let touched: Vec<Vec<u32>> = pieces.par_iter().map(|p| contacts.touched_by(p, joins)).collect();
    let mut nets: HashMap<u32, Vec<NetId>> = HashMap::new();
    for (p, items) in pieces.iter().zip(&touched) {
        // Copper that only evens out the etching has no net to give.
        if !matches!(zones[p.zone].pour, Pour::Thieving(_)) {
            items.iter().for_each(|&i| nets.entry(i).or_default().push(p.net));
        }
    }
    for (i, nets) in nets {
        let c = &mut contacts.items[i as usize];
        let alone = contacts.links[i as usize].is_empty();
        if matches!(c.item, Item::Via(_)) && !c.fixed && alone && !nets.contains(&c.net) {
            c.net = nets.into_iter().min().unwrap_or(c.net);
        }
    }
}

fn follow_pads(contacts: &mut Contacts) {
    let mut groups = Groups::new(contacts.items.len());
    for (i, links) in contacts.links.iter().enumerate() {
        links.iter().for_each(|&j| groups.join(i, j as usize));
    }
    let board = contacts.outlines.board;
    for group in groups.all() {
        if let Some(net) = common_net(board, group.iter().map(|&i| &contacts.items[i])) {
            for i in group {
                let c = &mut contacts.items[i];
                if !c.fixed {
                    c.net = net;
                }
            }
        }
    }
}

/// The net of the pads among connected items, or of the first item with a net if there are no
/// pads. `None` if pads disagree.
fn common_net<'a>(board: &Board, items: impl Iterator<Item = &'a Conductor<'a>>) -> Option<NetId> {
    let (mut first, mut of_pads) = (None, None);
    for c in items.filter(|c| c.net != NetId::NONE) {
        first.get_or_insert(c.net);
        if is_real_pad(board, c) && *of_pads.get_or_insert(c.net) != c.net {
            return None;
        }
    }
    of_pads.or(first)
}

/// Pads that a part leaves open may be used for anything.
pub fn is_real_pad(board: &Board, c: &Conductor) -> bool {
    matches!(c.item, Item::Pad(_, p) if !is_free_pad(board, p))
}

/// Whether a part leaves a pad open, so that it may be used for anything.
pub fn is_free_pad(board: &Board, p: &Pad) -> bool {
    let name = &board.nets[p.net.0 as usize];
    let short = name.rsplit('/').next().unwrap_or(name);
    let doc = &board.doc;
    let kind = || doc.find(p.node, "pintype").and_then(|n| doc.arg(n, 0));
    short.starts_with("unconnected-(") && kind().is_some_and(|k| doc.text(k) == "free")
}
