//! What the copper of the board takes away from its supplies.
//!
//! The current of a part is shared equally by its pads on a net. The voltage of a net is that at
//! the part where its current comes from.

use crate::element::{Does, End};
use crate::view::{View, pin_name};
use crate::{Bench, State, Work};
use ecad_board::{Layer, NetId};
use ecad_copper::{Flow, Net, Picture};
use ecad_geom::{MM, Nm, Pt, pt};
use ecad_heat::Spot;
use ecad_roles::{Kind, NetKind, PadRef};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};

/// Nets with less than this, in amperes, lose nothing worth a look.
const LEAST: f64 = 0.01;
/// How much warmer than what is around it the copper is taken to be, in degrees.
const WARMER: f64 = 20.0;
/// Currents that change by less than this part of all in a net are settled.
const SETTLED: f64 = 0.003;
const ROUNDS: usize = 4;
/// Nets that are this many degrees warmer than thought are worth a new round.
const DEGREES: f64 = 3.0;

/// The copper of the nets that carry current, made when it is first needed.
pub struct Copper<'a> {
    picture: Picture<'a>,
    /// How warm nets are taken to be, and those of which that is known better.
    celsius: f64,
    known: HashMap<NetId, f64>,
    nets: HashMap<NetId, Option<Net>>,
    /// What came out last, and for how much current in how much more resistance, as the next will be
    /// close to it.
    before: HashMap<NetId, (Flow, f64, f64)>,
    /// What pads lose, as it came out last.
    drops: Option<(Work, HashMap<PadRef, f64>)>,
}

/// Where most is lost.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mostly {
    /// In tracks of this width, in millimetres.
    Tracks {
        layer: Layer,
        width: f64,
    },
    Vias,
    /// In areas, and what is spread out.
    Areas,
}

/// A part at the end of a way through the copper.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Reached {
    pub part: u32,
    /// What it takes out of the net.
    pub amps: f64,
    /// Compared with where the current comes from.
    pub volts: f64,
}

/// What a net loses.
#[derive(Clone, PartialEq, Debug)]
pub struct Way {
    pub net: NetId,
    /// The part where its current comes from, or for a ground, goes to.
    pub from: u32,
    pub amps: f64,
    pub watts: f64,
    /// All other parts with a current, those that lose the most first.
    pub to: Vec<Reached>,
    pub mostly: Mostly,
    /// Parts that should have a current, but that no copper reaches.
    pub apart: Vec<u32>,
}

/// What all nets lose.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Losses {
    /// Those that lose the most voltage first.
    pub ways: Vec<Way>,
    /// Nets with areas that were never filled. They are taken as perfect.
    pub unfilled: Vec<NetId>,
    /// Where all of it warms the board.
    pub spots: Vec<(NetId, Vec<Spot>)>,
}

/// How much more copper resists when it is this much warmer, for each degree.
const PER_DEGREE: f64 = 0.00393;

impl Copper<'_> {
    /// How warm a net is.
    fn celsius(&self, net: NetId) -> f64 {
        self.known.get(&net).copied().unwrap_or(self.celsius)
    }

    /// Takes the warmth of nets from that of the places where they lose most. Returns whether that
    /// changes anything worth a new round.
    pub(crate) fn learn(&mut self, warm: impl Iterator<Item = (NetId, f64)>) -> bool {
        let mut is_new = false;
        for (net, celsius) in warm {
            is_new |= (celsius - self.celsius(net)).abs() > DEGREES;
            self.known.insert(net, celsius);
        }
        is_new
    }

    /// How much more a net loses than at the temperature that its copper was made for.
    fn more(&self, net: NetId) -> f64 {
        let ohms = |celsius: f64| 1.0 + PER_DEGREE * (celsius - 20.0);
        ohms(self.celsius(net)) / ohms(self.celsius)
    }
}

/// What parts take out of a net.
struct Takes {
    net: NetId,
    from: u32,
    parts: Vec<Share>,
}

/// What a part takes, and the pads that share it.
struct Share {
    part: u32,
    amps: f64,
    pads: Vec<PadRef>,
}

/// A net whose currents are known.
struct Solved {
    takes: Takes,
    flow: Flow,
    /// What each pad takes.
    taken: Vec<(PadRef, f64)>,
}

impl Takes {
    fn amps(&self) -> f64 {
        self.parts.iter().map(|p| p.amps.abs()).sum()
    }

    fn is_like(&self, other: &Takes) -> bool {
        let all = self.amps();
        let is_near =
            |(a, b): (&Share, &Share)| a.part == b.part && (a.amps - b.amps).abs() <= SETTLED * all;
        (self.net, self.from, self.parts.len()) == (other.net, other.from, other.parts.len())
            && self.parts.iter().zip(&other.parts).all(is_near)
    }
}

/// A pin's name without the number at its end.
fn family(name: &str) -> &str {
    name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_')
}

/// The pads of a part that share the current of some of them.
fn shared(v: &View, net: NetId, used: &[PadRef]) -> Vec<PadRef> {
    let Some(first) = used.first() else { return Vec::new() };
    let all = v.pads(first.part).filter(|&r| v.net(r) == net);
    if v.roles.kind(net) == NetKind::Ground {
        return all.collect();
    }
    let name = |r: PadRef| pin_name(v.roles.pad(r));
    let names: Vec<String> = used.iter().map(|&r| name(r)).collect();
    let is_like = |r: &PadRef| {
        let own = name(*r);
        used.contains(r) || names.iter().any(|n| family(n) == family(&own))
    };
    all.filter(is_like).collect()
}

impl Bench<'_> {
    pub fn copper(&self) -> Copper<'_> {
        Copper {
            picture: Picture::new(self.board),
            celsius: self.around + WARMER,
            known: HashMap::new(),
            nets: HashMap::new(),
            before: HashMap::new(),
            drops: None,
        }
    }

    /// The current that each pad takes out of its net, for all nets where that is known. Pads that
    /// a part has for the same thing share it.
    pub fn at_pads(&self, state: &State) -> HashMap<PadRef, f64> {
        let shares = self.takes(state).into_iter().flat_map(|t| t.parts);
        let each = |s: Share| {
            let amps = s.amps / s.pads.len().max(1) as f64;
            s.pads.into_iter().map(move |r| (r, amps))
        };
        shares.flat_map(each).collect()
    }

    /// The nets with a current that is worth a look.
    fn takes(&self, state: &State) -> Vec<Takes> {
        let v = self.view();
        let mut nets: BTreeMap<u32, BTreeMap<u32, (f64, Vec<PadRef>)>> = BTreeMap::new();
        // What isn't at a pad, such as a load that somebody told.
        let mut nowhere: HashMap<NetId, f64> = HashMap::new();
        for (e, amps) in self.elements.iter().zip(&state.amps) {
            // Also those without a current, such as the ground of a regulator, can be off.
            if matches!(e.does, Does::Capacitor { .. }) {
                continue;
            }
            for (&end, &amps) in e.ends.iter().zip(amps) {
                let Some(net) = end.net(&v) else { continue };
                let pad = match end {
                    End::Pad(r) => Some(r),
                    _ => v.on(net).iter().copied().find(|r| r.part == e.part),
                };
                let Some(r) = pad else {
                    *nowhere.entry(net).or_insert(0.0) += amps;
                    continue;
                };
                let own = nets.entry(net.0).or_default().entry(r.part).or_default();
                own.0 += amps;
                if !own.1.contains(&r) {
                    own.1.push(r);
                }
            }
        }
        // Where currents go back to: ground, and the lower side of a battery.
        let is_back = |net: NetId| v.roles.kind(net) == NetKind::Ground || v.is_low(net);
        let is_input = |net: NetId, part: u32| {
            self.inputs.iter().any(|i| i.part == Some(part) && (i.net == net || is_back(net)))
        };
        let mut out = Vec::new();
        for (net, mut parts) in nets {
            let net = NetId(net);
            if let Some(&amps) = nowhere.get(&net) {
                // Loads outside of the board hang on a connector.
                let plugs = v.on(net).iter().filter(|r| v.part(r.part).kind == Kind::Connector);
                let mut plugs = plugs.filter(|r| !is_input(net, r.part));
                match plugs.next() {
                    Some(&r) if amps > 0.0 => {
                        let own = parts.entry(r.part).or_default();
                        own.0 += amps;
                        own.1.push(r);
                    }
                    _ if amps.abs() > LEAST => continue,
                    _ => {}
                }
            }
            // A supply has one part that brings its current, and ground one that takes it all back.
            let is_up = is_back(net) || state.volts[net.0 as usize] < 0.0;
            let brings = |(&part, own): (&u32, &(f64, Vec<PadRef>))| {
                let amps = if is_up { own.0 } else { -own.0 };
                (is_back(net) && amps > 0.0 && is_input(net, part), amps)
            };
            let from = parts.iter().max_by(|a, b| {
                let (a, b) = (brings(*a), brings(*b));
                a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
            });
            let Some((&from, _)) = from else { continue };
            let flows: f64 = parts.iter().filter(|p| *p.0 != from).map(|p| p.1.0.abs()).sum();
            if parts.len() < 2 || flows < LEAST {
                continue;
            }
            // Something is missing if not all that comes in goes out again.
            let (sum, all) = parts.values().fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.0.abs()));
            if sum.abs() > 0.05 * all {
                continue;
            }
            let share = |(part, (amps, used)): (u32, (f64, Vec<PadRef>))| Share {
                part,
                amps,
                pads: shared(&v, net, &used),
            };
            out.push(Takes { net, from, parts: parts.into_iter().map(share).collect() });
        }
        out
    }

    /// Powers the board up like [`Bench::run`], with what its copper loses on the way.
    pub fn run_in_copper(
        &self,
        copper: &mut Copper,
        work: Work,
    ) -> Result<(State, Losses), String> {
        let view = self.view();
        let mut state = match &copper.drops {
            Some((same, drops)) if *same == work => self.run_with(work, false, None, drops)?,
            _ => self.run(work)?,
        };
        let mut unfilled = Vec::new();
        let mut done: Vec<Solved> = Vec::new();
        for _ in 0..ROUNDS {
            let mut takes = self.takes(&state);
            unfilled.clear();
            takes.retain(|t| {
                let is_unfilled = copper.picture.is_unfilled(t.net);
                unfilled.extend(is_unfilled.then_some(t.net));
                !is_unfilled
            });
            // Little changes once the currents are known.
            let is_same = |t: &Takes| done.iter().any(|old| old.takes.is_like(t));
            if !done.is_empty() && takes.iter().all(is_same) {
                break;
            }
            let missing = takes.iter().map(|t| t.net).filter(|n| !copper.nets.contains_key(n));
            let missing: Vec<NetId> = missing.collect();
            let (picture, celsius) = (&copper.picture, copper.celsius);
            let made: Vec<_> =
                missing.into_par_iter().map(|n| (n, picture.net(n, celsius))).collect();
            copper.nets.extend(made);
            let mut kept: Vec<Solved> = Vec::new();
            for old in std::mem::take(&mut done) {
                if let Some(i) = takes.iter().position(|t| old.takes.is_like(t)) {
                    takes.swap_remove(i);
                    kept.push(old);
                }
            }
            let mut before = std::mem::take(&mut copper.before);
            let known = takes.into_iter().map(|t| {
                let close = before.remove(&t.net).map(|(mut flow, amps, more)| {
                    flow.volts.iter_mut().for_each(|v| *v *= t.amps() / amps / more);
                    flow
                });
                (close, t)
            });
            let known: Vec<_> = known.collect();
            done = known
                .into_par_iter()
                .filter_map(|(before, t)| {
                    let net = copper.nets.get(&t.net)?.as_ref()?;
                    let (mut flow, taken) = self.flow(&t, net, before);
                    let more = copper.more(t.net);
                    flow.volts.iter_mut().for_each(|v| *v *= more);
                    Some(Solved { takes: t, flow, taken })
                })
                .collect();
            let all = done.iter().map(|s| {
                let net = s.takes.net;
                (net, (s.flow.clone(), s.takes.amps(), copper.more(net)))
            });
            copper.before = before.into_iter().chain(all).collect();
            done.extend(kept);

            let mut drops: HashMap<PadRef, f64> = HashMap::new();
            for Solved { takes: t, flow, .. } in &done {
                let Some(Some(net)) = copper.nets.get(&t.net) else { continue };
                let at = |pads: &[PadRef]| mean(net, flow, pads);
                let source = t.parts.iter().find(|p| p.part == t.from).map_or(0.0, |p| at(&p.pads));
                let from = t.parts.iter().filter(|p| p.part == t.from).flat_map(|p| &p.pads);
                let from = from.copied().find(|r| net.pads.contains_key(r));
                for Share { part, pads, .. } in &t.parts {
                    // Nothing is known about parts that no copper reaches.
                    if !pads.iter().any(|&r| from.is_some_and(|from| net.is_joined(r, from))) {
                        continue;
                    }
                    let own = view.pads(*part).filter(|&r| view.net(r) == t.net);
                    let volts = at(pads) - source;
                    drops.extend(own.map(|r| (r, volts)));
                }
            }
            state = self.run_with(work, false, None, &drops)?;
            copper.drops = Some((work, drops));
        }
        let found: Vec<(Way, Vec<Spot>)> = done
            .into_par_iter()
            .filter_map(|s| {
                let net = copper.nets.get(&s.takes.net)?.as_ref()?;
                let way = self.way(copper, net, &s);
                let warms = net.warms(&s.flow);
                let all: f64 = warms.iter().map(|w| w.2).sum();
                let part = way.watts / all.max(1e-12);
                let spot = |(layer, at, watts)| Spot { at, layer, watts: watts * part };
                Some((way, warms.into_iter().map(spot).collect()))
            })
            .collect();
        let (mut ways, mut spots) = (Vec::new(), Vec::new());
        for (way, own) in found {
            spots.push((way.net, own));
            ways.push(way);
        }
        let lost = |w: &Way| w.to.first().map_or(0.0, |r| r.volts.abs());
        ways.sort_by(|a, b| lost(b).total_cmp(&lost(a)));
        Ok((state, Losses { ways, unfilled, spots }))
    }

    fn flow(&self, t: &Takes, net: &Net, before: Option<Flow>) -> (Flow, Vec<(PadRef, f64)>) {
        let mut taken = Vec::new();
        for Share { amps, pads, .. } in &t.parts {
            let pads: Vec<PadRef> =
                pads.iter().copied().filter(|r| net.pads.contains_key(r)).collect();
            let share = amps / pads.len().max(1) as f64;
            taken.extend(pads.into_iter().map(|r| (r, share)));
        }
        let from = taken.iter().map(|t| t.0).find(|r| r.part == t.from);
        let from = from.unwrap_or(PadRef { part: t.from, pad: 0 });
        (net.flow(&taken, from, before), taken)
    }

    fn way(&self, copper: &Copper, net: &Net, solved: &Solved) -> Way {
        let Solved { takes: t, flow, taken } = solved;
        let at = |pads: &[PadRef]| mean(net, flow, pads);
        let source = t.parts.iter().find(|p| p.part == t.from).map_or(0.0, |p| at(&p.pads));
        let mut apart: Vec<u32> = flow.apart.iter().map(|r| r.part).collect();
        apart.dedup();
        let others = t.parts.iter().filter(|p| p.part != t.from && !apart.contains(&p.part));
        let mut to: Vec<Reached> = others
            .filter(|p| p.amps.abs() > 1e-4)
            .map(|p| Reached { part: p.part, amps: p.amps, volts: at(&p.pads) - source })
            .collect();
        to.sort_by(|a, b| b.volts.abs().total_cmp(&a.volts.abs()));
        let amps = t.parts.iter().map(|p| p.amps.max(0.0)).sum();
        Way {
            net: t.net,
            from: t.from,
            amps,
            watts: net.watts(taken, flow),
            to,
            mostly: mostly(copper, net, flow, net.watts(taken, flow)),
            apart,
        }
    }
}

/// The voltage at some pads.
fn mean(net: &Net, flow: &Flow, pads: &[PadRef]) -> f64 {
    let volts = pads.iter().filter_map(|r| Some(flow.volts[*net.pads.get(r)? as usize]));
    let volts: Vec<f64> = volts.collect();
    volts.iter().sum::<f64>() / volts.len().max(1) as f64
}

/// Finds out where most of the power is lost.
fn mostly(copper: &Copper, net: &Net, flow: &Flow, watts: f64) -> Mostly {
    let mut by_width: BTreeMap<(Layer, Nm), f64> = BTreeMap::new();
    for sheet in &net.sheets {
        let currents = sheet.currents(flow);
        let tracks = copper.picture.board.tracks.iter();
        for t in tracks.filter(|t| t.net == net.net && t.layer == sheet.layer) {
            let ends = [t.start, t.end].map(|p| net.at(p, t.layer, flow));
            let [Some(a), Some(b)] = ends else { continue };
            let middle = t.mid.unwrap_or_else(|| between(t.start, t.end, 0.5));
            let (dx, dy) = (
                f64::from(t.end.x) - f64::from(t.start.x),
                f64::from(t.end.y) - f64::from(t.start.y),
            );
            let part = f64::from(t.width) / 2.0 / dx.hypot(dy).max(1.0);
            let side = pt((-dy * part) as Nm, (dx * part) as Nm);
            let amps = sheet.across(middle + side, middle - side, &currents);
            *by_width.entry((t.layer, t.width)).or_insert(0.0) += (a - b).abs() * amps.abs();
        }
    }
    let vias: f64 = net.holes.iter().map(|h| net.over(h, flow) * net.through(h, flow)).sum();
    let rest = watts - vias - by_width.values().sum::<f64>();
    let tracks = by_width.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
    match tracks {
        Some(((layer, width), lost)) if lost >= vias && lost >= rest => {
            Mostly::Tracks { layer, width: f64::from(width) / f64::from(MM) }
        }
        _ if vias >= rest => Mostly::Vias,
        _ => Mostly::Areas,
    }
}

fn between(a: Pt, b: Pt, t: f64) -> Pt {
    let at = |a: Nm, b: Nm| (f64::from(a) + (f64::from(b) - f64::from(a)) * t) as Nm;
    pt(at(a.x, b.x), at(a.y, b.y))
}

/// The current through the ground of elements that only show those at their other ends.
pub(crate) fn ground_of(does: &Does, amps: &mut [f64]) {
    let is_one = matches!(does, Does::Linear { .. } | Does::Switching { .. });
    match (amps, is_one) {
        ([input, output, ground, _, back], true) => (*ground, *back) = (-*output, -*input),
        ([input, output, ground, ..], true) => *ground = -(*input + *output),
        _ => {}
    }
}
