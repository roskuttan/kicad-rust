//! Why an eye is as it is, and what would make it better.
//!
//! Nothing here is guessed from rules of thumb. What may be to blame is taken away, and the eye is worked
//! out again without it.

use crate::channel::Without;
use crate::eye::{Eyes, Sight};
use ecad_board::{Board, NetId};
use ecad_roles::Kind;
use std::collections::{HashMap, HashSet, VecDeque};

/// Something that would make an eye better.
#[derive(Clone, PartialEq, Debug)]
pub struct Change {
    /// In words, such as "without the way to J13 (leave out C515 and C516)".
    pub what: String,
    /// How high the eye would be then, in volts.
    pub height: f64,
    pub is_open: bool,
}

/// What makes the eye less than this part higher is not worth a word.
const WORTH: f64 = 0.03;

impl Eyes<'_> {
    /// What would make an eye better, the best first. Takes some hundredths of a second for each.
    pub fn changes(&self, board: &Board, sight: &Sight) -> Vec<Change> {
        let part = sight.traffic.limit.map_or(0.0, |l| l.part);
        let mut out = Vec::new();
        let mut add = |what: String, height: Option<f64>| {
            let Some(height) = height else { return };
            if height - sight.height() > WORTH * sight.eye.full.abs() {
                let is_open = sight.traffic.limit.is_some_and(|l| height >= l.volts);
                out.push(Change { what, height, is_open });
            }
        };
        let again = |without: &Without| self.again(board, sight, without).map(|e| e.height_for(part));
        let name = |p: u32| &*self.advisor().roles.parts[p as usize].reference;
        let list = |parts: &[u32]| parts.iter().map(|&p| name(p)).collect::<Vec<_>>().join(", ");

        let aside = self.aside(sight);
        if !aside.is_empty() {
            let others = self.others(sight);
            let what = format!("without the way to {} (not fitting {})", list(&others), list(&aside));
            add(what, again(&Without { parts: aside, ..Without::default() }));
        }
        if self.channel(sight).wiring.stretches.iter().any(|s| s.detour > 0.0) {
            let what = "with the plane below it whole".into();
            add(what, again(&Without { gaps: true, ..Without::default() }));
        }
        add("with the unused ends of holes drilled out".into(), again(&Without { stubs: true, ..Without::default() }));
        if let Some(&(loudest, volts)) = sight.noises.first() {
            let what = format!("with {} farther away", board.nets[loudest.0 as usize]);
            add(what, Some(sight.height() + volts));
        }
        out.sort_by(|a, b| b.height.total_cmp(&a.height));
        out
    }

    /// Small parts in a row with the signal that are not on the way from the sender to the receiver.
    fn aside(&self, sight: &Sight) -> Vec<u32> {
        let roles = &self.advisor().roles;
        let channel = self.channel(sight);
        // Which nets which part joins.
        let mut joins: Vec<(u32, [NetId; 2])> = Vec::new();
        let mut first: HashMap<u32, NetId> = HashMap::new();
        for j in &channel.wiring.joints {
            let part = &roles.parts[j.pad.part as usize];
            if part.pads.len() == 2 && matches!(part.kind, Kind::Capacitor | Kind::Resistor | Kind::Jumper) {
                match first.remove(&j.pad.part) {
                    Some(other) if other != j.net => joins.push((j.pad.part, [other, j.net])),
                    Some(_) => {}
                    None => {
                        first.insert(j.pad.part, j.net);
                    }
                }
            }
        }
        let nets = |part: u32| channel.ends.iter().filter(move |e| e.pad.part == part).map(|e| e.net);
        let mut from: HashMap<NetId, Option<(NetId, u32)>> = nets(sight.from).map(|n| (n, None)).collect();
        let mut next: VecDeque<NetId> = from.keys().copied().collect();
        while let Some(net) = next.pop_front() {
            for &(part, [a, b]) in &joins {
                let other = if a == net { b } else if b == net { a } else { continue };
                if let std::collections::hash_map::Entry::Vacant(e) = from.entry(other) {
                    e.insert(Some((net, part)));
                    next.push_back(other);
                }
            }
        }
        let mut used = HashSet::new();
        for net in nets(sight.to) {
            let mut at = net;
            while let Some(Some((before, part))) = from.get(&at) {
                used.insert(*part);
                at = *before;
            }
        }
        // Of what leads to somebody else, the first part beside the way. Resistors that end the line stay.
        let others: HashSet<NetId> = self.others(sight).into_iter().flat_map(nets).collect();
        let mut out: Vec<u32> = Vec::new();
        for &net in &others {
            let (mut at, mut first) = (net, None);
            while let Some(Some((before, part))) = from.get(&at) {
                first = Some(*part).filter(|p| !used.contains(p)).or(first);
                at = *before;
            }
            out.extend(first);
        }
        out.sort_by(|&a, &b| roles.parts[a as usize].reference.cmp(&roles.parts[b as usize].reference));
        out.dedup();
        out
    }
}
