//! The way that a signal takes over a board, from one chip to another.

use ecad_advice::Advisor;
use ecad_advice::wiring::Wiring;
use ecad_board::{Board, Layer, NetId};
use ecad_channel::is_small;
use ecad_geom::{MM, Nm, Pt};
use ecad_roles::{Kind, PadRef};

/// A straight piece of the way.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    /// Along a track.
    Track { layer: Layer, width: f64, from: Pt, to: Pt },
    /// Through a hole, from one layer to another.
    Hole { at: Pt, drill: f64, from: Layer, to: Layer },
    /// Through a small part.
    Part { part: u32, from: Pt, to: Pt, layer: Layer },
}

/// One line of a signal.
#[derive(Clone, PartialEq, Debug)]
pub struct Way {
    /// The nets that it goes over, with the small parts between them.
    pub nets: Vec<NetId>,
    /// Where it starts and ends.
    pub ends: [PadRef; 2],
    pub steps: Vec<Step>,
}

/// From one place of the wiring to another.
struct Link {
    to: usize,
    length: f64,
    step: Option<Step>,
}

fn mm(v: Nm) -> f64 {
    f64::from(v) / f64::from(MM)
}

fn links(advisor: &Advisor, board: &Board, wiring: &Wiring) -> Vec<Vec<Link>> {
    let layers = advisor.layers();
    let mut out: Vec<Vec<Link>> = wiring.spots.iter().map(|_| Vec::new()).collect();
    let mut join = |[a, b]: [usize; 2], length: f64, there: Step, back: Step| {
        out[a].push(Link { to: b, length, step: Some(there) });
        out[b].push(Link { to: a, length, step: Some(back) });
    };
    for s in &wiring.stretches {
        for (i, (&ends, &[from, to])) in s.ends.iter().zip(&s.points).enumerate() {
            // Widths have the gap of a pair between them.
            let (layer, width) = (s.place.layer, mm(s.sizes.get(2 * i).copied().unwrap_or(s.sizes[0])));
            let there = Step::Track { layer, width, from, to };
            join(ends, s.length, there, Step::Track { layer, width, from: to, to: from });
        }
    }
    for b in &wiring.barrels {
        for pair in b.taps.windows(2) {
            let [from, to] = [layers[pair[0].0], layers[pair[1].0]];
            let there = Step::Hole { at: b.at, drill: b.drill, from, to };
            join([pair[0].1, pair[1].1], 0.5, there, Step::Hole { at: b.at, drill: b.drill, from: to, to: from });
        }
    }
    for (i, a) in wiring.joints.iter().enumerate() {
        let part = &advisor.roles.parts[a.pad.part as usize];
        let fitted = !board.footprints[a.pad.part as usize].has_attribute("dnp");
        let others = wiring.joints[i + 1..].iter().filter(|b| b.pad.part == a.pad.part && b.net != a.net);
        for b in others.filter(|_| is_small(part.kind) && part.pads.len() == 2 && fitted) {
            // What ends a pair goes from one of its lines to the other.
            if advisor.intent.net(a.net).partner == Some(b.net) {
                continue;
            }
            let at = |r: PadRef| board.footprints[r.part as usize].pads[r.pad as usize].position;
            let layer = board.footprints[a.pad.part as usize].side;
            let (part, from, to) = (a.pad.part, at(a.pad), at(b.pad));
            let there = Step::Part { part, from, to, layer };
            join([a.spot, b.spot], mm(from.distance(to) as Nm), there, Step::Part { part, from: to, to: from, layer });
        }
    }
    out
}

/// The shortest ways from one place to all others: how long, and the link that leads there.
fn from(links: &[Vec<Link>], start: usize) -> Vec<(f64, Option<(usize, usize)>)> {
    let mut best = vec![(f64::INFINITY, None); links.len()];
    let mut done = vec![false; links.len()];
    best[start].0 = 0.0;
    loop {
        let next = (0..links.len()).filter(|&i| !done[i] && best[i].0.is_finite());
        let Some(here) = next.min_by(|&a, &b| best[a].0.total_cmp(&best[b].0)) else { return best };
        done[here] = true;
        for (i, l) in links[here].iter().enumerate() {
            let length = best[here].0 + l.length;
            if length < best[l.to].0 {
                best[l.to] = (length, Some((here, i)));
            }
        }
    }
}

/// How well a pad fits as the end of a signal, and how likely it is the one that sends.
fn rank(advisor: &Advisor, pad: PadRef) -> (u8, usize) {
    let part = &advisor.roles.parts[pad.part as usize];
    let kind = match part.kind {
        Kind::Chip | Kind::Crystal => 2,
        Kind::TestPoint | Kind::Protection => 0,
        _ => 1,
    };
    (kind, part.pads.len())
}

impl Way {
    /// The longest way between two parts on a net and those that small parts join to it. `between` are the
    /// parts that it has to go to, if that is known.
    pub fn of(advisor: &Advisor, board: &Board, net: NetId, between: Option<[u32; 2]>) -> Option<Way> {
        let mut nets = advisor.intent.line(net).to_vec();
        if !nets.contains(&net) {
            nets.push(net);
        }
        let wiring = advisor.wiring(board, &nets);
        let links = links(advisor, board, &wiring);
        let is_end = |pad: PadRef| {
            let part = &advisor.roles.parts[pad.part as usize];
            !(is_small(part.kind) && part.pads.len() == 2)
        };
        let ends: Vec<_> = wiring.joints.iter().filter(|j| is_end(j.pad)).collect();
        let mut best: Option<((u8, f64), usize, usize)> = None;
        for (i, a) in ends.iter().enumerate() {
            if between.is_some_and(|b| !b.contains(&a.pad.part)) {
                continue;
            }
            let far = from(&links, a.spot);
            for (k, b) in ends.iter().enumerate().skip(i + 1) {
                let length = far[b.spot].0;
                let fits = between.is_none_or(|p| p.contains(&b.pad.part) && a.pad.part != b.pad.part);
                if !length.is_finite() || length <= 0.0 || !fits {
                    continue;
                }
                let worth = (rank(advisor, a.pad).0.min(rank(advisor, b.pad).0), length);
                if best.is_none_or(|(w, ..)| worth.0 > w.0 || worth.0 == w.0 && worth.1 > w.1) {
                    best = Some((worth, i, k));
                }
            }
        }
        let (_, a, b) = best?;
        let [mut a, mut b] = [ends[a], ends[b]];
        if rank(advisor, b.pad) > rank(advisor, a.pad) {
            (a, b) = (b, a);
        }
        let far = from(&links, a.spot);
        let mut steps = Vec::new();
        let mut here = b.spot;
        while let Some((before, link)) = far[here].1 {
            steps.extend(links[before][link].step);
            here = before;
        }
        steps.reverse();
        Some(Way { nets, ends: [a.pad, b.pad], steps })
    }

    /// How long its tracks are, in millimetres.
    pub fn length(&self) -> f64 {
        let each = self.steps.iter().map(|s| match s {
            Step::Track { from, to, .. } => from.distance(*to) / f64::from(MM),
            _ => 0.0,
        });
        each.sum()
    }
}
