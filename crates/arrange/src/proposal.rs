//! A finished layout, as others need it: where each part goes and why, and how good it is.

use crate::measure::{Report, measure};
use crate::problem::{Part, Place, Problem};
use crate::state::State;
use ecad_board::{Board, Edit, EditError, NetId};
use ecad_geom::{Angle, Pt, pt};
use ecad_roles::BondKind;
use ecad_sexpr::NodeId;
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct PartMove {
    pub node: NodeId,
    pub reference: String,
    /// Where the part was, and where it goes.
    pub from: Pt,
    pub to: Pt,
    /// Its angle before and after.
    pub from_angle: Angle,
    pub angle: Angle,
    /// It goes to the other side of the board.
    pub flips: bool,
    /// Why it is there, as the rest of a sentence, such as "next to pin 8 of U1, because it steadies
    /// its supply".
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct Proposal {
    /// All parts that were free to move.
    pub moves: Vec<PartMove>,
    pub report: Report,
    /// Parts for which there was no room, so that they are in the way of others or off the board.
    pub no_room: Vec<NodeId>,
}

impl Part {
    /// The angle that the file gives for a place.
    pub fn angle_at(&self, place: Place) -> Angle {
        let quarters = f64::from(place.pose & 3) * 90.0;
        let is_over = place.pose & 4 != 0;
        Angle(if is_over { quarters - self.base.0 } else { quarters + self.base.0 }).normalized()
    }
}

impl PartMove {
    /// Whether the part is not there already.
    pub fn is_change(&self) -> bool {
        self.flips || self.to != self.from || self.angle != self.from_angle
    }
}

impl Proposal {
    pub fn new(problem: &Problem, places: &[Place]) -> Proposal {
        let mut state = State::new(problem, places.to_vec());
        let report = measure(problem, &mut state);
        let movable = || (0..problem.parts.len()).filter(|&i| !problem.parts[i].is_fixed);
        let moves = movable().map(|i| {
            let (part, place) = (&problem.parts[i], places[i]);
            PartMove {
                node: part.node,
                reference: part.reference.clone(),
                from: part.start.at,
                to: place.at,
                from_angle: part.angle,
                angle: part.angle_at(place),
                flips: (place.pose ^ part.start.pose) & 4 != 0,
                reason: reason(problem, &state, i),
            }
        });
        let moves = moves.collect();
        let is_bad = |i: &usize| state.outside_of(*i) > 0.0 || !state.in_the_way(*i).is_empty();
        let no_room = movable().filter(is_bad).map(|i| problem.parts[i].node).collect();
        Proposal { moves, report, no_room }
    }

    /// Moves the parts of the board that this was made from.
    pub fn apply(&self, e: &mut Edit) -> Result<(), EditError> {
        for m in &self.moves {
            let node = [m.node];
            let mut old = m.from_angle.0;
            if m.flips {
                e.flip_upright(&node, m.from)?;
                old = -old;
            }
            let by = Angle(m.angle.0 - old).normalized();
            if by.0 != 0.0 {
                e.rotate(&node, m.from, by)?;
            }
            if m.to != m.from {
                e.translate(&node, pt(m.to.x - m.from.x, m.to.y - m.from.y))?;
            }
        }
        Ok(())
    }
}

/// The tracks and vias that led to parts that move, except for locked ones. They fit no longer.
pub fn old_tracks(board: &Board, proposal: &Proposal) -> Vec<NodeId> {
    let moved: HashSet<NodeId> = proposal.moves.iter().filter(|m| m.is_change()).map(|m| m.node).collect();
    let parts = board.footprints.iter().filter(|f| moved.contains(&f.node));
    let nets: HashSet<NetId> = parts.flat_map(|f| f.pads.iter().map(|p| p.net)).collect();
    let tracks = board.tracks.iter().filter(|t| !t.locked && nets.contains(&t.net)).map(|t| t.node);
    let vias = board.vias.iter().filter(|v| !v.locked && nets.contains(&v.net)).map(|v| v.node);
    tracks.chain(vias).collect()
}

/// The strongest bond that brought a part to its place, in words.
fn reason(problem: &Problem, state: &State, i: usize) -> String {
    let own = &problem.parts[i];
    // Bonds lead from the part that belongs to another one.
    let pulls = problem.pulls_of[i].iter().map(|&k| &problem.pulls[k as usize]);
    let pulls = pulls.filter(|p| p.parts[0] as usize == i);
    // Of equal ones, the one that it is nearest to.
    let key = |p: &&crate::problem::Pull| p.weight * 1000.0 - state.pull_reach(p).0;
    if let Some(p) = pulls.max_by(|a, b| key(a).total_cmp(&key(b))) {
        let (part, pin) = (&problem.parts[p.parts[1] as usize], p.pins[1] as usize);
        let name = &part.reference;
        let number = &part.numbers[pin];
        let at = if number.is_empty() { name.clone() } else { format!("pin {number} of {name}") };
        return match p.kind {
            BondKind::Decoupling => format!("next to {at}, because it steadies its supply"),
            BondKind::Bulk => format!("near {at}, because it stores energy for its supply"),
            BondKind::HotLoop => format!("right at {at}, because a small loop of switched current radiates less"),
            BondKind::Switching => format!("close to {at}, because fast switching tracks must be short"),
            BondKind::Bridge => format!("at {at}, because it belongs between two of its pins"),
            BondKind::Clock => format!("close to {at}, because clock tracks must be short"),
            BondKind::ClockLoad => format!("next to {at}, because it is part of the clock circuit"),
            BondKind::Sensitive => format!("close to {at}, because this signal picks up noise easily"),
            BondKind::Filter => format!("next to {at}, because it filters the signal there"),
            BondKind::Protection => format!("close to {at}, because it must catch surges right where they come in"),
        };
    }
    let mut shared: Vec<(usize, usize)> = Vec::new();
    for pin in own.first_pin as usize..own.first_pin as usize + own.pads.len() {
        let Some(net) = problem.layout.pins[pin].net else { continue };
        let mut others: Vec<usize> = problem.pins_of[net as usize].iter().map(|&p| problem.owner[p as usize].0 as usize).collect();
        others.sort_unstable();
        others.dedup();
        for other in others.into_iter().filter(|&o| o != i) {
            match shared.iter_mut().find(|s| s.0 == other) {
                Some(s) => s.1 += 1,
                None => shared.push((other, 1)),
            }
        }
    }
    let near = |o: usize| state.middle(i).distance(state.middle(o));
    let best = shared.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(near(b.0).total_cmp(&near(a.0))));
    match best {
        Some((other, 1)) => format!("near {}, to keep their connection short", problem.parts[other].reference),
        Some((other, count)) => format!("near {}, to keep their {count} connections short", problem.parts[other].reference),
        None => "where there is room, because it has no signals".into(),
    }
}
