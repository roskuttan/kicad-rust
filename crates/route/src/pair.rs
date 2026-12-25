//! The two lines of a differential pair, and how closely they keep together.

use crate::chain::Chain;
use crate::item::{Item, Layers, Net, Origin};
use crate::line::Line;
use crate::seg::{Line as _, between, dot, seg};
use ecad_geom::{Nm, Pt, pt};
use ecad_poly::{Segment, rescale};

/// Which line of a pair is which. Everything that a pair has two of is an array.
pub const P: usize = 0;
pub const N: usize = 1;

/// Tracks count as parallel if the distances between their ends differ by less than this.
pub const PARALLEL: Nm = 10;

/// The sizes that a pair is laid with.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Dims {
    pub width: Nm,
    pub gap: Nm,
    pub via_gap: Nm,
    pub via_diameter: Nm,
    /// What the two nets have to keep by the rules.
    pub min_clearance: Nm,
    /// How far the gap may be off where the lines still count as coupled.
    pub slack: Option<Nm>,
}

impl Dims {
    /// From the middle of one line to the middle of the other.
    pub fn pitch(&self) -> Nm {
        self.gap + self.width
    }

    fn is_near_gap(&self, gap: i64, slack: Nm) -> bool {
        (gap - self.gap as i64).abs() <= slack as i64
    }

    pub fn is_coupled(&self, gap: i64) -> bool {
        self.slack.is_none_or(|slack| self.is_near_gap(gap, slack))
    }
}

/// Where a side of one line runs along a side of the other.
#[derive(Clone, Copy, Debug)]
pub struct Coupling {
    pub parts: [Segment; 2],
    pub sides: [usize; 2],
}

/// The parts of two parallel segments that face each other.
pub fn facing(a: &Segment, b: &Segment) -> Option<[Segment; 2]> {
    let run = between(a.a, a.b);
    let place = |p: Pt| dot(run, between(a.a, p));
    let end = place(a.b);
    let others = [a.project(b.a), a.project(b.b)].map(place);
    if end <= others[0].min(others[1]) || 0 >= others[0].max(others[1]) {
        return None;
    }
    let mut places = [0, end, others[0], others[1]];
    places.sort_unstable();
    let at = |t: i64| a.a + pt(rescale(run.0, t, end) as Nm, rescale(run.1, t, end) as Nm);
    let on_a = seg(at(places[1]), at(places[2]));
    Some([on_a, seg(b.project(on_a.a), b.project(on_a.b))])
}

/// How much of two lines is coupled, measured on the first one. None if they are too close to
/// each other somewhere.
pub fn coupled_length(a: &Chain, b: &Chain, dims: &Dims) -> Option<i64> {
    let least = dims.slack.map_or(dims.min_clearance, |s| dims.min_clearance.min(dims.gap - s));
    let mut sum = 0;
    for x in a.iter() {
        for y in b.iter() {
            let gap = x.distance_between(&y) as i64 - dims.width as i64;
            if gap < least as i64 {
                return None;
            }
            if x.is_parallel_within(&y, PARALLEL)
                && let Some([part, _]) = facing(&x, &y)
                && dims.is_coupled(gap)
            {
                sum += part.length() as i64;
            }
        }
    }
    Some(sum)
}

#[derive(Clone, Debug, Default)]
pub struct Pair {
    pub chains: [Chain; 2],
    pub nets: [Net; 2],
    /// Whose looks the tracks take over.
    pub sources: [Option<Origin>; 2],
    pub layer: i16,
    pub dims: Dims,
    /// At the ends of the lines.
    pub vias: Option<Box<[Item; 2]>>,
}

impl Pair {
    pub fn line(&self, i: usize) -> Line {
        let mut line = Line {
            chain: self.chains[i].clone(),
            net: self.nets[i],
            source: self.sources[i],
            width: self.dims.width,
            layers: Layers::one(self.layer),
            rank: -1,
            ..Line::default()
        };
        if let Some(vias) = &self.vias {
            line.append_via(&vias[i]);
        }
        line
    }

    pub fn has_both(&self) -> bool {
        self.chains.iter().all(|c| c.sides() > 0)
    }

    pub fn skew(&self) -> i64 {
        self.chains[P].length() - self.chains[N].length()
    }

    /// Where the lines keep to the gap.
    pub fn couplings(&self) -> Vec<Coupling> {
        const SLACK: Nm = 10_000;
        let slack = self.dims.slack.unwrap_or(SLACK);
        let sides = |i: usize| {
            let chain: &Chain = &self.chains[i];
            let all = chain.iter().enumerate();
            all.filter(|(i, _)| !chain.is_arc_side(*i)).collect::<Vec<_>>()
        };
        let (p, n) = (sides(P), sides(N));
        let mut out = Vec::new();
        for (i, a) in &p {
            for (j, b) in &n {
                let gap = a.distance_between(b) as i64 - self.dims.width as i64;
                if self.dims.is_near_gap(gap, slack)
                    && a.is_parallel_within(b, PARALLEL)
                    && let Some(parts) = facing(a, b)
                {
                    out.push(Coupling { parts, sides: [*i, *j] });
                }
            }
        }
        out
    }

    pub fn coupled_length(&self) -> i64 {
        self.couplings().iter().map(|c| c.parts[P].length() as i64).sum()
    }
}
