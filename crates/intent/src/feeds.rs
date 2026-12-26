//! Where known currents come into nets and leave them.

use crate::words::Words;
use crate::{Amps, AmpsFrom, Feed, Finder, amps, words};
use ecad_board::{Footprint, NetId};
use ecad_roles::{BondKind, Kind, NetKind, PadRef};
use ecad_schematic::PinKind;

/// Which way a current goes at a feed, if that is clear.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    In,
    Out,
    Either,
}

/// The most that a net may carry. What feeds it counts first, then the fuses in its way, and what
/// is taken from it only if nothing else is known.
pub fn most(feeds: &[(Feed, Way)]) -> Option<Amps> {
    [Way::In, Way::Either, Way::Out].into_iter().find_map(|way| {
        let these = feeds.iter().filter(|f| f.1 == way).map(|f| &f.0);
        let most = these.max_by(|a, b| a.amps.total_cmp(&b.amps))?;
        Some(Amps { amps: most.amps, from: most.from.clone() })
    })
}

/// What feeds a net, if that is known.
fn comes_in(feeds: &[(Feed, Way)]) -> Option<f64> {
    let is_known = feeds.iter().any(|f| f.1 != Way::Out);
    most(feeds).filter(|_| is_known).map(|m| m.amps)
}

/// Part of the power that a switching regulator passes on.
const EFFICIENCY: f64 = 0.9;

impl Finder<'_> {
    /// By net.
    pub(crate) fn feeds(&self) -> Vec<Vec<(Feed, Way)>> {
        let mut out: Vec<Vec<(Feed, Way)>> = vec![Vec::new(); self.board.nets.len()];
        // Regulators with the nets before and behind them, and how much more current they give than
        // they take.
        let mut passes: Vec<(u32, NetId, NetId, f64)> = Vec::new();
        let net = |r: PadRef| self.roles.pad(r).net;
        for (i, part) in self.roles.parts.iter().enumerate() {
            let f = &self.board.footprints[i];
            let i = i as u32;
            let mut add = |pads: Vec<PadRef>, amps: f64, from: AmpsFrom, way: Way| {
                let Some(&first) = pads.first() else { return };
                let net = self.roles.pad(first).net;
                if net != NetId::NONE && self.roles.kind(net) != NetKind::Ground {
                    out[net.0 as usize].push((Feed { pads, amps, from }, way));
                }
            };
            match part.kind {
                Kind::Fuse => {
                    let Some(amps) = fuse_amps(f) else { continue };
                    for pads in self.by_net(i, |_| true) {
                        add(pads, amps, AmpsFrom::Fuse(i), Way::Either);
                    }
                }
                Kind::Regulator => {
                    let Some(amps) = regulator_amps(f) else { continue };
                    let from = AmpsFrom::Regulator(i);
                    let into = self.input(i);
                    let coils = self.coils(i);
                    let Some((own, far)) = coils.first() else {
                        for pads in self.by_net(i, |r| self.is_output(r)) {
                            if let Some(&first) = into.first() {
                                passes.push((i, net(first), net(pads[0]), 1.0));
                            }
                            add(pads, amps, from.clone(), Way::In);
                        }
                        add(into, amps, from, Way::Out);
                        continue;
                    };
                    // With several coils it is not clear what each of them carries.
                    if coils.len() > 1 {
                        continue;
                    }
                    let volts = |r: PadRef| words::volts(&self.board.nets[net(r).0 as usize]);
                    add(own.clone(), amps, from.clone(), Way::In);
                    let steps_up = into.first().is_some_and(|&r| net(r) == net(*far));
                    let way = if steps_up { Way::Out } else { Way::In };
                    add(vec![*far], amps, from.clone(), way);
                    if let Some(&first) = into.first().filter(|_| !steps_up)
                        && let (Some(low), Some(high)) = (volts(*far), volts(first))
                        && low < high
                    {
                        let ratio = low / high / EFFICIENCY;
                        passes.push((i, net(first), net(*far), 1.0 / ratio));
                        add(into, amps * ratio, from, Way::Out);
                    }
                }
                _ => {}
            }
        }
        // No more can be taken out of a net than comes in, and so on behind each regulator.
        for _ in 0..3 {
            for &(part, before, behind, ratio) in &passes {
                let Some(most) = comes_in(&out[before.0 as usize]) else { continue };
                for (feed, _) in &mut out[behind.0 as usize] {
                    if feed.from == AmpsFrom::Regulator(part) {
                        feed.amps = feed.amps.min(most * ratio);
                    }
                }
            }
        }
        for feeds in &mut out {
            if let Some(most) = comes_in(feeds) {
                feeds.iter_mut().for_each(|f| f.0.amps = f.0.amps.min(most));
            }
            // Nobody wants to read that 1.4666667 A flow somewhere.
            feeds.iter_mut().for_each(|f| f.0.amps = (f.0.amps * 100.0).round() / 100.0);
        }
        self.pass_on(&mut out);
        out
    }

    /// What a fuse lets through flows on through what is behind it: contacts, triacs, chokes and plugs with
    /// two pins, and back again through the other wire.
    fn pass_on(&self, feeds: &mut [Vec<(Feed, Way)>]) {
        let ways: Vec<Vec<Vec<PadRef>>> = (0..self.roles.parts.len() as u32).map(|i| self.passes(i)).collect();
        loop {
            let mut added = false;
            for nets in &ways {
                let known = nets.iter().find_map(|pads| {
                    let of = &feeds[self.roles.pad(pads[0]).net.0 as usize];
                    most(of).filter(|m| matches!(m.from, AmpsFrom::Fuse(_)))
                });
                let Some(known) = known else { continue };
                for pads in nets {
                    let of = &mut feeds[self.roles.pad(pads[0]).net.0 as usize];
                    if of.is_empty() {
                        of.push((Feed { pads: pads.clone(), amps: known.amps, from: known.from.clone() }, Way::Either));
                        added = true;
                    }
                }
            }
            if !added {
                return;
            }
        }
    }

    /// The pads of a part that one current flows through, by their nets. Empty if it has none.
    fn passes(&self, part: u32) -> Vec<Vec<PadRef>> {
        let net = |r: PadRef| self.roles.pad(r).net;
        let f = &self.board.footprints[part as usize];
        let name = format!("{} {}", f.lib_id, f.value()).to_ascii_uppercase();
        let is_ground = |r: PadRef| net(r) == NetId::NONE || self.roles.kind(net(r)) == NetKind::Ground;
        let mut nets = self.by_net(part, |r| !is_ground(r));
        // The coil of a relay and the gate of a triac hang on parts that control them, the rest on a fuse or
        // on what leads to a plug.
        let is_load = |pads: &Vec<PadRef>| {
            let others = self.pads(net(pads[0])).iter().filter(|r| r.part != part);
            let others: Vec<Kind> = others.map(|r| self.roles.parts[r.part as usize].kind).collect();
            let leads_out = |k: &Kind| matches!(k, Kind::Connector | Kind::Relay | Kind::Switch);
            let is_quiet = others.iter().all(|k| k.is_passive() || *k == Kind::TestPoint || leads_out(k));
            others.contains(&Kind::Fuse)
                || is_quiet && others.iter().any(leads_out) && self.roles.kind(net(pads[0])) != NetKind::Supply
        };
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        let fits = match self.roles.parts[part as usize].kind {
            Kind::Connector | Kind::Ferrite | Kind::NetTie => f.pads.len() == 2,
            Kind::Switch => nets.len() <= 3,
            k if k == Kind::Relay || has(&["TRIAC", "THYRISTOR"]) => {
                nets.retain(is_load);
                true
            }
            _ => has(&["CHOKE", "COMMONMODE", "COMMON_MODE"]) && f.pads.len() == 4,
        };
        if fits && nets.len() > 1 { nets } else { Vec::new() }
    }

    /// The pads of a part that `fit`, put together by their nets.
    fn by_net(&self, part: u32, fits: impl Fn(PadRef) -> bool) -> Vec<Vec<PadRef>> {
        let mut out: Vec<(NetId, Vec<PadRef>)> = Vec::new();
        for (pad, p) in self.roles.parts[part as usize].pads.iter().enumerate() {
            let r = PadRef { part, pad: pad as u32 };
            if !fits(r) {
                continue;
            }
            match out.iter_mut().find(|o| o.0 == p.net) {
                Some(o) => o.1.push(r),
                None => out.push((p.net, vec![r])),
            }
        }
        out.into_iter().map(|o| o.1).collect()
    }

    /// Where a regulator takes its supply from.
    fn input(&self, part: u32) -> Vec<PadRef> {
        let is_input = |r: PadRef| {
            let pad = self.roles.pad(r);
            let words = Words::of(&pad.function);
            !matches!(pad.pin, Some(PinKind::Input | PinKind::Output))
                && words.any(&["VIN", "IN", "PVIN", "VI", "INPUT"])
                && !words.any(&["SENSE", "SNS", "EN", "S"])
        };
        // The one with the most pads carries the current, the others only control something.
        let all = self.by_net(part, is_input);
        all.into_iter().rev().max_by_key(Vec::len).unwrap_or_default()
    }

    fn is_output(&self, r: PadRef) -> bool {
        let pad = self.roles.pad(r);
        let words = Words::of(&pad.function);
        let is_out = pad.pin == Some(PinKind::PowerOut)
            || words.any(&["VOUT", "OUT", "VO", "OUTPUT"]);
        is_out && !words.any(&["SENSE", "SNS", "FB", "PG", "S"])
    }

    /// The coils of a switching regulator, one for each net that switches: the regulator's own
    /// pads there, and the pad on the far side of the coil.
    fn coils(&self, part: u32) -> Vec<(Vec<PadRef>, PadRef)> {
        let mut out: Vec<(Vec<PadRef>, PadRef)> = Vec::new();
        let net = |r: PadRef| self.roles.pad(r).net;
        let bonds = self.roles.bonds.iter();
        for b in bonds.filter(|b| b.kind == BondKind::Switching && b.to.part == part) {
            let Some(far) = self.roles.other_side(b.from) else { continue };
            if !out.iter().any(|o| net(o.0[0]) == net(b.to)) {
                let own = self.by_net(part, |r| net(r) == net(b.to));
                out.extend(own.into_iter().map(|pads| (pads, far)));
            }
        }
        out
    }
}

/// The rating of a fuse, if its value or its description tells.
pub fn fuse_amps(f: &Footprint) -> Option<f64> {
    amps::of_fuse(f.value(), descriptions(f))
}

/// The most that a regulator gives. `None` for one that is not known, and for a load switch.
pub fn regulator_amps(f: &Footprint) -> Option<f64> {
    amps::of_regulator(f.value(), descriptions(f))
}

/// Whether the description says that a part only switches a supply on and off.
pub fn is_load_switch(f: &Footprint) -> bool {
    descriptions(f).any(amps::is_switch)
}

/// What is written about a part in fields such as `Description`.
fn descriptions(f: &Footprint) -> impl Iterator<Item = &str> {
    let is_about = |name: &str| {
        let name = name.to_ascii_lowercase();
        name.ends_with("description") && !name.contains("package")
    };
    let fields = f.texts.iter().filter(move |t| t.field.as_deref().is_some_and(is_about));
    fields.map(|t| t.text.as_str())
}
