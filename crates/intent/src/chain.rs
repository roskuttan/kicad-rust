//! The order in which the commands of memories go from chip to chip.
//!
//! From DDR3 on, addresses, commands and their clock pass one chip after the other and end in a resistor
//! behind the last one (JEDEC calls it fly-by). A line that branches instead throws back a part of the
//! signal at each branch.

use crate::{Duty, Finder, Memory, MemoryKind};
use ecad_board::NetId;
use ecad_geom::Pt;
use ecad_roles::{Kind, NetKind, PadRef};
use std::collections::BTreeMap;

/// How one line of the commands should run.
#[derive(Clone, PartialEq, Debug)]
pub struct Chain {
    pub net: NetId,
    /// Where it comes from: the controller, or the last part before the memories. `None` if nothing on the
    /// board sends.
    pub from: Option<PadRef>,
    /// Its pads at the memories, in the order in which the track should come to them.
    pub memories: Vec<PadRef>,
    /// The resistor that ends it, behind the last memory.
    pub end: Option<PadRef>,
}

impl Chain {
    /// All its pads, in order.
    pub fn pads(&self) -> impl Iterator<Item = PadRef> {
        self.from.into_iter().chain(self.memories.iter().copied()).chain(self.end)
    }
}

/// With more chips than this, not every order is tried.
const MOST: usize = 8;

/// Finds the shortest way through all of `stops`.
fn order(from: Option<Pt>, stops: &[Pt], end: Option<Pt>) -> Vec<usize> {
    let far = |a: Option<Pt>, b: Option<Pt>| a.zip(b).map_or(0.0, |(a, b)| a.distance(b));
    if stops.len() > MOST {
        // Always to the next one.
        let (mut at, mut left, mut out) = (from, (0..stops.len()).collect::<Vec<_>>(), Vec::new());
        while !left.is_empty() {
            let near = |i: &usize| far(at, Some(stops[*i]));
            let next = (0..left.len()).min_by(|&a, &b| near(&left[a]).total_cmp(&near(&left[b]))).unwrap_or(0);
            out.push(left.remove(next));
            at = out.last().map(|&i| stops[i]);
        }
        return out;
    }
    struct Search<'a> {
        stops: &'a [Pt],
        end: Option<Pt>,
        way: Vec<usize>,
        best: (f64, Vec<usize>),
    }
    fn go(s: &mut Search, at: Option<Pt>, length: f64, far: &impl Fn(Option<Pt>, Option<Pt>) -> f64) {
        // The first of several equal ones stays.
        if length >= s.best.0 - 1.0 {
            return;
        }
        if s.way.len() == s.stops.len() {
            let whole = length + far(at, s.end);
            if whole < s.best.0 - 1.0 {
                s.best = (whole, s.way.clone());
            }
            return;
        }
        for i in 0..s.stops.len() {
            if !s.way.contains(&i) {
                s.way.push(i);
                go(s, Some(s.stops[i]), length + far(at, Some(s.stops[i])), far);
                s.way.pop();
            }
        }
    }
    let mut search = Search { stops, end, way: Vec::new(), best: (f64::MAX, (0..stops.len()).collect()) };
    go(&mut search, from, 0.0, &far);
    search.best.1
}

impl Finder<'_> {
    pub(crate) fn chains(&self, memories: &[Memory], partner: &[Option<(NetId, bool)>]) -> Vec<Chain> {
        // Those of modules pass their chips on the module itself.
        let is_chip = |m: &&Memory| self.roles.parts[m.part as usize].kind == Kind::Chip;
        let has_chains = |m: &&Memory| matches!(m.kind, MemoryKind::Ddr3 | MemoryKind::Ddr4 | MemoryKind::Ddr5);
        let mut at: BTreeMap<NetId, Vec<PadRef>> = BTreeMap::new();
        for m in memories.iter().filter(is_chip).filter(has_chains) {
            for p in m.pins.iter().filter(|p| matches!(p.duty, Duty::Command | Duty::Clock)) {
                at.entry(p.net).or_default().push(PadRef { part: m.part, pad: p.pad });
            }
        }
        // Lines to the same chips keep to the same order, or their lengths could not fit.
        let mut groups: BTreeMap<Vec<u32>, Vec<Chain>> = BTreeMap::new();
        for (net, memories) in at {
            let mut chain = Chain { net, from: None, memories, end: None };
            let is_memory = |r: &PadRef| chain.memories.contains(r);
            let mut before = None;
            for &r in self.pads(net).iter().filter(|r| !is_memory(r)) {
                match self.roles.part(r).kind {
                    Kind::Chip | Kind::Connector => chain.from = chain.from.or(Some(r)),
                    Kind::Resistor => match self.roles.other_side(r).map(|o| self.roles.pad(o).net) {
                        Some(other) if self.ends(other, net, partner) => chain.end = chain.end.or(Some(r)),
                        Some(_) => before = Some(r),
                        None => {}
                    },
                    _ => {}
                }
            }
            chain.from = chain.from.or(before);
            let parts = chain.memories.iter().map(|r| r.part).collect();
            groups.entry(parts).or_default().push(chain);
        }
        for (parts, chains) in &mut groups {
            let middle = |pads: &mut dyn Iterator<Item = PadRef>| {
                let all: Vec<Pt> = pads.map(|r| self.place(r)).collect();
                let mean = |of: fn(&Pt) -> i32| {
                    (all.iter().map(|p| i64::from(of(p))).sum::<i64>() / all.len().max(1) as i64) as i32
                };
                (!all.is_empty()).then(|| ecad_geom::pt(mean(|p| p.x), mean(|p| p.y)))
            };
            let from = middle(&mut chains.iter().filter_map(|c| c.from));
            let end = middle(&mut chains.iter().filter_map(|c| c.end));
            let at = |i: usize| middle(&mut chains.iter().map(|c| c.memories[i])).unwrap_or_default();
            let stops: Vec<Pt> = (0..parts.len()).map(at).collect();
            let order = order(from, &stops, end);
            chains.iter_mut().for_each(|c| c.memories = order.iter().map(|&i| c.memories[i]).collect());
        }
        let mut out: Vec<Chain> = groups.into_values().flatten().collect();
        out.sort_by_key(|c| c.net);
        out
    }

    fn place(&self, r: PadRef) -> Pt {
        self.board.footprints[r.part as usize].pads[r.pad as usize].position
    }

    /// Whether a resistor to this net ends a line: at a supply, at the other line of its pair, or at a net
    /// that only leads to such resistors and capacitors.
    fn ends(&self, other: NetId, net: NetId, partner: &[Option<(NetId, bool)>]) -> bool {
        self.roles.kind(other) != NetKind::Signal
            || partner[net.0 as usize].is_some_and(|p| p.0 == other)
            || self.pads(other).iter().all(|&r| self.roles.part(r).kind.is_passive())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::{MM, pt};

    #[test]
    fn passes_all_chips_on_the_way_to_the_end() {
        let at = |x: i32, y: i32| pt(x * MM, y * MM);
        let row = [at(10, 0), at(20, 0), at(30, 0), at(40, 0)];
        // The controller is below the second one. The resistors say at which side to begin.
        assert_eq!(order(Some(at(22, 30)), &row, Some(at(45, 0))), [0, 1, 2, 3]);
        assert_eq!(order(Some(at(22, 30)), &row, Some(at(5, 0))), [3, 2, 1, 0]);
        assert_eq!(order(Some(at(5, 30)), &row, None), [0, 1, 2, 3]);
        // Nothing is placed yet.
        assert_eq!(order(Some(at(0, 0)), &[at(0, 0); 4], None), [0, 1, 2, 3]);
        let many: Vec<Pt> = (0..12).map(|i| at(10 * i, 0)).collect();
        assert_eq!(order(Some(at(0, 5)), &many, None), (0..12).collect::<Vec<_>>());
    }
}
