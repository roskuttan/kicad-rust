//! From copper and parts to a circuit.

use ecad_advice::Advisor;
use ecad_advice::wiring::{Barrel, Joint, Wiring};
use ecad_board::{Board, NetId};
use ecad_geom::{Nm, Pt};
use ecad_roles::{Kind, NetKind, PadRef};
use ecad_signal::Place;
use ecad_signal::current::PLATING;
use ecad_signal::hole;
use ecad_signal::loss::Surface;
use ecad_wave::{Branch, GROUND, Line, Network, Node};
use std::collections::HashMap;

/// Copper as cheap boards have it.
pub const SURFACE: Surface = Surface { resistivity: 1.8e-8, roughness: 1.5 };
/// Of a small part on its pads with the way to the plane, in henries.
const PART: f64 = 0.5e-9;
/// How far a gap goes on in the insulation of a pad, for the field at its brim, as parts of its height.
const BRIM: f64 = 1.0;
/// How far the current of a hole goes if there is no ground hole near, in millimetres.
const NO_WAY_BACK: f64 = 10.0;
/// The impedance and speed of the way inside of a package, in ohms and picoseconds per millimetre.
const INSIDE: (f64, f64) = (50.0, 7.0);

/// A track without a plane, in ohms and seconds per millimetre.
pub(crate) const NO_PLANE: (f64, f64) = (90.0, 5e-12);

/// A pad of a chip or connector that a signal can come from or go to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct End {
    pub pad: PadRef,
    pub net: NetId,
    pub node: Node,
}

/// What to take away from a signal, to see what it does.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Without {
    /// Parts, by their place on the board, as if they were not fitted.
    pub parts: Vec<u32>,
    /// What holes have beyond the tracks at them, as if it were drilled out.
    pub stubs: bool,
    /// Gaps in the planes that the current of the signal has to go around.
    pub gaps: bool,
    /// Stretches from one of these points to the other, as if they were not there. For copper that is no
    /// line, such as an antenna.
    pub tracks: Vec<[Pt; 2]>,
}

/// The circuit of a signal: of one net, of a pair, or of several nets with small parts between them.
#[derive(Clone, Debug)]
pub struct Channel {
    pub network: Network,
    pub nets: Vec<NetId>,
    /// Pads of chips, connectors and all else that is no small part in its way.
    pub ends: Vec<End>,
    /// For each of them the way inside of its case, in millimetres, if the footprint tells. It is
    /// part of the circuit then.
    pub inside: Vec<f64>,
    pub wiring: Wiring,
    /// The number in the circuit for each stretch of the wiring, if its line could be worked out.
    pub stretches: Vec<Option<usize>>,
    /// The point of the circuit for each place of the wiring.
    pub nodes: Vec<Node>,
    /// Stretches that no plane carries, or that could not be worked out, in millimetres.
    pub unknown: f64,
}

impl Channel {
    /// `net` with its partner and all nets that small parts join to them.
    pub fn of(advisor: &Advisor, board: &Board, net: NetId, surface: Surface) -> Channel {
        let mut nets: Vec<NetId> = Vec::new();
        for &one in advisor.intent.line(net) {
            nets.extend([Some(one), advisor.intent.net(one).partner].into_iter().flatten());
        }
        nets.push(net);
        nets.sort_unstable();
        nets.dedup();
        // The positive line comes first.
        nets.sort_by_key(|&n| !advisor.intent.net(n).is_positive);
        Channel::with(advisor, board, &nets, surface, &Without::default())
    }

    pub fn with(
        advisor: &Advisor,
        board: &Board,
        nets: &[NetId],
        surface: Surface,
        without: &Without,
    ) -> Channel {
        let wiring = advisor.wiring(board, nets);
        let mut network = Network::default();
        let nodes: Vec<Node> = wiring.spots.iter().map(|_| network.point()).collect();
        let mut unknown = 0.0;
        let mut stretches = Vec::with_capacity(wiring.stretches.len());
        let mut kinds: HashMap<(Place, Vec<Nm>), Option<usize>> = HashMap::new();
        for s in &wiring.stretches {
            let [a, b] = s.points[0];
            if without.tracks.iter().any(|t| *t == [a, b] || *t == [b, a]) {
                stretches.push(None);
                continue;
            }
            let key = (s.place, s.sizes.clone());
            let kind = *kinds.entry(key).or_insert_with(|| {
                let line = Line::of(&advisor.lines, &s.place, &s.sizes, surface)?;
                Some(network.line(line))
            });
            let near: Vec<Node> = s.ends.iter().map(|e| nodes[e[0]]).collect();
            let far: Vec<Node> = s.ends.iter().map(|e| nodes[e[1]]).collect();
            let Some(kind) = kind else {
                // Better a line that is only about right than none.
                unknown += s.length;
                near.iter().zip(&far).for_each(|(&a, &b)| network.ideal(NO_PLANE.0, s.length * NO_PLANE.1, a, b));
                stretches.push(None);
                continue;
            };
            let metres = s.length * 1e-3;
            let number;
            if s.detour > 0.0 && !without.gaps {
                let points = [network.point(), network.point()];
                number = network.stretch(kind, metres / 2.0, &near, &points[..1]);
                network.branch(Branch::coil(s.detour * 1e-9), points[0], points[1]);
                network.stretch(kind, metres / 2.0, &points[1..], &far);
            } else {
                number = network.stretch(kind, metres, &near, &far);
            }
            stretches.push(Some(number));
        }
        for b in &wiring.barrels {
            add_barrel(advisor, b, &nodes, without.stubs, &mut network);
        }
        let mut ends = Vec::new();
        // By the pads that belong together, as several resistors can be in one case.
        let mut small: HashMap<[PadRef; 2], Vec<(Joint, Node)>> = HashMap::new();
        for &j in &wiring.joints {
            let node = nodes[j.spot];
            network.branch(Branch::capacitor(pad_farads(advisor, &wiring, &j)), node, GROUND);
            let part = &advisor.roles.parts[j.pad.part as usize];
            let other = || match part.pads.len() {
                2 => Some(PadRef { pad: 1 - j.pad.pad, ..j.pad }),
                _ => advisor.roles.other_side(j.pad),
            };
            if let Some(other) = is_small(part.kind).then(other).flatten() {
                let first = if j.pad.pad < other.pad { [j.pad, other] } else { [other, j.pad] };
                small.entry(first).or_default().push((j, node));
                continue;
            }
            let mut at = node;
            if j.inside > 0.0 {
                at = network.point();
                network.ideal(INSIDE.0, j.inside * INSIDE.1 * 1e-12, node, at);
            }
            ends.push((End { pad: j.pad, net: j.net, node: at }, j.inside));
        }
        for (pads, joints) in small {
            let part = pads[0].part;
            if board.footprints[part as usize].has_attribute("dnp") || without.parts.contains(&part) {
                continue;
            }
            let part = &advisor.roles.parts[part as usize];
            let Some(branch) = branch(part.kind, part.value) else { continue };
            match joints.as_slice() {
                [(_, a), (_, b)] => network.branch(branch, *a, *b),
                [(j, a)] => {
                    // Its other side, if that holds its voltage.
                    let other = pads.iter().find(|p| **p != j.pad).map(|p| part.pads[p.pad as usize].net);
                    let holds = |n: NetId| matches!(advisor.roles.kind(n), NetKind::Ground | NetKind::Supply);
                    if other.is_some_and(holds) {
                        network.branch(branch, *a, GROUND);
                    }
                }
                _ => {}
            }
        }
        ends.sort_by_key(|e| (e.0.pad.part, e.0.pad.pad));
        let (ends, inside) = ends.into_iter().unzip();
        Channel { network, nets: nets.to_vec(), ends, inside, wiring, stretches, nodes, unknown }
    }
}

/// Parts that a signal goes through or past.
pub fn is_small(kind: Kind) -> bool {
    use Kind::*;
    matches!(kind, Resistor | Capacitor | Inductor | Ferrite | Fuse | Jumper | NetTie | Protection | Diode)
}

/// A small part with what every real one has besides its value.
pub fn branch(kind: Kind, value: Option<f64>) -> Option<Branch> {
    let value = value.filter(|v| *v >= 0.0);
    // Those that nobody gave a value are what is usual in the way of a fast signal.
    let value = match kind {
        Kind::Capacitor => value.unwrap_or(100e-9),
        _ => value.unwrap_or(0.0),
    };
    Some(match kind {
        Kind::Resistor => Branch { ohms: value, henries: PART, ..Branch::default() },
        // Ceramic ones have some hundredths of an ohm.
        Kind::Capacitor => Branch { ohms: 0.05, henries: PART, farads: Some(value), skin_from: None },
        // Good small ones reach a quality of about 40 at 1 GHz.
        Kind::Inductor => {
            let ohms = std::f64::consts::TAU * 1e9 * value / 40.0;
            Branch { ohms, henries: value, farads: None, skin_from: Some(1e9) }
        }
        Kind::Ferrite => Branch { ohms: 0.2, henries: 1e-9, ..Branch::default() },
        // Those for fast lines hold about half a picofarad.
        Kind::Protection | Kind::Diode => Branch { ohms: 1.0, henries: PART, farads: Some(0.5e-12), skin_from: None },
        Kind::Fuse | Kind::Jumper | Kind::NetTie => Branch { ohms: 0.02, henries: PART, ..Branch::default() },
        _ => return None,
    })
}

/// A hole as short lines between the layers where something is joined to it. What goes on beyond
/// them is a stub, which shows by itself.
fn add_barrel(advisor: &Advisor, b: &Barrel, nodes: &[Node], is_cut: bool, network: &mut Network) {
    let layers = advisor.layers();
    let stack = &advisor.lines.stack;
    let between = |a: usize, c: usize| {
        let distance = stack.distance(layers[a], layers[c]).unwrap_or(0.1);
        distance + (stack.thickness(layers[a]) + stack.thickness(layers[c])) / 2.0
    };
    let mut stops: Vec<(usize, Node)> = b.taps.iter().map(|&(l, spot)| (l, nodes[spot])).collect();
    stops.sort_unstable();
    for end in b.layers.into_iter().filter(|_| !is_cut) {
        if stops.iter().all(|s| s.0 != end) {
            stops.push((end, network.point()));
        }
    }
    stops.sort_unstable();
    // Copper on the way that nothing is joined to only counts for the field.
    let wall = b.drill + 2.0 * PLATING;
    let first = stack.position(layers[b.layers[0]]).unwrap_or(b.layers[0]);
    let farads = advisor.lines.hole(wall, first, &b.on);
    let back: Vec<([f64; 2], f64)> = b.back.iter().map(|&(at, drill)| (at, drill + 2.0 * PLATING)).collect();
    let henries = match (back.is_empty(), b.partner) {
        // Nothing near carries the current back but the planes, as if a hole were at the end of the search.
        (true, None) => hole::inductance(wall, &[([NO_WAY_BACK, 0.0], wall)], None),
        (_, partner) => hole::inductance(wall, &back, partner),
    };
    for s in stops.windows(2) {
        // Each piece has its own capacitance, so there is a point on every layer between.
        let mut near = s[0].1;
        for layer in s[0].0..s[1].0 {
            let length = between(layer, layer + 1);
            let far = if layer + 1 == s[1].0 { s[1].1 } else { network.point() };
            let (l, c) = (henries * length * 1e-9, farads[layer - b.layers[0]].max(1e-4) * 1e-12);
            network.ideal((l / c).sqrt(), (l * c).sqrt(), near, far);
            near = far;
        }
    }
}

/// Between a pad and the nearest plane.
fn pad_farads(advisor: &Advisor, wiring: &Wiring, j: &Joint) -> f64 {
    let spot = &wiring.spots[j.spot];
    let layers = advisor.layers();
    let layer = layers[spot.layer];
    let plane = wiring.stretches.iter().map(|s| s.place).find(|p| p.layer == layer);
    let plane = plane.and_then(|p| p.back.or(p.front));
    let plane = plane.or_else(|| {
        let next = if spot.layer == 0 { 1 } else { spot.layer - 1 };
        layers.get(next).copied()
    });
    let Some(height) = plane.and_then(|p| advisor.lines.stack.distance(layer, p)) else { return 0.0 };
    let [w, l] = j.size.map(|v| v + BRIM * height);
    8.854e-15 * 4.3 * w * l / height
}
