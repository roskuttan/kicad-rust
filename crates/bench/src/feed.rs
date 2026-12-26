//! Finds out what each regulator makes from what.

use crate::element::{Curve, Does, End};
use crate::figures::{Loss, USUAL};
use crate::known::{self, Way};
use crate::module::Makes;
use crate::stand::{Builder, is_supply};
use crate::view::{Rails, View, is_called};
use crate::{Conflict, Grade};
use ecad_board::NetId;
use ecad_roles::{BondKind, Kind, NetKind, PadRef};
use ecad_schematic::PinKind;

/// What one loses that turns the sign of its input round with capacitors.
const MIRROR: Loss = Loss { efficiency: 0.95, ..USUAL };
/// What a linear regulator needs over itself, where it isn't known.
const DROP: f64 = 0.25;

const RESTS: &str = "a charger, taken as at rest, so that the battery feeds the board";

/// One output of a regulator.
#[derive(Clone, Debug)]
pub(crate) struct Output {
    pub part: u32,
    pub inputs: Vec<PadRef>,
    /// Where the current comes out.
    pub out: End,
    /// Where the voltage is made, which is behind the coil if there is one.
    pub sense: NetId,
    pub has_coil: bool,
    /// Whether the coil is before the switch, so that more comes out than goes in.
    pub is_up: bool,
    /// Whether the part has other outputs, so that its name says nothing about this one.
    pub is_one_of_many: bool,
}

const INPUTS: [&str; 7] = ["VIN", "IN", "PVIN", "VI", "INPUT", "AVIN", "VCCIN"];
const OTHER_INPUTS: [&str; 9] = ["V+", "VDD", "VCC", "VBUS", "D", "VBAT", "VS", "VSYS", "VCHG"];
const OUTPUTS: [&str; 10] =
    ["VOUT", "OUT", "VO", "OUTPUT", "VBUSOUT", "VREG", "LDO", "VSYS", "SYS", "VDDOUT"];
const NOT_POWER: [&str; 13] =
    ["SENSE", "SNS", "FB", "PG", "EN", "PGOOD", "FAULT", "ILIM", "SET", "VSET", "ADJ", "SS", "INT"];

/// The pads where a regulator takes its power from. The widest first, by net. `gives` are the nets
/// that it brings power to.
fn inputs(v: &View, part: u32, gives: &[NetId]) -> Vec<Vec<PadRef>> {
    let of = |names: &'static [&'static str]| {
        let mut found = v.by_net(part, |r| {
            let name = v.pin(r);
            let is_signal = matches!(v.roles.pad(r).pin, Some(PinKind::Output | PinKind::PowerOut));
            v.kind(r) != NetKind::Ground
                && !is_signal
                && !gives.contains(&v.net(r))
                && is_called(&name, names)
                && !is_called(&name, &NOT_POWER)
        });
        found.sort_by_key(|pads| std::cmp::Reverse(pads.len()));
        found
    };
    let found = of(&INPUTS);
    if found.is_empty() { of(&OTHER_INPUTS) } else { found }
}

/// What a regulator, or a chip that also makes a supply, has at its outputs.
pub(crate) fn outputs(v: &View, rails: &Rails, part: u32) -> Vec<Output> {
    if let Some(own) = v.module(part) {
        let output = |m: &Makes| Output {
            part,
            inputs: vec![own.input[0]],
            out: End::Pad(m.out),
            sense: v.net(m.out),
            has_coil: false,
            is_up: true,
            is_one_of_many: own.makes.len() > 1,
        };
        return own.makes.iter().map(output).collect();
    }
    let known = v.regulator(part);
    let is_regulator = v.part_kind(part) == Kind::Regulator;
    let gives = v.by_net(part, |r| {
        let name = v.pin(r);
        let is_named = is_regulator && is_called(&name, &OUTPUTS)
            || known.is_some_and(|k| k.way == Way::Switch) && name == "S";
        // Chips with a regulator inside, `3V3_OUT` or `VREG_VOUT`.
        let is_inside = is_supply(v, v.net(r)) && is_called(&name, &["OUT", "VOUT", "OUTPUT"]);
        (v.is_out(r) && is_supply(v, v.net(r)) || is_named || is_inside)
            && v.kind(r) != NetKind::Ground
            && !is_called(&name, &NOT_POWER)
            && !is_called(&name, &["V-", "V+"])
    });
    let nets: Vec<NetId> = gives.iter().map(|pads| v.net(pads[0])).collect();
    // One module can sit on two connectors.
    let mut takes: Vec<Vec<PadRef>> = v.twins(part).flat_map(|p| inputs(v, p, &nets)).collect();
    // Of several, the highest wins.
    let volts = |pads: &[PadRef]| rails.volts(v.net(pads[0])).unwrap_or(0.0);
    takes.sort_by(|a, b| volts(b).total_cmp(&volts(a)));
    let input: Vec<PadRef> = takes.iter().map(|pads| pads[0]).collect();
    let is_input = |rail: u32| input.iter().any(|&r| rails.of(v.net(r)) == rail);
    let mut out: Vec<Output> = Vec::new();
    let mut add = |out_end: End, sense: NetId, has_coil: bool, is_up: bool| {
        let is_new = !out.iter().any(|o| rails.of(o.sense) == rails.of(sense));
        if is_new && v.roles.kind(sense) != NetKind::Ground {
            let inputs = input.clone();
            out.push(Output {
                part,
                inputs,
                out: out_end,
                sense,
                has_coil,
                is_up,
                is_one_of_many: false,
            });
        }
    };
    let bonds = v.roles.bonds.iter();
    let coils = bonds.filter(|b| b.kind == BondKind::Switching && b.to.part == part);
    let mut steps_up = false;
    for bond in coils {
        let Some(far) = v.roles.other_side(bond.from) else { continue };
        let switching = v.net(bond.to);
        if !is_input(rails.of(v.net(far))) {
            add(End::Pad(bond.to), v.net(far), true, false);
            continue;
        }
        steps_up = true;
        // Behind the diode at the switching pin.
        for &r in v.on(switching).iter().filter(|r| v.part(r.part).kind == Kind::Diode) {
            for far in v.pads(r.part).filter(|&far| v.net(far) != switching) {
                let net = v.net(far);
                if net != NetId::NONE && v.roles.kind(net) != NetKind::Ground {
                    add(End::Pad(far), net, true, true);
                }
            }
        }
    }
    for pads in gives {
        let net = v.net(pads[0]);
        if !is_input(rails.of(net)) {
            add(End::Pad(pads[0]), net, steps_up, steps_up);
        }
    }
    let many = out.len() > 1;
    out.iter_mut().for_each(|o| o.is_one_of_many = many);
    out
}

/// The part of the voltage at `goal` that arrives at a net through resistors, some of which lead to
/// ground. `None` if none does.
fn divided(b: &Builder, rails: &Rails, net: NetId, goal: u32) -> Option<f64> {
    /// More would be something else than a divider.
    const MOST: usize = 12;
    enum At {
        Goal,
        Ground,
        Inside(usize),
    }
    let v = &b.view;
    let mut nets = vec![net];
    let mut joins: Vec<(At, At, f64)> = Vec::new();
    let mut next = 0;
    while next < nets.len() {
        let here = nets[next];
        for e in &b.elements {
            let Does::Resistor { ohms } = e.does else { continue };
            let (Some(x), Some(y)) = (e.ends[0].net(v), e.ends[1].net(v)) else { continue };
            let far = if x == here {
                y
            } else if y == here {
                x
            } else {
                continue;
            };
            let known = nets.iter().position(|n| *n == far);
            // From the other side it was seen before.
            if known.is_some_and(|k| k < next) || far == here {
                continue;
            }
            let at = if v.roles.kind(far) == NetKind::Ground {
                At::Ground
            } else if rails.of(far) == goal {
                At::Goal
            } else if let Some(k) = known {
                At::Inside(k)
            } else if nets.len() < MOST {
                nets.push(far);
                At::Inside(nets.len() - 1)
            } else {
                return None;
            };
            joins.push((At::Inside(next), at, 1.0 / ohms));
        }
        next += 1;
    }
    // Conductances, with the current from the goal in the last column.
    let n = nets.len();
    let mut m = vec![vec![0.0; n + 1]; n];
    for (a, b, g) in &joins {
        let At::Inside(a) = *a else { continue };
        m[a][a] += g;
        match *b {
            At::Goal => m[a][n] += g,
            At::Ground => {}
            At::Inside(b) => {
                m[b][b] += g;
                m[a][b] -= g;
                m[b][a] -= g;
            }
        }
    }
    for i in 0..n {
        let best = (i..n).max_by(|&a, &b| m[a][i].abs().total_cmp(&m[b][i].abs()))?;
        m.swap(i, best);
        if m[i][i].abs() < 1e-15 {
            return None;
        }
        for k in (0..n).filter(|&k| k != i) {
            let part = m[k][i] / m[i][i];
            for column in i..=n {
                m[k][column] -= part * m[i][column];
            }
        }
    }
    Some(m[0][n] / m[0][0]).filter(|part| (1e-3..0.9999).contains(part))
}

/// The voltage that the resistors at the feedback pin set.
fn by_feedback(b: &Builder, rails: &Rails, o: &Output, known: known::Regulator) -> Option<f64> {
    let v = &b.view;
    let held = known.feedback?;
    let names = ["FB", "VFB", "ADJ", "FEEDBACK", "FB+", "ADJUST"];
    let mut pins =
        v.pads(o.part).filter(|&r| is_called(&v.pin(r), &names) && v.net(r) != NetId::NONE);
    let net = v.net(pins.next()?);
    let goal = rails.of(o.sense);
    if rails.of(net) == goal {
        return None;
    }
    let part = divided(b, rails, net, goal)?;
    let volts = match known.way {
        Way::Adjust => held / (1.0 - part),
        _ => held / part,
    };
    (volts < 200.0).then_some(volts)
}

/// Whether the pin that turns a regulator on is held at ground.
fn is_off(v: &View, part: u32) -> bool {
    v.pads(part).any(|r| {
        let name = v.pin(r);
        let is_inverted = v.roles.pad(r).function.contains("~{");
        let turns_on = match &*name {
            "EN" | "ENABLE" | "CE" | "ON" => !is_inverted,
            "SHDN" | "SD" | "SHUTDOWN" => is_inverted,
            _ => false,
        };
        turns_on && v.kind(r) == NetKind::Ground
    })
}

impl Builder<'_> {
    /// Adds the outputs whose voltages are clear by now, and gives back the others. `guess`:
    /// nothing more will become clear.
    pub fn regulators(
        &mut self,
        rails: &mut Rails,
        waiting: Vec<Output>,
        conflicts: &mut Vec<Conflict>,
        guess: bool,
    ) -> Vec<Output> {
        let mut left = Vec::new();
        for o in waiting {
            if !self.regulator(rails, &o, conflicts, guess) {
                left.push(o);
            }
        }
        left
    }

    fn regulator(
        &mut self,
        rails: &mut Rails,
        o: &Output,
        conflicts: &mut Vec<Conflict>,
        guess: bool,
    ) -> bool {
        let v = self.view;
        let part = o.part;
        if let (Some(own), End::Pad(out)) = (v.module(part), o.out) {
            self.module(rails, part, &own, out, conflicts);
            return true;
        }
        let about = v.about(part);
        let known = v.regulator(part);
        // Whether it does something else as well, for which it takes current.
        let is_chip =
            self.elements.iter().any(|e| e.part == part && matches!(e.does, Does::Load { .. }));
        let Some(&input) = o.inputs.first() else {
            if !is_chip {
                self.say(part, Grade::Out, "which pin its power comes in at isn't known");
            }
            return true;
        };
        if known.is_some_and(|k| k.way == Way::Charger) {
            self.charger(part);
            let battery = v.by_net(part, |r| is_called(&v.pin(r), &["BAT", "VBAT", "BATT"]));
            if let Some(&battery) = battery.first().and_then(|pads| pads.first())
                && rails.of(v.net(battery)) != rails.of(o.sense)
            {
                self.add(part, Does::Switch { ohms: 0.03 }, [End::Pad(battery), o.out]);
            }
            return true;
        }
        // Half of the supply of a memory, for the ends of its lines.
        let is_half = is_called(&v.net_name(o.sense).to_uppercase(), &["VTT"]);
        if let Some(least) =
            o.inputs.iter().filter_map(|&r| rails.volts(v.net(r))).min_by(f64::total_cmp)
            && is_half
        {
            rails.learn(o.sense, least / 2.0);
        }
        let taken = o.inputs.iter().find_map(|&r| rails.volts(v.net(r)));
        let named = rails.volts(o.sense);
        let is_same =
            matches!((taken, named), (Some(a), Some(b)) if (a - b).abs() <= 0.05 * a.abs());
        let is_switch = known.is_some_and(|k| k.way == Way::Switch)
            || known.is_none() && ecad_intent::is_load_switch(v.footprint(part))
            || known.is_none() && is_same && !o.has_coil && !is_chip;
        if is_switch {
            // Only one that is made for that chooses among its inputs.
            let several = known.is_some();
            let inputs = if several { o.inputs.clone() } else { vec![input] };
            return self.load_switch(rails, &Output { inputs, ..o.clone() });
        }
        if known.is_some_and(|k| k.way == Way::Mirror) {
            let Some(taken) = taken.or(guess.then_some(5.0)) else { return false };
            rails.learn(o.sense, -taken);
            let does = Does::Switching { volts: -taken, loss: MIRROR, is_up: true };
            self.add(part, does, [End::Pad(input), o.out, v.ground(part), End::Net(o.sense)]);
            self.say(part, Grade::Known, format!("makes {:.3} V from its input", -taken));
            return true;
        }
        // What the part itself says counts, as the name of a net is only a wish.
        let fixed =
            known::fixed_volts(v.footprint(part).value()).filter(|_| !o.is_one_of_many && !is_chip);
        let divided =
            known.and_then(|k| by_feedback(self, rails, o, k)).filter(|_| !o.is_one_of_many);
        // Only one that makes a single voltage has it in its sheet.
        let told = || v.facts(part).filter(|f| f.all("vout").len() == 1)?.usual("vout");
        let made = divided.or(fixed).or_else(|| told().filter(|_| !o.is_one_of_many && !is_chip));
        let (volts, grade, why) = match (made, named) {
            (Some(made), Some(named)) if (made - named).abs() > 0.08 * named.abs() => {
                conflicts.push(Conflict {
                    part,
                    net: o.sense,
                    made,
                    named,
                    by_resistors: divided.is_some(),
                });
                (named, Grade::Guess, "as its net is called")
            }
            (Some(made), _) if divided.is_some() => (made, Grade::Known, "set by its resistors"),
            (Some(made), _) => (made, Grade::Known, "as its name says"),
            (None, Some(named)) => (named, Grade::Known, "as its net is called"),
            // The cores of chips that make their own supply.
            (None, None) if is_chip && guess => (1.2, Grade::Guess, ""),
            (None, None) if guess && is_supply(&v, o.sense) && !o.is_up => {
                (3.3, Grade::Guess, "which is a guess")
            }
            (None, None) if guess => {
                if !is_chip {
                    self.say(part, Grade::Out, "the voltage it makes isn't known");
                }
                return true;
            }
            (None, None) => return false,
        };
        rails.learn(o.sense, volts);
        let is_said = |words: &[&str]| words.iter().any(|w| about.contains(w));
        // Modules have their coil inside. Nobody burns the power of some amperes.
        let is_module = match known.map(|k| k.way) {
            Some(way) => way == Way::Switching,
            None if is_said(&["LDO", "LINEAR", "LOW DROPOUT", "LOW-DROPOUT"]) => false,
            None if is_said(&[
                "BUCK",
                "BOOST",
                "STEP-DOWN",
                "STEP DOWN",
                "DC-DC",
                "DC/DC",
                "SWITCHING",
            ]) =>
            {
                true
            }
            None => ecad_intent::regulator_amps(v.footprint(part)).is_some_and(|amps| amps > 1.5),
        };
        let is_known = known.is_some_and(|k| matches!(k.way, Way::Linear | Way::Adjust));
        let is_linear =
            !o.has_coil && !is_module && (is_known || taken.is_none_or(|t| t.abs() > volts.abs()));
        let does = if is_linear {
            let drop = known.and_then(|k| k.drop).unwrap_or(DROP);
            Does::Linear { volts, drop, ohms: known.and_then(|k| k.ohms).unwrap_or(0.0) }
        } else {
            let is_up = o.is_up || taken.is_some_and(|t| t < volts);
            Does::Switching { volts, loss: v.loss(part, taken.unwrap_or(0.0), volts), is_up }
        };
        if is_off(&v, part) {
            self.say(part, Grade::Value, "off, as its enable pin is at ground");
            self.off.push((part, o.sense));
            return true;
        }
        self.add(part, does, [End::Pad(input), o.out, v.ground(part), End::Net(o.sense)]);
        if let Some((normal, most)) = v.idle(part).filter(|_| is_linear && !is_chip) {
            self.add(part, Does::Load { normal, most, volts: 1.0 }, [End::Pad(input), v.ground(part)]);
        }
        let way = if is_linear { "linear" } else { "switching, on average" };
        if !is_chip {
            self.say(part, grade, format!("{way}, makes {} V, {why}", crate::three(volts)));
        }
        true
    }

    /// Something that fills a battery. It only does so when [`crate::Bench::charging`] asks.
    pub fn charger(&mut self, part: u32) {
        let v = self.view;
        let pad = |names: &[&str]| v.pads(part).find(|&r| is_called(&v.pin(r), names));
        let input = pad(&["VCC", "VIN", "IN", "VDD"]).filter(|&r| v.kind(r) != NetKind::Ground);
        let battery = pad(&["BAT", "VBAT", "BATT"]);
        // A resistor sets the current.
        let gain = v.regulator(part).and_then(|k| k.feedback);
        let set = pad(&["PROG", "ISET", "IPROG"]).map(|r| v.net(r)).and_then(|net| {
            self.elements.iter().find_map(|e| match e.does {
                Does::Resistor { ohms } => {
                    let ends = [e.ends[0].net(&v)?, e.ends[1].net(&v)?];
                    let is_low = |n: &NetId| v.roles.kind(*n) == NetKind::Ground;
                    (ends.contains(&net) && ends.iter().any(is_low)).then_some(ohms)
                }
                _ => None,
            })
        });
        let (Some(input), Some(battery), Some(gain), Some(ohms)) = (input, battery, gain, set)
        else {
            return self.say(part, Grade::Guess, RESTS);
        };
        let amps = gain / ohms;
        self.add(
            part,
            Does::Charger { amps },
            [End::Pad(input), End::Pad(battery), v.ground(part)],
        );
        let amps = crate::amps(amps);
        self.say(part, Grade::Known, format!("charges with {amps}, set by its resistor"));
    }

    /// Passes on the highest of its inputs.
    fn load_switch(&mut self, rails: &mut Rails, o: &Output) -> bool {
        let v = self.view;
        if let Some(volts) = o.inputs.iter().find_map(|&r| rails.volts(v.net(r))) {
            rails.learn(o.sense, volts);
        } else if let (Some(volts), &[input]) = (rails.volts(o.sense), &o.inputs[..]) {
            rails.learn(v.net(input), volts);
        }
        match o.inputs[..] {
            [input] => self.add(o.part, Does::Switch { ohms: 0.06 }, [End::Pad(input), o.out]),
            _ => {
                for &input in &o.inputs {
                    self.add(o.part, Does::Diode(Curve::Ideal), [End::Pad(input), o.out]);
                }
            }
        }
        self.say(o.part, Grade::Guess, "a switch for a supply, taken as on, with 0.06 Ω");
        true
    }
}
