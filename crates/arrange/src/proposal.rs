//! A finished layout, as others need it: where each part goes and why, and how good it is.

use crate::frame::Outline;
use crate::labels;
use crate::measure::{Report, measure};
use crate::problem::{Part, Place, Problem};
use crate::state::State;
use ecad_board::{Board, Edit, EditError, NetId};
use ecad_geom::{Angle, Nm, Pt, Rect, format_mm, pt};
use ecad_intent::Bus;
use ecad_roles::{BondKind, Kind};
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
    /// All parts that were free to move, and holes that went to the corners.
    pub moves: Vec<PartMove>,
    /// What to draw as the board's edge, if nobody drew one.
    pub outline: Option<Outline>,
    /// Where parts open that edge and draw it themselves.
    notches: Vec<[Pt; 2]>,
    pub report: Report,
    /// Parts for which there was no room, so that they are in the way of others or off the board.
    pub no_room: Vec<NodeId>,
    /// Parts that went to a place that a person named, though others are there.
    pub on_others: Vec<NodeId>,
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
        let mut places = places.to_vec();
        let report = measure(problem, &mut state);
        let mut is_bad = |i: &usize| state.outside_of(*i) > 0.0 || !state.in_the_way(*i).is_empty();
        let is_free = |i: &usize| !problem.parts[*i].is_fixed;
        let is_settled = |i: &usize| problem.parts[*i].is_fixed && problem.parts[*i].home != problem.parts[*i].start;
        let on_others = (0..problem.parts.len()).filter(is_settled).filter(|i| is_bad(i));
        let on_others = on_others.map(|i| problem.parts[i].node).collect();
        let bad = (0..problem.parts.len()).filter(is_free).filter(|i| is_bad(i));
        let no_room: Vec<NodeId> = bad.map(|i| problem.parts[i].node).collect();
        let outline = problem.new_outline().map(|o| if no_room.is_empty() { problem.cut_back(&mut places, o) } else { o });
        let places = &places[..];
        let was_put = |&i: &usize| {
            let p = &problem.parts[i];
            !p.is_fixed || p.ride.is_some() || p.home != p.start
        };
        let moves = (0..problem.parts.len()).filter(was_put).map(|i| {
            let (part, place) = (&problem.parts[i], problem.place_of(i, places));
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
        let is_on_edge = |[a, b]: &[Pt; 2]| {
            let on = |a: Nm, b: Nm, edge: Nm| (a - edge).abs() < NOTCH_GAP && (b - edge).abs() < NOTCH_GAP;
            outline.is_some_and(|o| {
                let r = o.bounds;
                on(a.x, b.x, r.min.x) || on(a.x, b.x, r.max.x) || on(a.y, b.y, r.min.y) || on(a.y, b.y, r.max.y)
            })
        };
        let notches = problem.parts.iter().zip(places).filter_map(|(p, place)| {
            let over = |p: Pt| if place.pose & 4 != 0 { pt(p.x, -p.y) } else { p };
            let angle = Angle(90.0 * f64::from(place.pose & 3));
            p.notch.map(|n| n.map(|p| over(p).rotated(angle) + place.at))
        });
        Proposal { moves, outline, notches: notches.filter(is_on_edge).collect(), report, no_room, on_others }
    }

    /// Moves the parts of the board that this was made from, puts their names where they can be read,
    /// and draws its edge if there is none.
    pub fn apply(&self, e: &mut Edit) -> Result<(), EditError> {
        if let Some(circle) = self.outline.as_ref().and_then(Outline::circle) {
            e.add(&circle)?;
        } else if let Some(Outline { bounds: r, .. }) = &self.outline {
            let (kind, lines) = match self.notches.is_empty() {
                true => ("gr_rect", vec![(r.min, r.max)]),
                false => ("gr_line", self.lines_around(r)),
            };
            let fill = if self.notches.is_empty() { "(fill no) " } else { "" };
            for (a, b) in lines {
                let [x, y, to_x, to_y] = [a.x, a.y, b.x, b.y].map(format_mm);
                e.add(&format!(
                    r#"({kind} (start {x} {y}) (end {to_x} {to_y}) (stroke (width 0.05) (type default)) {fill}(layer "Edge.Cuts"))"#
                ))?;
            }
        }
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
        let changed = self.moves.iter().filter(|m| m.is_change()).map(|m| m.node).collect();
        let labels = labels::labels(e.refresh(), &changed);
        labels::apply(&labels, e)
    }
}

/// So near to the edge, a notch opens it.
const NOTCH_GAP: Nm = 20_000;

impl Proposal {
    /// The edge of a board from corner to corner, except for the notches.
    fn lines_around(&self, r: &Rect) -> Vec<(Pt, Pt)> {
        let corners = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
        let mut out = Vec::new();
        for (i, &from) in corners.iter().enumerate() {
            let to = corners[(i + 1) % 4];
            let is_here = |p: &Pt| match i % 2 {
                0 => (p.y - from.y).abs() < NOTCH_GAP,
                _ => (p.x - from.x).abs() < NOTCH_GAP,
            };
            let far = |p: &Pt| p.distance(from);
            let mut here: Vec<[Pt; 2]> = self.notches.iter().filter(|n| n.iter().all(is_here)).copied().collect();
            here.iter_mut().for_each(|n| n.sort_by(|a, b| far(a).total_cmp(&far(b))));
            here.sort_by(|a, b| far(&a[0]).total_cmp(&far(&b[0])));
            let mut at = from;
            for [start, end] in here {
                out.push((at, start));
                at = end;
            }
            out.push((at, to));
        }
        out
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

/// Why a part is at its place, in words.
fn reason(problem: &Problem, state: &State, i: usize) -> String {
    let own = &problem.parts[i];
    let sides = ["front", "back"];
    let side = own.side ^ usize::from(state.places[i].pose >> 2);
    if let Some(wish) = own.wish {
        let far = |e: &crate::edge::EdgeWish| e.cost(&problem.region, state.places[i]) / e.weight;
        let edge = own.edge.as_ref().filter(|_| matches!(wish.spot, Some(crate::wish::Spot::Edge(..))));
        if edge.is_some_and(|e| far(e) > crate::wish::AT_EDGE) {
            return format!("no room where it is wanted: {wish}");
        }
        match wish.spot {
            Some(_) => return format!("where it is wanted: {wish}"),
            None => return format!("on the {} as it is wanted, {}", sides[side], usual_reason(problem, state, i)),
        }
    }
    if let Some(mm) = own.too_tall {
        let usual = usual_reason(problem, state, i);
        return format!("on the {} as the {} has room for only {mm} mm, {usual}", sides[side], sides[1 - side]);
    }
    usual_reason(problem, state, i)
}

/// The strongest bond that brought a part to its place, in words.
fn usual_reason(problem: &Problem, state: &State, i: usize) -> String {
    let own = &problem.parts[i];
    if let Some(ride) = own.ride {
        return format!("together with {}, as both hold the same thing", problem.parts[ride.on as usize].reference);
    }
    if own.is_fixed {
        return match own.kind {
            Kind::MountingHole => "where it holds the board",
            _ => "where the part is that it belongs to",
        }.into();
    }
    if let Some(edge) = own.edge.as_ref().filter(|e| e.cost(&problem.region, state.places[i]) < 2.0 * e.weight) {
        return match (edge.is_facing, own.kind) {
            (true, Kind::Connector) => "to the edge, with its opening outwards",
            (true, Kind::Chip | Kind::Regulator) => "to the edge, with its antenna away from the copper",
            _ => "to the edge, where it can be reached",
        }.into();
    }
    if own.kind == Kind::Shield {
        return "over the parts that it shields from noise".into();
    }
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
        let is_under = (state.places[i].pose ^ state.places[p.parts[1] as usize].pose) & 4 != 0;
        return match p.kind {
            BondKind::Decoupling | BondKind::Bulk if is_under => format!("under {at} on the other side, because it steadies its supply"),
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
    // Only if it matters more than a short track.
    const MUCH: f64 = 5.0;
    let warm = problem.warmings_of[i].iter().map(|&k| &problem.warmings[k as usize]);
    let warm = warm.filter(|w| w.is_minded && w.parts[1] as usize == i && w.cost(0.0) > MUCH);
    if let Some(w) = warm.max_by(|a, b| a.cost(0.0).total_cmp(&b.cost(0.0))) {
        return format!("away from {}, because that gets hot and this part minds warmth", problem.parts[w.parts[0] as usize].reference);
    }
    // The parts it is connected to, by how many nets, and the fastest of those.
    let mut shared: Vec<(usize, usize, Bus)> = Vec::new();
    for pin in own.first_pin as usize..own.first_pin as usize + own.pads.len() {
        let Some(net) = problem.layout.pins[pin].net else { continue };
        let bus = problem.buses[net as usize];
        let mut others: Vec<usize> = problem.pins_of[net as usize].iter().map(|&p| problem.owner[p as usize].0 as usize).collect();
        others.sort_unstable();
        others.dedup();
        for other in others.into_iter().filter(|&o| o != i) {
            match shared.iter_mut().find(|s| s.0 == other) {
                Some(s) => {
                    s.1 += 1;
                    if bus.needs().edge < s.2.needs().edge {
                        s.2 = bus;
                    }
                }
                None => shared.push((other, 1, bus)),
            }
        }
    }
    let near = |o: usize| state.middle(i).distance(state.middle(o));
    let best = shared.into_iter().max_by(|a, b| a.2.is_fast().cmp(&b.2.is_fast()).then(a.1.cmp(&b.1)).then(near(b.0).total_cmp(&near(a.0))));
    match best {
        Some((other, _, bus)) if bus.is_fast() => {
            let what = bus.needs().name;
            let what = if what.ends_with("line") || what.ends_with("node") { what.into() } else { format!("{what} signals") };
            format!("near {}, to keep the {what} between them short", problem.parts[other].reference)
        }
        Some((other, 1, _)) => format!("near {}, to keep their connection short", problem.parts[other].reference),
        Some((other, count, _)) => format!("near {}, to keep their {count} connections short", problem.parts[other].reference),
        None => "where there is room, because it has no signals".into(),
    }
}
