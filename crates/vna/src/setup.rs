//! Where the analyzer is joined to a board.

use crate::fit::{Fit, Fitted, Part, Spot, fit};
use ecad_advice::Advisor;
use ecad_advice::wiring;
use ecad_antenna::{Antenna, Seen};
use ecad_board::{Board, NetId};
use ecad_channel::{Channel, SURFACE, Without, is_small};
use ecad_geom::Pt;
use ecad_roles::{Kind, NetKind, PadRef};
use ecad_sim::Complex;
use ecad_wave::dense::Square;
use ecad_wave::{Network, Node, Port, Touchstone};

/// Why nothing can be measured there.
#[derive(Clone, PartialEq, Debug)]
pub enum Fault {
    /// The pad has no net.
    Loose(PadRef),
    /// No copper leads from one to the other, not even through small parts.
    Apart,
    /// The circuit has no solution.
    Circuit,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Fault::Loose(_) => write!(f, "the pad leads nowhere"),
            Fault::Apart => write!(f, "no tracks lead from one to the other, not even through small parts"),
            Fault::Circuit => write!(f, "the circuit between them has no solution"),
        }
    }
}

impl std::error::Error for Fault {}

/// What goes from one pad to another.
#[derive(Clone, Debug)]
pub struct Way {
    /// Port 1 is the first pad, port 2 the second one, if there is one.
    pub seen: Touchstone,
    /// Whether it is measured between the two lines of a pair.
    pub is_pair: bool,
    /// Copper without a plane, which is only about right, in millimetres.
    pub unknown: f64,
}

/// Where an antenna is joined to a board.
#[derive(Clone, PartialEq, Debug)]
pub struct Load {
    pub net: NetId,
    pub part: Option<u32>,
    start: Start,
    /// Tracks that belong to it and not to the line.
    tracks: Vec<[Pt; 2]>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Start {
    Spot(wiring::Spot),
    Pad(PadRef),
}

impl Load {
    pub fn copper(antenna: &Antenna) -> Load {
        let start = Start::Spot(antenna.start());
        Load { net: antenna.net, part: antenna.part, start, tracks: antenna.stretches() }
    }

    /// An antenna to buy, or a plug for one.
    pub fn part(board: &Board, net: NetId, part: u32) -> Option<Load> {
        let pad = board.footprints[part as usize].pads.iter().position(|p| p.net == net)?;
        Some(Load { net, part: Some(part), start: Start::Pad(PadRef { part, pad: pad as u32 }), tracks: vec![] })
    }

    fn node(&self, board: &Board, channel: &Channel) -> Option<Node> {
        match self.start {
            Start::Pad(p) => node_of(board, channel, p),
            Start::Spot(start) => {
                let is_here = |s: &wiring::Spot| {
                    s.net == start.net && s.layer == start.layer && s.at.distance(start.at) < 3000.0
                };
                let mut all = channel.wiring.spots.iter().zip(&channel.nodes);
                all.find(|(s, _)| is_here(s)).map(|f| *f.1)
            }
        }
    }
}

/// What a calculation gave, as if it came from an analyzer.
pub fn as_measured(seen: &Seen) -> Touchstone {
    Touchstone {
        hertz: seen.hertz.clone(),
        values: seen.back.iter().map(|&v| Square { size: 1, values: vec![v] }).collect(),
        ohms: vec![50.0],
    }
}

/// An antenna with all that lies between it and its chip.
pub struct Radio {
    /// The pad of the chip. Without it, everything is as seen at the antenna.
    pub chip: Option<PadRef>,
    pub fit: Fit,
    pub spots: Vec<Spot>,
    /// The parts in those places, by their number on the board. Empty if there are none and the places are
    /// only thought of, right beside the antenna.
    pub fitted: Vec<u32>,
    pub now: Fitted,
    pub best: Fitted,
}

fn net_of(board: &Board, pad: PadRef) -> NetId {
    board.footprints[pad.part as usize].pads[pad.pad as usize].net
}

/// The point of the circuit at a pad.
fn node_of(board: &Board, channel: &Channel, pad: PadRef) -> Option<Node> {
    if let Some(e) = channel.ends.iter().find(|e| e.pad == pad) {
        return Some(e.node);
    }
    if let Some(j) = channel.wiring.joints.iter().find(|j| j.pad == pad) {
        return Some(channel.nodes[j.spot]);
    }
    // The only pad of its net is no joint of it.
    let p = &board.footprints[pad.part as usize].pads[pad.pad as usize];
    let spots = channel.wiring.spots.iter().zip(&channel.nodes).filter(|(s, _)| s.net == p.net);
    let size = p.stack.on(board.footprints[pad.part as usize].side).size;
    let near = |s: &wiring::Spot| s.at.distance(p.position);
    let found = spots.min_by(|a, b| near(a.0).total_cmp(&near(b.0)))?;
    (near(found.0) <= f64::from(size.x.max(size.y)) / 2.0).then_some(*found.1)
}

/// The pad of the same part on the other line of a pair.
fn partner(advisor: &Advisor, board: &Board, pad: PadRef) -> Option<PadRef> {
    let other = advisor.intent.net(net_of(board, pad)).partner?;
    let pads = &board.footprints[pad.part as usize].pads;
    let i = pads.iter().position(|p| p.net == other)?;
    Some(PadRef { part: pad.part, pad: i as u32 })
}

/// Joins the analyzer to two pads, or only to one, where the others end as they are.
pub fn way(
    advisor: &Advisor,
    board: &Board,
    from: PadRef,
    to: Option<PadRef>,
    hertz: &[f64],
) -> Result<Way, Fault> {
    let net = net_of(board, from);
    if net == NetId::NONE {
        return Err(Fault::Loose(from));
    }
    let channel = Channel::of(advisor, board, net, SURFACE);
    if to.is_some_and(|t| !channel.nets.contains(&net_of(board, t))) {
        return Err(Fault::Apart);
    }
    let pads: Vec<PadRef> = [Some(from), to].into_iter().flatten().collect();
    let others: Option<Vec<PadRef>> = pads.iter().map(|&p| partner(advisor, board, p)).collect();
    let node = |p: PadRef| node_of(board, &channel, p).ok_or(Fault::Loose(p));
    let mut ports = Vec::new();
    for (i, &p) in pads.iter().enumerate() {
        ports.push(match &others {
            Some(o) => {
                // Both lines of a pair, in the same order at both ends.
                let is_turned = !advisor.intent.net(net_of(board, p)).is_positive;
                let (a, b) = if is_turned { (o[i], p) } else { (p, o[i]) };
                Port::between(node(a)?, node(b)?, 100.0)
            }
            None => Port::new(node(p)?, 50.0),
        });
    }
    let values = channel.network.scattering(&ports, hertz).map_err(|_| Fault::Circuit)?;
    let seen = Touchstone { hertz: hertz.to_vec(), values, ohms: ports.iter().map(|p| p.ohms).collect() };
    Ok(Way { seen, is_pair: others.is_some(), unknown: channel.unknown })
}

/// What stands in a place of a small part now.
fn part_of(kind: Kind, value: Option<f64>, is_fitted: bool, is_series: bool) -> Option<Part> {
    match (kind, value) {
        _ if !is_fitted && !is_series => Some(Part::None),
        // A place in the line that nothing is fitted in cuts it. It is there to be filled.
        _ if !is_fitted => Some(Part::None),
        (Kind::Inductor, Some(l)) => Some(Part::Coil(l)),
        (Kind::Capacitor, Some(c)) => Some(Part::Capacitor(c)),
        (Kind::Resistor, Some(r)) if r < 1.0 && is_series => Some(Part::None),
        (Kind::Jumper | Kind::NetTie, _) if is_series => Some(Part::None),
        _ => None,
    }
}

/// Puts an antenna onto its board, and finds the parts that match it. `antenna` is what comes back from it
/// alone.
pub fn radio(
    advisor: &Advisor,
    board: &Board,
    load: &Load,
    antenna: &Touchstone,
    band: [f64; 2],
) -> Result<Radio, Fault> {
    let beside = || {
        let (fit_, spots) = Fit::beside(antenna, band, 50.0);
        let now = fit_.judge(&spots, &[Part::None; 3]);
        let best = fit(&fit_, &spots).unwrap_or_else(|| now.clone());
        Radio { chip: None, fit: fit_, spots: spots.to_vec(), fitted: vec![], now, best }
    };
    let nets: Vec<NetId> = {
        let mut all = advisor.intent.line(load.net).to_vec();
        all.push(load.net);
        all.sort_unstable();
        all.dedup();
        all
    };
    let is_ground = |n: NetId| advisor.roles.kind(n) == NetKind::Ground;
    // The small parts between the chip and the antenna.
    const MOST: usize = 5;
    let mut places: Vec<(u32, Part, [Option<PadRef>; 2])> = Vec::new();
    for (i, part) in advisor.roles.parts.iter().enumerate() {
        if Some(i as u32) == load.part || !is_small(part.kind) || part.pads.len() != 2 || places.len() == MOST {
            continue;
        }
        let ends = [0, 1].map(|k| {
            let pad = PadRef { part: i as u32, pad: k };
            nets.contains(&net_of(board, pad)).then_some(pad)
        });
        let is_series = ends.iter().all(Option::is_some);
        let to_ground = (0..2).any(|k| ends[k].is_some() && is_ground(net_of(board, PadRef { part: i as u32, pad: 1 - k as u32 })));
        let is_fitted = !board.footprints[i].has_attribute("dnp");
        if is_series || to_ground {
            if let Some(now) = part_of(part.kind, part.value, is_fitted, is_series) {
                places.push((i as u32, now, ends));
            }
        }
    }
    let without = Without { parts: places.iter().map(|p| p.0).collect(), tracks: load.tracks.clone(), ..Without::default() };
    let channel = Channel::with(advisor, board, &nets, SURFACE, &without);
    let chips = board.footprints.iter().enumerate().flat_map(|(i, f)| {
        let is_chip = advisor.roles.parts[i].kind.is_chip() || advisor.roles.parts[i].kind == Kind::Connector;
        let is_other = is_chip && Some(i as u32) != load.part;
        let pads = f.pads.iter().enumerate().filter(|(_, p)| is_other && nets.contains(&p.net));
        pads.map(move |(k, _)| PadRef { part: i as u32, pad: k as u32 }).collect::<Vec<_>>()
    });
    let Some((chip, chip_node)) = chips.filter_map(|p| Some((p, node_of(board, &channel, p)?))).next() else {
        return Ok(beside());
    };
    let Some(antenna_node) = load.node(board, &channel) else { return Ok(beside()) };
    let mut nodes = vec![chip_node, antenna_node];
    let mut network: Network = channel.network.clone();
    let mut spots = Vec::new();
    let mut now = Vec::new();
    let mut fitted = Vec::new();
    if places.is_empty() {
        // Between the line and the antenna.
        nodes = vec![chip_node, network.point(), antenna_node];
        spots = vec![Spot { at: 1, to: None }, Spot { at: 2, to: Some(1) }, Spot { at: 2, to: None }];
        now = vec![Part::None; 3];
    }
    for (part, is, ends) in &places {
        let mut points = Vec::new();
        for node in ends.iter().flatten().filter_map(|&p| node_of(board, &channel, p)) {
            let i = nodes.iter().position(|&n| n == node).unwrap_or_else(|| {
                nodes.push(node);
                nodes.len() - 1
            });
            points.push(i);
        }
        match points.as_slice() {
            &[a, b] if a != b => spots.push(Spot { at: a, to: Some(b) }),
            &[a] => spots.push(Spot { at: a, to: None }),
            _ => continue,
        }
        now.push(*is);
        fitted.push(*part);
    }
    let around = (band[1] - band[0]) / 2.0;
    // Both ends of the band are among them.
    let hertz: Vec<f64> = (0..=40).map(|i| band[0] - around + f64::from(i) * around / 10.0).collect();
    let ports: Vec<Port> = nodes.iter().map(|&n| Port::new(n, 50.0)).collect();
    let values = network.scattering(&ports, &hertz).map_err(|_| Fault::Circuit)?;
    let n = nodes.len();
    let copper = Touchstone { hertz: hertz.clone(), values, ohms: vec![50.0; n] };
    let copper: Option<Vec<Square>> = hertz.iter().map(|&f| {
        let all = copper.admittance(f)?;
        Some(Square::from_fn(n, |i, j| all.at(i, j)))
    }).collect();
    let one = Complex::from(1.0);
    let takes = |&f: &f64| {
        let back = antenna.at(f).map_or(one, |s| s.at(0, 0));
        (one - back) / (one + back) * Complex::from(1.0 / 50.0)
    };
    let takes = hertz.iter().map(takes).collect();
    let on = Fit { hertz, band, copper: copper.ok_or(Fault::Circuit)?, antenna: takes, ohms: 50.0 };
    let now = on.judge(&spots, &now);
    let best = fit(&on, &spots).unwrap_or_else(|| now.clone());
    Ok(Radio { chip: Some(chip), fit: on, spots, fitted, now, best })
}
