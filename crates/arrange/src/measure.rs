//! How good a placement is, in numbers that do not depend on how it was found.

use crate::problem::Problem;
use crate::state::State;
use ecad_roles::BondKind;

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub parts: usize,
    pub movable: usize,
    /// Parts in the way of others, as pairs.
    pub overlaps: usize,
    /// Parts that reach over the edge or into a blocked area.
    pub outside: usize,
    /// Expected track in millimetres.
    pub length: f64,
    /// The part of it that belongs to fast signals.
    pub fast: f64,
    /// How often tracks would cross on one layer.
    pub crossings: f64,
    pub vias: f64,
    /// Millimetres of track for which there is no room.
    pub overflow: f64,
    /// What tracks of fast signals count more, in millimetres.
    pub extra: f64,
    /// The one number of the wire estimate.
    pub wires: f64,
    /// For each kind of bond: how many, and the mean and the largest distance in millimetres.
    pub bonds: Vec<(BondKind, usize, f64, f64)>,
    pub pulls: f64,
}

impl Report {
    /// The mean distance of all bonds of these kinds.
    pub fn reach(&self, kinds: &[BondKind]) -> Option<f64> {
        let of = self.bonds.iter().filter(|b| kinds.contains(&b.0));
        let (count, sum) = of.fold((0, 0.0), |s, b| (s.0 + b.1, s.1 + b.1 as f64 * b.2));
        (count > 0).then(|| sum / count as f64)
    }
}

pub fn measure(problem: &Problem, state: &mut State) -> Report {
    let score = state.estimate().score();
    let fast = (0..problem.buses.len()).filter(|&n| problem.buses[n].is_fast());
    let mut report = Report {
        parts: problem.parts.len(),
        length: score.length,
        fast: fast.map(|n| f64::from(state.estimate().net_length(n as u32)) / 1e6).fold(0.0, |a, b| a + b),
        crossings: score.crossings,
        vias: score.vias,
        overflow: score.overflow,
        extra: score.extra,
        wires: score.total,
        pulls: state.cost.pulls,
        ..Report::default()
    };
    for i in 0..problem.parts.len() {
        if problem.parts[i].is_fixed {
            continue;
        }
        report.movable += 1;
        let fixed = |j: &usize| problem.parts[*j].is_fixed || *j > i;
        report.overlaps += state.in_the_way(i).into_iter().filter(fixed).count();
        report.outside += usize::from(state.outside_of(i) > 0.0);
    }
    // A bond between two fixed parts says nothing about the placement.
    let mut kinds: Vec<(BondKind, Vec<f64>)> = Vec::new();
    for p in &problem.pulls {
        if p.parts.iter().all(|&p| problem.parts[p as usize].is_fixed) {
            continue;
        }
        let reach = state.pull_reach(p).0;
        match kinds.iter_mut().find(|k| k.0 == p.kind) {
            Some(k) => k.1.push(reach),
            None => kinds.push((p.kind, vec![reach])),
        }
    }
    kinds.sort_by_key(|k| k.0 as u8);
    let summary = |(kind, all): (BondKind, Vec<f64>)| {
        let mean = all.iter().sum::<f64>() / all.len() as f64;
        (kind, all.len(), mean, all.iter().copied().fold(0.0, f64::max))
    };
    report.bonds = kinds.into_iter().map(summary).collect();
    report
}
