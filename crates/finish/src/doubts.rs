//! What about a board is most likely not meant, or not done yet.

use ecad_board::{Board, LayerSet, NetId};
use ecad_connect::{Anchor, Place, missing, pieces};
use ecad_drc::{Kind, Severity};
use ecad_roles::Roles;
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::closed::{FaultKind, board_area};
use ecad_shape::item::Outlines;
use rayon::prelude::*;
use std::collections::HashSet;

/// How far curves may be off when it is worked out what touches.
pub(crate) const CURVES: i32 = 5_000;

/// Something that should be looked at before the board is made.
#[derive(Clone, PartialEq, Debug)]
pub struct Doubt {
    pub about: About,
    pub text: String,
    /// What it is about.
    pub nodes: Vec<NodeId>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum About {
    /// Circuits that have to be isolated, above all the mains, are too close to others.
    Isolation,
    /// Something of the schematic is not on the board.
    Schematic,
    Outline,
    Rules,
    Connections,
    /// Filling the copper areas puts it right.
    Copper,
    /// A part is not where a person wants it, or taller than it may be there.
    Wishes,
}

pub(crate) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Areas that were never filled, and those whose copper touches something of another net because
/// it was moved or drawn there later.
fn bad_areas(board: &Board) -> [Vec<NodeId>; 2] {
    let is_copper = |l: LayerSet| !(l & LayerSet::ALL_COPPER).is_empty();
    let areas = board.zones.iter().filter(|z| z.keepout.is_none() && is_copper(z.layers));
    let empty = areas.filter(|z| z.fills.is_empty()).map(|z| z.node).collect();

    let outlines = Outlines::without_rules(board, CURVES);
    let all = pieces(board);
    let used: HashSet<_> = all.iter().map(|p| p.layer).collect();
    let touching = used.into_par_iter().flat_map_iter(|layer| {
        let others: Vec<_> = outlines
            .on(layer)
            .filter_map(|i| match i {
                // A hole that belongs to no net does no harm.
                Item::Pad(_, p) if p.net == NetId::NONE => None,
                Item::Track(t) => Some((t.node, t.net, i)),
                Item::Via(v) => Some((v.node, v.net, i)),
                Item::Pad(_, p) => Some((p.node, p.net, i)),
                _ => None,
            })
            .map(|(node, net, i)| {
                let shape = outlines.shape(i, layer);
                (node, net, shape.bounds(), shape)
            })
            .collect();
        let here = all.iter().filter(move |p| p.layer == layer);
        here.flat_map(move |p| {
            let area = p.copper.bounds();
            let near = others.iter().filter(move |o| o.1 != p.net && o.2.touches(&area));
            near.filter(|o| p.copper.touches(&o.3, 0)).map(|o| o.0).collect::<Vec<_>>()
        })
        .collect::<Vec<_>>()
    });
    let mut touching: Vec<NodeId> = touching.collect();
    touching.sort_unstable();
    touching.dedup();
    [empty, touching]
}

/// The two ends of each connection that is missing, the shortest first.
fn loose(board: &Board) -> Vec<[Anchor; 2]> {
    let nets = ecad_connect::anchors(board, CURVES, None);
    let of_net = |all: &Vec<Anchor>| {
        let places: Vec<Place> = all.iter().map(Anchor::place).collect();
        missing(&places).into_iter().map(|ends| ends.map(|i| all[i])).collect::<Vec<_>>()
    };
    let mut all: Vec<_> = nets.par_iter().flat_map_iter(|(_, all)| of_net(all)).collect();
    all.sort_by_key(|[a, b]| (a.at.distance_sq(b.at), a.node, b.node));
    all
}

/// How many places break the rules, and what lies at the first of them. Without missing
/// connections, and without copper areas too close to one of `told`, nor the outline if something
/// was said about it. Also whether the rule file has a mistake.
fn broken_rules(board: &Board, told: &[NodeId], outline_is_told: bool) -> (usize, Vec<NodeId>, bool) {
    let areas: HashSet<NodeId> = board.zones.iter().map(|z| z.node).collect();
    let checked = ecad_drc::check(board.clone(), false);
    let mut errors = checked.findings.iter().filter(|f| {
        let has = |is: &dyn Fn(&NodeId) -> bool| f.items.iter().any(|i| is(&i.node));
        let is_told = match f.kind {
            Kind::Clearance | Kind::HoleClearance => {
                has(&|n| told.contains(n)) && has(&|n| areas.contains(n))
            }
            Kind::InvalidOutline => outline_is_told,
            _ => false,
        };
        f.severity == Severity::Error
            && f.excluded.is_none()
            && f.kind != Kind::UnconnectedItems
            && !is_told
    });
    let first = errors.next();
    let nodes = first.iter().flat_map(|f| f.items.iter().map(|i| i.node)).collect();
    (first.iter().len() + errors.count() + checked.left_out, nodes, checked.rule_error.is_some())
}

/// Looks for all that is not finished. `old` if the copper areas may have been filled before the
/// last change.
pub fn doubts(board: &Board, old: bool) -> Vec<Doubt> {
    let mut out = Vec::new();
    let mut add = |about, text: String, nodes: Vec<NodeId>| out.push(Doubt { about, text, nodes });
    // The only ones that can kill come first.
    for l in ecad_isolation::lacks(board, &Roles::of(board)) {
        add(About::Isolation, l.text, l.nodes);
    }
    let edge = board_area(board, CURVES);
    if let Some(fault) = edge.faults.first() {
        let what = match fault.kind {
            FaultKind::Open => "The board's outline is not closed",
            _ => "Lines of the board's outline cross each other",
        };
        let nodes = fault.drawings.iter().flatten().copied().collect();
        add(About::Outline, what.to_owned(), nodes);
    } else if edge.area.is_empty() {
        add(About::Outline, "The board has no outline yet".to_owned(), Vec::new());
    }
    let loose = loose(board);
    let [empty, touching] = bad_areas(board);
    let outline_is_told = !edge.faults.is_empty() || edge.area.is_empty();
    let (broken, places, is_unread) = broken_rules(board, &touching, outline_is_told);
    if is_unread {
        let text = "The file with the rules has a mistake, so none of its rules are used";
        add(About::Rules, text.to_owned(), Vec::new());
    }
    if broken > 0 {
        let n = count(broken, "place breaks", "places break");
        add(About::Rules, format!("{n} the rules of this board"), places);
    }
    if let Some(first) = loose.first() {
        let n = count(loose.len(), "connection is", "connections are");
        add(About::Connections, format!("{n} missing"), first.map(|e| e.node).to_vec());
    }
    for b in ecad_arrange::broken(board) {
        add(About::Wishes, b.text, vec![b.node]);
    }
    if old && empty.is_empty() && touching.is_empty() {
        let text = "The copper areas may be older than the last changes";
        add(About::Copper, text.to_owned(), Vec::new());
    }
    if !empty.is_empty() {
        let n = count(empty.len(), "copper area is", "copper areas are");
        let text = format!("{n} not filled, so that copper will be missing");
        add(About::Copper, text, empty);
    }
    if !touching.is_empty() {
        let n = count(touching.len(), "place", "places");
        add(About::Copper, format!("Copper areas touch another net in {n}"), touching);
    }
    out
}
