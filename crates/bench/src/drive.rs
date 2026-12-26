//! What chips do to the transistors that switch supplies. Most of these chips do what a program
//! says, so a supply that can be on is taken as on, and [`crate::Bench::switched`] tells so.

use crate::element::{Does, End};
use crate::input::NOBODY;
use crate::known::{self, ChipKind};
use crate::stand::{Builder, is_supply};
use crate::view::{Rails, View, is_called};
use ecad_board::NetId;
use ecad_roles::{Kind, NetKind, PadRef};
use ecad_schematic::PinKind;
use std::collections::BTreeSet;

/// A supply that something on the board turns on, which is not simulated.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Switched {
    /// The transistor.
    pub part: u32,
    pub net: NetId,
    /// The chip that decides.
    pub by: u32,
}

/// The resistance of the output of a chip, in ohms.
const OUTPUT: f64 = 100.0;
/// Resistors up to this many ohms still move a gate.
const REACHES: f64 = 2.2e5;

/// Whether a pad can be the output of a chip, as far as anything tells.
fn can_drive(v: &View, r: PadRef) -> bool {
    use PinKind::*;
    match v.roles.pad(r).pin {
        Some(Input | PowerIn | PowerOut | NoConnect) => false,
        Some(Output | Bidirectional | TriState | OpenCollector) => true,
        _ => !is_called(&v.pin(r), &["VIN", "IN", "VCC", "VDD", "GND", "VSS", "FB", "EN", "CS"]),
    }
}

impl Builder<'_> {
    /// The signals that are joined to one by resistors, itself first.
    fn reached(&self, net: NetId) -> Vec<NetId> {
        let v = &self.view;
        let mut out = vec![net];
        let mut next = 0;
        while next < out.len() {
            for e in &self.elements {
                if !matches!(e.does, Does::Resistor { ohms } if ohms <= REACHES) {
                    continue;
                }
                let (Some(a), Some(b)) = (e.ends[0].net(v), e.ends[1].net(v)) else { continue };
                let far = match out[next] {
                    n if n == a => b,
                    n if n == b => a,
                    _ => continue,
                };
                if v.roles.kind(far) == NetKind::Signal && !out.contains(&far) {
                    out.push(far);
                }
            }
            next += 1;
        }
        out
    }

    /// The output of a chip that moves one of these nets, and the supply of that chip.
    fn driver(&self, nets: &[NetId]) -> Option<(PadRef, End)> {
        let v = &self.view;
        // Amplifiers and comparators are simulated.
        let supply = |part: u32| {
            let is_simulated = self
                .elements
                .iter()
                .any(|e| e.part == part && matches!(e.does, Does::Amplifier | Does::Comparator { .. }));
            let own = self.elements.iter().filter(|e| e.part == part && !is_simulated);
            own.filter(|e| matches!(e.does, Does::Load { .. })).map(|e| e.ends[0]).next()
        };
        nets.iter().flat_map(|&n| v.on(n)).find_map(|&r| {
            let is_chip = v.part_kind(r.part) == Kind::Chip && can_drive(v, r);
            Some((r, supply(r.part).filter(|_| is_chip)?))
        })
    }

    /// Turns the transistors on that bring power to something. `wanted` are the rails that something
    /// takes power from.
    pub fn turn_on(&mut self, rails: &mut Rails, wanted: &BTreeSet<u32>) -> Vec<Switched> {
        let mut out: Vec<Switched> = Vec::new();
        let mut held: Vec<PadRef> = Vec::new();
        for i in 0..self.elements.len() {
            let v = self.view;
            let e = &self.elements[i];
            // Into the collector or drain, by the base or gate, out of the emitter or source.
            let is_upper = match e.does {
                Does::Field { is_n, .. } => !is_n,
                Does::Bipolar { is_npn } => !is_npn,
                _ => continue,
            };
            let nets = [0, 1, 2].map(|k| e.ends[k].net(&v));
            let (part, [Some(to), Some(gate), Some(from)]) = (e.part, nets) else { continue };
            let is_power = is_supply(&v, from) || rails.volts(from).is_some();
            if !is_upper
                || !is_power
                || !wanted.contains(&rails.of(to))
                || rails.of(to) == rails.of(from)
            {
                continue;
            }
            if v.roles.kind(gate) != NetKind::Signal {
                continue;
            }
            let near = self.reached(gate);
            // Either straight at the gate, or through a second transistor that pulls it down.
            let found = self.driver(&near).map(|(pad, _)| (pad, End::Ground)).or_else(|| {
                let pulls = |e: &&crate::Element| {
                    let is_n = matches!(
                        e.does,
                        Does::Field { is_n: true, .. } | Does::Bipolar { is_npn: true }
                    );
                    let is_near = |k: usize| e.ends[k].net(&v).is_some_and(|n| near.contains(&n));
                    let is_low = e
                        .ends
                        .get(2)
                        .and_then(|s| s.net(&v))
                        .is_some_and(|n| v.roles.kind(n) == NetKind::Ground);
                    is_n && is_low && is_near(0)
                };
                let mut second = self.elements.iter().filter(pulls);
                second.find_map(|e| self.driver(&self.reached(e.ends[1].net(&v)?)))
            });
            let Some((pad, level)) = found else { continue };
            if !held.contains(&pad) {
                self.add(pad.part, Does::Resistor { ohms: OUTPUT }, [End::Pad(pad), level]);
                held.push(pad);
            }
            if let Some(volts) = rails.volts(from) {
                rails.learn(to, volts);
            }
            out.push(Switched { part, net: rails.main(&v, rails.of(to)), by: pad.part });
        }
        out
    }

    /// Joins the lower side of a battery to ground, if nothing is known that does so.
    pub fn join_batteries(&mut self) {
        let v = self.view;
        let is_one =
            |part: u32| known::chip(&v.names(part)).is_some_and(|k| k.kind == ChipKind::Protector);
        let is_guarded = (0..self.parts.len() as u32).any(is_one);
        for net in (0..v.board.nets.len() as u32).map(NetId).filter(|&n| v.is_low(n)) {
            // What is isolated has no other way, so that no current flows here.
            if !v.on(net).is_empty() && (!is_guarded || v.is_return(net)) {
                self.add(NOBODY, Does::Switch { ohms: 0.02 }, [End::Net(net), End::Ground]);
            }
        }
    }

    /// A chip that watches a battery holds the gates of its transistors up as long as all is well.
    pub fn protect(&mut self, part: u32) {
        let v = self.view;
        let supplies = self.supplies(part);
        let is_main = |pads: &&Vec<PadRef>| is_called(&v.pin(pads[0]), &["VDD", "VCC", "BAT"]);
        let supply = supplies.iter().find(is_main).or(supplies.first()).map(|pads| pads[0]);
        let is_gate = |r: PadRef| {
            is_called(&v.pin(r), &["OD", "OC", "DO", "CO", "DOUT", "COUT", "DSG", "CHG", "DIS"])
        };
        if let Some(supply) = supply {
            for r in v.pads(part).filter(|&r| is_gate(r)).collect::<Vec<_>>() {
                self.join(part, supply, r, 1000.0);
            }
        }
    }
}
