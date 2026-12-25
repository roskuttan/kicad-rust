//! What belongs around a chip.

use crate::around::{Far, State, alike, plain};
use crate::rules::{Rule, is_connector, is_regulator, rules};
use crate::table::{About, Fed, LARGE, Seen, Table, Values, What, abouts, family, notch, of_notch};
use crate::view::{Chip, Kind, Pin, View};
use ecad_roles::NetKind;
use ecad_schematic::PinKind;
use std::collections::{BTreeMap, BTreeSet};

/// How much the next wider group counts, in designs.
const TRUST: f64 = 1.5;

/// What speaks for a suggestion, in numbers.
pub const FACTS: usize = 26;
pub type Facts = [f64; FACTS];

#[derive(Clone, PartialEq, Debug)]
pub struct Suggestion {
    /// A place in `View::chips`.
    pub chip: usize,
    /// A place in `Chip::pins`.
    pub pin: usize,
    pub kind: Kind,
    pub far: Far,
    pub value: Option<f64>,
    /// How likely it is that an engineer would put it there, from 0 to 1.
    pub sure: f64,
    pub proof: Proof,
    /// Why, if a rule says so, and whether the datasheet has the last word on the value.
    pub why: Option<(&'static str, bool)>,
    pub facts: Facts,
}

/// Where a suggestion comes from: how many finished designs have the part, of how many.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Proof {
    pub with: u32,
    pub of: u32,
    pub on: Same,
}

/// What those designs have in common with this one.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Same {
    Chip,
    /// A chip whose name starts the same.
    Family,
    /// A pin of the same name on any chip.
    Pin,
    /// Nothing: only the rule speaks for it.
    #[default]
    Nothing,
}

/// The closest group with at least two designs, or with the part in one.
fn proof(levels: [(Same, u32, u32); 3]) -> Proof {
    let best = levels.into_iter().find(|(_, with, of)| *of >= 2 && *with > 0);
    let best = best.or_else(|| levels.into_iter().find(|(_, with, _)| *with > 0));
    best.map_or_else(Proof::default, |(on, with, of)| Proof { with, of, on })
}

/// A part that may belong on a pin.
struct Guess {
    facts: Facts,
    value: Option<f64>,
    proof: Proof,
    why: Option<(&'static str, bool)>,
}

/// Suggestions are weighed differently by what they are.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Sort {
    SmallOnSupply,
    LargeOnSupply,
    Pull,
    Series,
    Capacitor,
    Crystal,
    Other,
}

impl Sort {
    pub const ALL: [Sort; 7] = [
        Sort::SmallOnSupply,
        Sort::LargeOnSupply,
        Sort::Pull,
        Sort::Series,
        Sort::Capacitor,
        Sort::Crystal,
        Sort::Other,
    ];

    fn of(kind: Kind, far: &Far) -> Sort {
        match (kind, far) {
            (Kind::Resistor, Far::Ground | Far::Supply) => Sort::Pull,
            (Kind::Resistor, _) => Sort::Series,
            (Kind::Capacitor, _) => Sort::Capacitor,
            (Kind::Crystal, _) => Sort::Crystal,
            _ => Sort::Other,
        }
    }
}

/// How the facts are weighed, found by trying them on finished designs.
pub type Weights = [Facts; Sort::ALL.len()];

pub fn weigh(facts: &Facts, weights: &Facts) -> f64 {
    let sum: f64 = facts.iter().zip(weights).map(|(f, w)| f * w).sum();
    1.0 / (1.0 + (-sum).exp())
}

/// Values need more designs than parts do before they count: one design proves little.
const VALUE_TRUST: f64 = 3.0;

fn mode(levels: &[&Values]) -> Option<f64> {
    let mut sum: BTreeMap<i16, f64> = BTreeMap::new();
    for values in levels {
        let all: f64 = values.values().sum();
        if all > 0.0 {
            // Closer groups have the last word if they are large enough.
            let own = all / (all + VALUE_TRUST);
            sum.values_mut().for_each(|v| *v *= 1.0 - own);
            values.iter().for_each(|(k, n)| *sum.entry(*k).or_default() += own * n / all);
        }
    }
    sum.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|b| of_notch(b.0))
}

/// The odds of a share as a logarithm, kept from running off to infinity.
fn odds(p: f64) -> f64 {
    let p = p.clamp(0.005, 0.995);
    (p / (1.0 - p)).ln()
}

/// Fills in facts one after the other.
struct Sheet(Facts, usize);

impl Sheet {
    fn new() -> Sheet {
        Sheet([0.0; FACTS], 0)
    }

    fn put(&mut self, fact: f64) {
        self.0[self.1] = fact;
        self.1 += 1;
    }

    /// `k` of `n` designs, which weighs more the more there are.
    fn share(&mut self, k: f64, n: f64) {
        let trust = n / (n + TRUST);
        self.put(trust * odds((k + 0.05) / (n + 0.2)));
        self.put(trust);
    }
}

fn step(p: &mut f64, k: f64, n: f64) {
    *p = (k + TRUST * *p) / (n + TRUST);
}

impl Table {
    /// What may hang on a pin, with its facts and most likely value.
    fn on_pin(&self, chip: &Chip, pin: &Pin, net: &str, state: State) -> Vec<(What, Guess)> {
        let empty = Seen::default();
        let rules = rules(chip, pin);
        let connector = is_connector(chip);
        let chip = chip.name.as_str();
        let name = plain(&pin.name);
        let line = |about: &About| self.pins.get(about).unwrap_or(&empty);
        let [own, like, named, any] = abouts(chip, &pin.name);
        let kin = family(&self.pins, chip, &name, |a: &mut Seen, b| a.add(b, 1.0));
        let levels = [line(&any), line(&like), line(&named), &kin, line(&own)];
        let net = line(&About::Alike(alike(&plain(net))));
        let whats: BTreeSet<What> = levels[1..]
            .iter()
            .chain([&net])
            .flat_map(|l| l.with.keys().cloned())
            .chain(rules.iter().map(|r| (r.kind, r.far.clone())))
            .collect();
        let mut out = Vec::new();
        for what in whats {
            let seen = |l: &Seen| {
                let k = l.with.get(&what).map_or([0.0; 2], |w| w.designs);
                let (all_k, all_n) = (k[0] + k[1], l.designs[0] + l.designs[1]);
                // A pin with nothing on it yet may get anything later.
                if state == State::Open {
                    (all_k, all_n, all_k, all_n)
                } else {
                    (k[1], l.designs[1], all_k, all_n)
                }
            };
            let mut facts = Sheet::new();
            let (mut p, mut q) = (0.0, 0.0);
            for l in levels {
                let (k, n, all_k, all_n) = seen(l);
                step(&mut p, k, n);
                step(&mut q, all_k, all_n);
            }
            let rule: Option<&Rule> = rules.iter().find(|r| (r.kind, &r.far) == (what.0, &what.1));
            if rule.is_none() && p.max(q) < 0.03 && !net.with.contains_key(&what) {
                continue;
            }
            facts.put(1.0);
            facts.put(odds(p));
            facts.put(odds(q));
            for l in &levels[1..] {
                let (_, _, k, n) = seen(l);
                facts.share(k, n);
            }
            let (_, _, k, n) = seen(net);
            facts.share(k, n);
            facts.put(f64::from(state == State::Used));
            facts.put(f64::from(pin.kind == PinKind::Input));
            facts.put(f64::from(matches!(pin.kind, PinKind::OpenCollector | PinKind::OpenEmitter)));
            facts.put(f64::from(pin.kind == PinKind::Output));
            facts.put(f64::from(pin.kind == PinKind::PowerOut));
            facts.put(f64::from(pin.net.is_none()));
            facts.put(f64::from(what.1 == Far::Supply));
            facts.put(f64::from(connector));
            facts.put(f64::from(rule.is_some()));
            facts.put(rule.map_or(0.0, |r| odds(r.holds)));
            // What the rule says counts like a few designs.
            let ruled: Values =
                rule.and_then(|r| r.value).map(|v| (notch(v), 3.0)).into_iter().collect();
            let mut values: Vec<&Values> =
                levels.iter().filter_map(|l| l.with.get(&what)).map(|w| &w.values).collect();
            values.insert(values.len().min(2), &ruled);
            // What suits another chip can be wrong for this one, so such a value has to come from
            // designs with this chip.
            let own_only = matches!(what.0, Kind::Crystal | Kind::Inductor)
                || rule.is_some_and(|r| r.ask && r.value.is_none());
            if own_only {
                let known = levels[4].with.get(&what).filter(|w| w.projects >= 2);
                values = known.map(|w| &w.values).into_iter().chain([&ruled]).collect();
            }
            let of = |on, l: &Seen| (on, l.with.get(&what).map_or(0, |w| w.projects), l.projects);
            let proof = proof([
                of(Same::Chip, levels[4]),
                of(Same::Family, levels[3]),
                of(Same::Pin, levels[2]),
            ]);
            let why = rule.map(|r| (r.why, r.ask));
            let guess = Guess { facts: facts.0, value: mode(&values), proof, why };
            out.push((what, guess));
        }
        out
    }

    /// The capacitors of a supply: for each its facts and value, small ones first.
    fn on_supply(&self, chip: &Chip, pin: &Pin, pins: usize, chips: usize) -> Vec<(bool, Guess)> {
        let empty = Fed::default();
        let (connector, regulator) = (is_connector(chip), is_regulator(chip));
        let all = chip.pins.len() as f64;
        let chip = chip.name.as_str();
        let name = plain(&pin.name);
        let line = |about: &About| self.fed.get(about).unwrap_or(&empty);
        let [own, like, named, any] = abouts(chip, &pin.name);
        let kin = family(&self.fed, chip, &name, |a: &mut Fed, b| a.add(b, 1.0));
        let levels = [line(&any), line(&like), line(&named), &kin, line(&own)];
        let mut out = Vec::new();
        for large in 0..2 {
            let (mut each, mut some) = (0.0, 0.0);
            for l in levels {
                step(&mut each, l.count[large], if large == 1 { l.designs } else { l.pins });
                step(&mut some, l.some[large], l.designs);
            }
            let count = if large == 1 { each } else { each * pins as f64 };
            let value = mode(&levels.map(|l| &l.values[large]));
            let of = |on, l: &Fed| (on, l.with[large], l.projects);
            let proof = proof([
                of(Same::Chip, levels[4]),
                of(Same::Family, levels[3]),
                of(Same::Pin, levels[2]),
            ]);
            let most = if large == 1 { 3 } else { 1 + pins + pins / 2 };
            for nth in 1..=most.min(40) {
                let n = nth as f64;
                let mut facts = Sheet::new();
                facts.put(1.0);
                facts.put(odds(some));
                facts.put((count / n).ln().clamp(-4.0, 4.0));
                facts.put((count - n).clamp(-4.0, 4.0));
                facts.put(n.ln());
                facts.put((pins as f64).ln());
                facts.put((chips as f64).ln());
                facts.put(f64::from(nth == 1));
                let own = levels[4];
                facts.share(own.some[large], own.designs);
                facts.share(levels[2].some[large], levels[2].designs);
                facts.put(f64::from(pin.kind == PinKind::PowerOut));
                facts.put(f64::from(pin.kind == PinKind::PowerIn));
                facts.put(f64::from(connector));
                facts.put(f64::from(regulator));
                facts.put(all.ln());
                facts.put(f64::from(regulator && nth == 1));
                out.push((large == 1, Guess { facts: facts.0, value, proof, why: None }));
            }
        }
        out
    }

    /// Everything that may belong around the chips, whether or not it is there already.
    pub fn suggest(&self, view: &View, weights: &Weights, least: f64) -> Vec<Suggestion> {
        let users = view.users();
        let supplies = view.supplies();
        let mut on_net = vec![0; view.kinds.len()];
        supplies.iter().flatten().for_each(|s| on_net[s.net] += 1);
        let mut out = Vec::new();
        for (c, chip) in view.chips.iter().enumerate() {
            let mut nets = BTreeSet::new();
            for (i, p) in chip.pins.iter().enumerate() {
                let Some(state) = view.state(c, i, &users) else { continue };
                if p.net.is_some_and(|n| !nets.insert(n)) {
                    continue;
                }
                let net = p.net.map_or("", |n| &view.names[n]);
                for ((kind, far), g) in self.on_pin(chip, p, net, state) {
                    let sure = weigh(&g.facts, &weights[Sort::of(kind, &far) as usize]);
                    let Guess { facts, value, proof, why } = g;
                    out.push(Suggestion {
                        chip: c,
                        pin: i,
                        kind,
                        far,
                        value,
                        sure,
                        proof,
                        why,
                        facts,
                    });
                }
            }
            for s in supplies[c].iter().filter(|s| view.kinds[s.net] == NetKind::Supply) {
                let pin = s.pins[0];
                for (large, g) in self.on_supply(chip, &chip.pins[pin], s.pins.len(), on_net[s.net])
                {
                    let sort = if large { Sort::LargeOnSupply } else { Sort::SmallOnSupply };
                    let sure = weigh(&g.facts, &weights[sort as usize]);
                    let (kind, far) = (Kind::Capacitor, Far::Ground);
                    let Guess { facts, value, proof, why } = g;
                    out.push(Suggestion {
                        chip: c,
                        pin,
                        kind,
                        far,
                        value,
                        sure,
                        proof,
                        why,
                        facts,
                    });
                }
            }
        }
        out.retain(|s| s.sure >= least);
        out
    }
}

impl Suggestion {
    pub fn sort(&self, view: &View) -> Sort {
        let net = view.chips[self.chip].pins[self.pin].net;
        if net.is_some_and(|n| view.kinds[n] == NetKind::Supply) {
            if is_large(self.value) { Sort::LargeOnSupply } else { Sort::SmallOnSupply }
        } else {
            Sort::of(self.kind, &self.far)
        }
    }
}

pub fn is_large(value: Option<f64>) -> bool {
    value.is_some_and(|v| v > LARGE)
}
