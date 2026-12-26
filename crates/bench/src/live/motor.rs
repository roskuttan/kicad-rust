//! Motors on a running board, in the circuit as what they are: coils in which turning makes a voltage,
//! and a rotor that takes its time.
//!
//! Voltages stand for speeds: the node `w` of a motor has the voltage that its turning makes, and a
//! capacitor there is its mass. The current through its coils charges it, and what brakes it takes
//! from it. Where the rotor points to matters for steppers and motors with three phases: two more
//! nodes have the cosine and the sine of its angle, as seen from its coils.

use super::Feel;
use super::wired::{Catch, Fit, Output};
use ecad_chips::steps::{RESET, SLEEP, Stepping};
use crate::element::{Curve, Does, End};
use crate::view::View;
use crate::{Element, State, three};
use ecad_board::NetId;
use ecad_roles::{Kind, NetKind, PadRef};
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, SQRT_2, TAU};
use std::fmt::Write;

/// How long the current in the coils takes to come, for motors that run and for steppers, in seconds.
const COILS: f64 = 5e-4;
const STEP_COILS: f64 = 1.8e-3;
/// How long rotors take to come to speed, by themselves and with the blades of a fan.
const STARTS: f64 = 0.03;
const FAN_STARTS: f64 = 0.4;
/// What brakes them without a load, as part of the current when they stand.
const DRY: f64 = 0.08;
/// A fan takes this part of the current of its start while it runs.
const BLOWS: f64 = 0.4;
/// Below this part of its voltage a motor counts as standing.
const STANDS: f64 = 0.01;
/// How quickly the rotor of a stepper swings around its place, in radians a second, and at which
/// speed it makes the voltage of its coils, in electrical ones. Both as with usual ones of the size
/// NEMA 17: 0.4 Nm at 1.7 A and 2.6 V, and 54 g cm².
const SWINGS: f64 = 1350.0;
const MAKES: f64 = 800.0;
/// How much of its swinging it loses, and what brakes it, as part of the current of a coil.
const DAMPS: f64 = 0.05;
const STEP_DRY: f64 = 0.05;
/// Coils lose something in their iron: so many times their resistance is next to them.
const IRON: f64 = 60.0;
/// Pairs of poles of a motor with three phases, as most small ones have.
const PAIRS: f64 = 7.0;
/// How strongly drivers act on a current that is wrong, and how quickly on one that stays so.
const HOLDS: f64 = 4.0;
const CATCHES_UP: f64 = 2e-4;
/// What steppers behind them are usually made for: volts and amperes.
const HELD: (f64, f64) = (2.8, 1.5);
/// How much more error their coils and speeds bear than others. Not the angle, or it turns too slowly.
const CALM: f64 = 10.0;
/// A fan tells every half turn.
const TACHO: f64 = 2.0;
/// A field that is weaker than that part of the usual one points nowhere.
const WEAK: f64 = 0.2;
const OUT: f64 = 1e9;

/// What turns.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    /// Two wires, and runs as soon as it has a voltage.
    Plain,
    Fan,
    /// Goes on step by step.
    Stepper,
    /// Three phases and no brushes.
    Phases,
    /// Goes to an angle.
    Servo,
}

/// What a motor is made for, and what holds it back.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Made {
    pub volts: f64,
    /// When it stands, or through a coil of a stepper.
    pub amps: f64,
    /// Turns a minute without a load, or the steps that a stepper makes for a turn.
    pub speed: f64,
    /// Per cent of the most that it can move.
    pub load: f64,
}

/// A motor that runs.
#[derive(Clone, PartialEq, Debug)]
pub struct Turning {
    pub part: u32,
    pub sort: Sort,
    /// Turns a minute, less than 0 for the other way.
    pub speed: f64,
    /// How far it has turned since the start, in turns.
    pub turns: f64,
    /// Lately, through its strongest coil.
    pub amps: f64,
    /// Steps that a stepper should have made and hasn't.
    pub lost: u32,
    /// It has current and can't turn.
    pub is_stuck: bool,
}

/// A coil from one node to another, and where in the turn it pulls the rotor to.
#[derive(Clone, Debug)]
struct Coil {
    from: PadRef,
    /// The star of three phases has no pad.
    to: Option<PadRef>,
    angle: f64,
}

/// A motor at the pads of a part, or of a plug.
#[derive(Clone, Debug)]
pub(crate) struct Motor {
    pub part: u32,
    pub sort: Sort,
    pub made: Made,
    coils: Vec<Coil>,
    /// Of a fan: what tells its turns, and what sets its speed.
    tacho: Option<PadRef>,
    pace: Option<PadRef>,
    /// Why it is taken for one.
    pub says: String,
    /// The chips that drive it, if nothing catches the kick of its coils.
    pub open: Vec<u32>,
    /// Diodes against that, by what is at both ends.
    catches: Vec<[End; 2]>,
}

/// A plug that may be for a servo.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Arm {
    pub part: u32,
    pub signal: PadRef,
    pub supply: PadRef,
    pub ground: PadRef,
    pub is_told: bool,
}

/// An output that is made for motors.
#[derive(Clone, Debug)]
struct Side {
    net: NetId,
    /// Those of one bridge have the same.
    bridge: (u32, usize),
    /// Whether it also pulls up.
    pushes: bool,
    /// The upper and the lower end of its supply.
    ends: [End; 2],
    catch: Catch,
    /// Whether it holds the current, so that motors for less than its supply hang on it.
    holds: bool,
}

fn has(words: &str, all: &[&str]) -> bool {
    all.iter().any(|w| words.contains(w))
}

/// The first number with one of these units behind it, as in `12V`.
fn number(words: &str, units: &[(&str, f64)]) -> Option<f64> {
    let bytes = words.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() || i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let end = i + bytes[i..].iter().take_while(|b| b.is_ascii_digit() || **b == b'.').count();
        let unit = words[end..].trim_start();
        let is_it = |u: &&(&str, f64)| {
            let next = unit.strip_prefix(u.0).map(|rest| rest.bytes().next());
            next.is_some_and(|n| !n.is_some_and(|b| b.is_ascii_alphanumeric()))
        };
        if let Some((_, times)) = units.iter().find(is_it) {
            return words[i..end].trim_end_matches('.').parse::<f64>().ok().map(|n| n * times);
        }
        i = end;
    }
    None
}

/// The volts and amperes that the name of a motor tells.
fn told(words: &str) -> (Option<f64>, Option<f64>) {
    let volts = number(words, &[("V", 1.0), ("VDC", 1.0), ("VAC", 1.0)]);
    (volts, number(words, &[("A", 1.0), ("AMP", 1.0), ("MA", 1e-3)]))
}

/// What the name of a motor tells, and a usual one for that voltage for the rest.
fn made(sort: Sort, words: &str, rail: f64, is_single: bool) -> Made {
    // The best known one is 28BYJ-48, with 64 turns inside for one outside.
    let is_small = has(words, &["28BYJ"]) || sort == Sort::Stepper && is_single;
    let (volts, told) = told(words);
    // A tenth of a volt is nothing to a motor.
    let volts = volts.unwrap_or(if rail > 0.5 { (10.0 * rail).round() / 10.0 } else { 6.0 }).clamp(1.0, 60.0);
    let (amps, speed) = match sort {
        Sort::Plain => ((0.15 * volts).clamp(0.4, 3.0), 200.0),
        Sort::Fan => ((1.8 / volts).min(0.3) / BLOWS, 2500.0),
        Sort::Stepper if is_small => (0.5 / volts, 2048.0),
        Sort::Stepper => ((4.8 / volts).min(1.7), 200.0),
        Sort::Phases => ((0.5 * volts).clamp(1.0, 10.0), 4000.0),
        Sort::Servo => (0.0, 0.0),
    };
    let units: &[_] = if sort == Sort::Stepper {
        &[("STEPS", 1.0), ("STEP", 1.0)]
    } else {
        &[("RPM", 1.0), ("U/MIN", 1.0), ("R/MIN", 1.0), ("REV/MIN", 1.0)]
    };
    // The current of a fan is that while it runs.
    let times = if sort == Sort::Fan { 1.0 / BLOWS } else { 1.0 };
    Made {
        volts,
        amps: told.map_or(amps, |a| a * times).clamp(1e-3, 200.0),
        speed: number(words, units).unwrap_or(speed).clamp(1.0, 2e5),
        load: 0.0,
    }
}

/// The outputs of all chips and pairs of transistors that motors are driven with.
fn sides(view: &View, elements: &[Element], wired: &HashMap<u32, Fit>) -> Vec<Side> {
    let mut all = Vec::new();
    let mut parts: Vec<_> = wired.iter().filter_map(|(p, fit)| Some((*p, fit, fit.coils?))).collect();
    parts.sort_by_key(|p| p.0);
    for (part, fit, catch) in parts {
        let pads = view.by_number(part);
        let end = |pin: Option<usize>| pin.map_or_else(|| view.ground(part), |k| End::Pad(pads[k]));
        let mut single = 0;
        for (k, piece) in fit.pieces.iter().enumerate() {
            let bridge = match piece.outputs.len() {
                1 => {
                    single += 1;
                    100 + (single - 1) / 2
                }
                _ => k,
            };
            for output in &piece.outputs {
                let Output::Pin { pin, span, .. } = output else { continue };
                let net = view.net(pads[*pin]);
                if net != NetId::NONE {
                    let ends = [end(span.high), end(span.low)];
                    let pushes = piece.figures.pulls[0] && span.high.is_some();
                    all.push(Side { net, bridge: (part, bridge), pushes, ends, catch, holds: false });
                }
            }
        }
    }
    // Two transistors, one to the supply and one to ground, perhaps with a small resistor.
    let mut halves: HashMap<NetId, [Option<(u32, End, bool)>; 2]> = HashMap::new();
    for e in elements {
        let (ends, is_field) = match e.does {
            Does::Field { .. } => ([e.ends[0], e.ends[2]], true),
            Does::Bipolar { .. } => ([e.ends[0], e.ends[2]], false),
            _ => continue,
        };
        for [near, far] in [ends, [ends[1], ends[0]]] {
            let (Some(net), Some(other)) = (near.net(view), far.net(view)) else { continue };
            let is_foot = |n: NetId| view.roles.kind(n) == NetKind::Ground || view.is_low(n);
            let is_shunt = |e: &Element| {
                let ends = [e.ends[0].net(view), e.ends[e.ends.len().min(2) - 1].net(view)];
                matches!(e.does, Does::Resistor { ohms } if ohms < 1.0)
                    && ends.contains(&Some(other))
                    && ends.iter().flatten().any(|n| is_foot(*n))
            };
            let is_low = is_foot(other) || elements.iter().any(is_shunt);
            let is_high = view.roles.kind(other) == NetKind::Supply;
            if view.roles.kind(net) == NetKind::Signal && (is_low || is_high) {
                halves.entry(net).or_default()[usize::from(is_low)] = Some((e.part, far, is_field));
            }
        }
    }
    let mut halves: Vec<_> = halves.into_iter().collect();
    halves.sort_by_key(|h| h.0.0);
    for (net, [high, low]) in halves {
        let (Some((part, high, a)), Some((_, low, b))) = (high, low) else { continue };
        // Field transistors have such a diode in them, and here as well.
        let catch = if a && b { Catch::To(usize::MAX) } else { Catch::Outside };
        let is_new = all.iter().all(|s| s.net != net);
        if is_new {
            all.push(Side { net, bridge: (part, 0), pushes: true, ends: [high, low], catch, holds: false });
        }
    }
    all
}

/// A driver that turns a stepper on with each pulse, with its pads by what they are for.
#[derive(Clone, Debug)]
pub(crate) struct Stepper {
    pub part: u32,
    pub is: &'static Stepping,
    pub inputs: Vec<Option<PadRef>>,
    /// Both ends of each coil.
    pub outputs: Vec<PadRef>,
    pub supply: PadRef,
    pub reference: Option<PadRef>,
    /// What the resistors at its senses resist, in ohms.
    pub senses: Option<f64>,
    /// Whether its pins for reset and sleep are joined to each other and to nothing else.
    pub is_joined: bool,
}

impl Stepper {
    pub fn find(view: &View, elements: &[Element], part: u32) -> Option<Stepper> {
        let is = ecad_chips::steps::stepping(&view.names(part))?;
        let pads = view.by_number(part);
        let bare = |r: &PadRef| view.pin(*r).to_uppercase().replace(|c: char| !c.is_ascii_alphanumeric(), "");
        let is_used = |r: &PadRef| {
            view.net(*r) != NetId::NONE && view.on(view.net(*r)).iter().any(|o| o.part != part)
        };
        let named = |names: &str| {
            let is_it = |r: &&PadRef| names.split('|').any(|n| n == bare(r));
            let mut own = pads.iter().filter(is_it).copied().filter(is_used);
            own.next()
        };
        let resistor = |pad: PadRef| {
            if view.kind(pad) == NetKind::Ground {
                return Some(1e-3);
            }
            let nets = |e: &Element| [e.ends[0], e.ends[1]].map(|end| end.net(view));
            elements.iter().find_map(|e| match e.does {
                Does::Resistor { ohms } if nets(e).contains(&Some(view.net(pad))) => {
                    let is_ground = |n: &Option<NetId>| n.is_some_and(|n| view.roles.kind(n) == NetKind::Ground);
                    nets(e).iter().any(is_ground).then_some(ohms)
                }
                _ => None,
            })
        };
        let senses = is.senses.iter().find_map(|s| named(s)).and_then(resistor);
        let at = |k: usize| {
            let own = pads.iter().find(|r| is.pins[k].split('|').any(|n| n == bare(r)))?;
            Some(view.net(*own)).filter(|n| *n != NetId::NONE)
        };
        let (reset, sleep) = (at(RESET), at(SLEEP));
        Some(Stepper {
            is_joined: reset.is_some() && reset == sleep && named(is.pins[RESET]).is_none(),
            part,
            is,
            inputs: is.pins.iter().map(|p| named(p)).collect(),
            outputs: is.outputs.iter().map(|p| named(p)).collect::<Option<_>>()?,
            supply: named(is.supply)?,
            reference: named(is.reference),
            senses: if is.has_senses { senses } else { Some(0.0) },
        })
    }

    /// Whether its pins say how much current it lets through.
    pub fn is_set(&self) -> bool {
        self.senses.is_some() && (self.reference.is_some() || self.is.usual.is_some())
    }

    /// Whether the voltage at one of its pads matters.
    pub fn is_steady(&self, pad: PadRef) -> bool {
        self.outputs.contains(&pad) || self.supply == pad || self.reference == Some(pad)
    }

    fn sides(&self, view: &View) -> impl Iterator<Item = Side> {
        let ends = [End::Pad(self.supply), view.ground(self.part)];
        let nets: Vec<NetId> = self.outputs.iter().map(|p| view.net(*p)).collect();
        let part = self.part;
        nets.into_iter().zip(0..).map(move |(net, k)| Side {
            net, bridge: (part, k / 2), pushes: true, ends, catch: Catch::Inside, holds: true,
        })
    }

    /// Writes its two bridges, up to where they are switched on. Gives the node behind each.
    pub fn write(&self, node: &dyn Fn(End) -> String, ground: &str, out: &mut String) -> Vec<String> {
        let p = self.part;
        let supply = node(End::Pad(self.supply));
        // The capacitor that every one of them has next to it. Without, a cable would let it start
        // and stop without end.
        let _ = writeln!(
            out,
            "Vst{p}o st{p}o 0 1\nRst{p}g {supply} st{p}g 0.3\nCst{p}g st{p}g {ground} 1e-7"
        );
        if self.is_set() {
            let volts = self.reference.map(|r| format!("v({},{ground})", node(End::Pad(r))));
            let volts = volts.unwrap_or_else(|| format!("{:e}", self.is.usual.unwrap_or(0.0)));
            let ohms = self.is.divides * (self.senses.unwrap_or(0.0) + self.is.inside);
            let _ = writeln!(out, "Bst{p}l st{p}l 0 V=min({},max({volts},0)/{ohms:e})", ecad_chips::steps::MOST);
        } else {
            let _ = writeln!(out, "Bst{p}l st{p}l 0 V={}*v(st{p}x10)", ecad_chips::steps::MOST);
        }
        let mut nodes = Vec::new();
        for (k, x) in ecad_chips::steps::COILS.iter().enumerate() {
            // It switches quickly, and gets the current that it wants on average. What is still missing
            // adds up at the node `st…e`, but not without end when the supply is too low.
            let _ = writeln!(
                out,
                "Bst{p}w{k} st{p}w{k} 0 V=v(st{p}l)*(2*v(st{p}x{x})-1)\n\
                 Bst{p}e{k} 0 st{p}e{k} I=(v(st{p}w{k})-i(Vst{p}a{k}))/max(v(st{p}l),0.05)-(v(st{p}e{k})/2.5)**7\n\
                 Cst{p}e{k} st{p}e{k} 0 {CATCHES_UP:e} IC=0\nRst{p}e{k} st{p}e{k} 0 1e6\n\
                 Bst{p}m{k} st{p}m{k} 0 V=tanh({HOLDS}*(v(st{p}w{k})-i(Vst{p}a{k}))/max(v(st{p}l),0.05)+v(st{p}e{k}))\n\
                 Bst{p}a{k} st{p}a{k} {ground} V=0.5*max(v({supply},{ground}),0)*(1+v(st{p}m{k}))\n\
                 Bst{p}b{k} st{p}b{k} {ground} V=0.5*max(v({supply},{ground}),0)*(1-v(st{p}m{k}))\n\
                 Vst{p}a{k} st{p}a{k} st{p}c{k} 0\n\
                 Bst{p}s{k} {supply} {ground} I=v(st{p}m{k})*i(Vst{p}a{k})"
            );
            nodes.extend([format!("st{p}c{k}"), format!("st{p}b{k}")]);
        }
        nodes
    }
}

/// Finds the motors on a board and at its plugs, and what may be a servo.
pub(crate) fn find(
    view: &View,
    elements: &[Element],
    wired: &HashMap<u32, Fit>,
    steppers: &[Stepper],
    rest: &State,
) -> (Vec<Motor>, Vec<Arm>) {
    let mut sides = sides(view, elements, wired);
    sides.extend(steppers.iter().flat_map(|s| s.sides(view)));
    let volts = |end: End| end.net(view).and_then(|n| rest.volts.get(n.0 as usize)).copied().unwrap_or(0.0);
    let (mut motors, mut arms) = (Vec::new(), Vec::new());
    for part in (0..view.roles.parts.len() as u32).filter(|p| !view.is_absent(*p)) {
        let kind = view.part_kind(part);
        let names = view.names(part);
        let words = format!("{} {names}", view.part(part).reference.to_uppercase());
        // `Driver_Motor` is the name of a library, not of a part, but some have it in theirs.
        let is_named = has(&words, &["MOTOR", "FAN", "PUMP", "STEPPER", "28BYJ", "NEMA17", "NEMA 17", "SERVO"])
            && !has(&words, &["DRIVER", "CONTROLLER", "SHIELD", "MOTOR_AC"]);
        let is_plug = kind == Kind::Connector;
        if !(is_plug || is_named) || wired.contains_key(&part) || steppers.iter().any(|s| s.part == part) || ecad_chips::find(&names).is_some() {
            continue;
        }
        let mut pads = view.by_number(part);
        let number = |r: &PadRef| view.roles.pad(*r).number.parse::<u32>().unwrap_or(u32::MAX);
        pads.sort_by_key(number);
        pads.retain(|r| view.net(*r) != NetId::NONE);
        let of_kind = |k: NetKind| pads.iter().copied().find(|r| view.kind(*r) == k);
        let called = |all: &[&str]| pads.iter().copied().find(|r| all.contains(&&*view.pin(*r)));
        if arm(view, part, &pads, has(&words, &["SERVO"])).is_some_and(|a| {
            arms.push(a);
            true
        }) || has(&words, &["SERVO"])
        {
            continue;
        }
        let mut own: Vec<(PadRef, &Side)> = Vec::new();
        for &pad in &pads {
            let side = sides.iter().find(|s| s.net == view.net(pad));
            if let Some(side) = side.filter(|s| own.iter().all(|o| o.1.net != s.net)) {
                own.push((pad, side));
            }
        }
        let pushes = own.iter().all(|o| o.1.pushes);
        let coil = |from, to, angle| Coil { from, to: Some(to), angle };
        let supply = of_kind(NetKind::Supply);
        let is_fan = has(&words, &["FAN"]);
        let mut is_single = false;
        let (mut tacho, mut pace) = (None, None);
        let (sort, coils) = if is_fan && pads.len() >= 2 {
            let is_symbol = called(&["+"]).is_some();
            let plus = called(&["+"]).or(supply).unwrap_or(pads[usize::from(pads.len() > 2)]);
            let minus = called(&["-"]).or_else(|| of_kind(NetKind::Ground).filter(|_| !is_symbol));
            let minus = minus.or_else(|| pads.iter().copied().find(|p| *p != plus));
            let Some(minus) = minus.filter(|m| view.net(*m) != view.net(plus)) else { continue };
            tacho = called(&["TACHO", "TACH"]).or_else(|| pads.get(2).copied().filter(|_| !is_symbol));
            pace = called(&["PWM"]).or_else(|| pads.get(3).copied().filter(|_| !is_symbol));
            (Sort::Fan, vec![coil(plus, minus, 0.0)])
        } else {
            match own[..] {
                [(a, _), (b, _)] if pushes => (Sort::Plain, vec![coil(a, b, 0.0)]),
                [(a, _), (b, _), (c, _)] if pushes && pads.len() <= 4 => {
                    let turn = |from, k: f64| Coil { from, to: None, angle: k * TAU / 3.0 };
                    (Sort::Phases, vec![turn(a, 0.0), turn(b, 1.0), turn(c, 2.0)])
                }
                [first, ref others @ ..] if pushes && others.len() == 3 => {
                    // Two wires of a coil are at one bridge.
                    let mate = others.iter().position(|o| o.1.bridge == first.1.bridge).unwrap_or(0);
                    let mut rest: Vec<PadRef> = others.iter().map(|o| o.0).collect();
                    let mate = rest.remove(mate);
                    (Sort::Stepper, vec![coil(first.0, mate, 0.0), coil(rest[0], rest[1], FRAC_PI_2)])
                }
                [_, _, _, _] if supply.is_some() => {
                    // In the order of the outputs, as programs step through them.
                    let mut wires = own.clone();
                    let place = |o: &(PadRef, &Side)| sides.iter().position(|s| s.net == o.1.net);
                    wires.sort_by_key(place);
                    is_single = true;
                    let middle = supply.unwrap_or(wires[0].0);
                    let coils = wires.iter().zip(0..).map(|(w, k)| coil(middle, w.0, FRAC_PI_2 * f64::from(k)));
                    (Sort::Stepper, coils.collect())
                }
                _ if is_named || is_plug && pads.len() == 2 => {
                    // One that is only switched on.
                    let net_names: String = pads.iter().map(|r| view.net_name(view.net(*r)).to_uppercase() + " ").collect();
                    let is_called = is_named || has(&net_names, &["MOTOR", "PUMP", "MOT+", "MOT-", "MOT_"]);
                    let [a, b] = pads[..] else { continue };
                    if !is_called || view.net(a) == view.net(b) {
                        continue;
                    }
                    (Sort::Plain, vec![coil(a, b, 0.0)])
                }
                _ => continue,
            }
        };
        let rail = own.iter().map(|o| volts(o.1.ends[0]) - volts(o.1.ends[1])).fold(0.0, f64::max);
        let at_supply = supply.map_or(0.0, |s| volts(End::Pad(s)));
        let mut made = made(sort, &words, rail.max(at_supply), is_single);
        if sort == Sort::Stepper && own.iter().any(|o| o.1.holds) {
            let own = told(&words);
            made.volts = own.0.unwrap_or(HELD.0);
            made.amps = own.1.unwrap_or(HELD.1);
        }
        let mut motor = Motor {
            part, sort, made, coils, tacho, pace,
            says: String::new(), open: Vec::new(), catches: Vec::new(),
        };
        for (pad, side) in &own {
            motor.catch(view, elements, *pad, side);
        }
        motor.says = motor.told(is_named);
        motors.push(motor);
    }
    (motors, arms)
}

/// Three wires for a supply, a ground and what a chip tells are where servos are plugged in.
fn arm(view: &View, part: u32, pads: &[PadRef], is_told: bool) -> Option<Arm> {
    let of_kind = |k: NetKind| pads.iter().copied().find(|r| view.kind(*r) == k);
    let [_, _, _] = pads else { return None };
    let signal = of_kind(NetKind::Signal)?;
    let is_chip = |r: &PadRef| r.part != part && view.part_kind(r.part) == Kind::Chip;
    let is_led = view.on(view.net(signal)).iter().any(is_chip);
    (is_led || is_told).then_some(Arm {
        part,
        signal,
        supply: of_kind(NetKind::Supply)?,
        ground: of_kind(NetKind::Ground)?,
        is_told,
    })
}

impl Motor {
    /// All pads whose voltages matter.
    pub fn pads(&self) -> impl Iterator<Item = PadRef> + '_ {
        let coils = self.coils.iter().flat_map(|c| [Some(c.from), c.to]);
        coils.chain([self.tacho, self.pace]).flatten()
    }

    /// Sees to it that the current of a coil can go on when an output lets go.
    fn catch(&mut self, view: &View, elements: &[Element], pad: PadRef, side: &Side) {
        let own = End::Pad(pad);
        let [high, low] = side.ends;
        match side.catch {
            Catch::To(usize::MAX) => {}
            Catch::To(pin) => self.catches.push([own, End::Pad(view.by_number(side.bridge.0)[pin])]),
            Catch::Inside => self.catches.extend([[own, high], [low, own]]),
            Catch::Outside => {
                let is_there = elements.iter().any(|e| {
                    matches!(e.does, Does::Diode(Curve::Silicon | Curve::Schottky | Curve::Zener(_)))
                        && e.ends.iter().any(|end| end.net(view) == Some(side.net))
                });
                if !is_there {
                    if !self.open.contains(&side.bridge.0) {
                        self.open.push(side.bridge.0);
                    }
                    self.catches.extend([[own, high], [low, own]]);
                }
            }
        }
    }

    fn told(&self, is_named: bool) -> String {
        let Made { volts, amps, speed, .. } = self.made;
        let (volts, amps, running) = (three(volts), three(amps), three(amps * BLOWS));
        let what = match self.sort {
            Sort::Plain => format!("a motor for {volts} V with {amps} A when it stands and {speed:.0} turns a minute"),
            Sort::Fan => format!("a fan for {volts} V with {running} A and {speed:.0} turns a minute"),
            Sort::Stepper => format!("a stepper for {volts} V with {amps} A in each coil and {speed:.0} steps for a turn"),
            Sort::Phases => format!("a motor with three phases for {volts} V with {amps} A when it stands and {speed:.0} turns a minute"),
            Sort::Servo => String::new(),
        };
        let start = if is_named { "as usual" } else { "nothing tells what is plugged in here, so" };
        format!("{start} {what}, all of which can be changed")
    }

    /// Whether where its rotor points to matters.
    fn has_angle(&self) -> bool {
        matches!(self.sort, Sort::Stepper | Sort::Phases) || self.tacho.is_some()
    }

    /// Writes it into the circuit.
    pub fn write(&self, node: &dyn Fn(End) -> String, out: &mut String) {
        let m = self.part;
        let at = |p: PadRef| node(End::Pad(p));
        let figures = self.figures(true);
        let mut torque = Vec::new();
        for (k, coil) in self.coils.iter().enumerate() {
            let from = at(coil.from);
            let to = coil.to.map_or_else(|| format!("mo{m}n"), at);
            let from = match self.pace {
                // Its own chip switches it on for as much of the time as it is told.
                Some(_) => {
                    let _ = writeln!(
                        out,
                        "Bmo{m}x mo{m}x {to} V=v({from},{to})*v(mo{m}p)\nBmo{m}y {from} {to} I=i(Vmo{m}k{k})*v(mo{m}p)"
                    );
                    format!("mo{m}x")
                }
                None => from,
            };
            // The voltage that turning makes: that of a coil which the rotor passes.
            let turn = match self.sort {
                Sort::Plain | Sort::Fan => "1".to_owned(),
                _ => {
                    let (sin, cos) = coil.angle.sin_cos();
                    let times = if self.sort == Sort::Phases { 1.0 / 3.0_f64.sqrt() } else { 1.0 };
                    format!("({:e}*v(mo{m}s)+{:e}*v(mo{m}c))", -times * cos, times * sin)
                }
            };
            let _ = writeln!(
                out,
                "Rmo{m}k{k} {from} mo{m}a{k} {:e}\nLmo{m}k{k} mo{m}a{k} mo{m}b{k} {:e}\n\
                 Bmo{m}k{k} mo{m}b{k} mo{m}d{k} V=v(mo{m}w)*{turn}\nVmo{m}k{k} mo{m}d{k} {to} 0\n\
                 Rmo{m}i{k} {from} {to} {:e}",
                figures.ohms,
                figures.henries,
                IRON * figures.ohms
            );
            torque.push(format!("i(Vmo{m}k{k})*{turn}"));
        }
        let still = match self.sort {
            Sort::Stepper => 16.0 / MAKES * self.made.volts,
            _ => STANDS * self.made.volts,
        };
        let _ = writeln!(
            out,
            "Bmo{m}t 0 mo{m}w I={}\nCmo{m}w mo{m}w 0 {:e} IC=0\nRmo{m}w mo{m}w 0 {:e}\n\
             Imo{m}f 0 mo{m}f 1\nRmo{m}f mo{m}f 0 {:e}\nBmo{m}f mo{m}w 0 I=v(mo{m}f)*tanh(v(mo{m}w)/{still:e})\n\
             Imo{m}q 0 mo{m}q 1\nRmo{m}q mo{m}q 0 {:e}",
            torque.join("+"),
            figures.farads,
            figures.damps,
            figures.brakes,
            figures.turn
        );
        if self.sort == Sort::Fan {
            // Air takes the square of the speed.
            let Made { volts, amps, .. } = self.made;
            let top = volts * (1.0 - BLOWS);
            let _ = writeln!(
                out,
                "Bmo{m}g mo{m}w 0 I={:e}*v(mo{m}w)*abs(v(mo{m}w))",
                (BLOWS - 0.02) * amps / (top * top)
            );
        }
        if self.has_angle() {
            // The cosine and the sine of an angle that goes on as quickly as it turns, held at length 1.
            let w = format!("v(mo{m}q)*v(mo{m}w)");
            let hold = format!("500*(1-v(mo{m}c)*v(mo{m}c)-v(mo{m}s)*v(mo{m}s))");
            let _ = writeln!(
                out,
                "Bmo{m}c 0 mo{m}c I=1e-3*({hold}*v(mo{m}c)-{w}*v(mo{m}s))\nCmo{m}c mo{m}c 0 1e-3 IC=1\n\
                 Bmo{m}s 0 mo{m}s I=1e-3*({hold}*v(mo{m}s)+{w}*v(mo{m}c))\nCmo{m}s mo{m}s 0 1e-3 IC=0\n\
                 Rmo{m}c mo{m}c 0 1e9\nRmo{m}s mo{m}s 0 1e9"
            );
        }
        let minus = self.coils[0].to.map(at).unwrap_or_default();
        if let Some(tacho) = self.tacho.map(at) {
            // An open transistor, twice a turn.
            let _ = writeln!(
                out,
                "Bmo{m}h {tacho} {minus} I=v({tacho},{minus})/50*(0.5+0.5*tanh(20*v(mo{m}s)))\nRmo{m}h {tacho} {minus} 1e8"
            );
        }
        if let Some(pace) = self.pace.map(at) {
            // Open, it runs at full speed.
            let _ = writeln!(
                out,
                "Vmo{m}u mo{m}u {minus} 3.3\nRmo{m}u mo{m}u {pace} 10k\n\
                 Bmo{m}p 0 mo{m}p I=1e-3*(0.5+0.5*tanh(5*(v({pace},{minus})-1.4)))\n\
                 Rmo{m}p mo{m}p 0 1000\nCmo{m}p mo{m}p 0 5e-6"
            );
        }
        if !self.catches.is_empty() {
            let _ = writeln!(out, ".model mo{m}d D(Is=1e-11 N=1.2 Rs=0.03)");
        }
        for (k, [a, b]) in self.catches.iter().enumerate() {
            let _ = writeln!(out, "Dmo{m}x{k} {} {} mo{m}d", node(*a), node(*b));
        }
    }

    fn figures(&self, is_in: bool) -> Figures {
        let Made { volts, amps, speed, load } = self.made;
        let load = load / 100.0;
        let ohms = volts / amps;
        let turns = speed * TAU / 60.0;
        let (own, henries, farads, brakes, turn, damps) = match self.sort {
            Sort::Stepper => {
                let farads = MAKES * amps / (volts * SWINGS * SWINGS);
                let damps = 1.0 / (2.0 * DAMPS * SWINGS * farads);
                (ohms, STEP_COILS * ohms, farads, (STEP_DRY + load * SQRT_2) * amps, MAKES / volts, damps)
            }
            Sort::Fan => {
                let turn = TACHO * turns / (volts * (1.0 - BLOWS));
                (ohms, COILS * ohms, FAN_STARTS / ohms, (0.02 + load) * amps, turn, 1e9)
            }
            Sort::Phases => {
                // The current goes through two of them, and pulls at both.
                let turn = PAIRS * turns / (volts * (1.0 - DRY));
                (ohms / 2.0, COILS * ohms / 2.0, STARTS / ohms, (DRY + load) * amps, turn, 1e9)
            }
            _ => {
                let turn = turns / (volts * (1.0 - DRY));
                (ohms, COILS * ohms, STARTS / ohms, (DRY + load) * amps, turn, 1e9)
            }
        };
        let ohms = if is_in { own } else { OUT };
        Figures { ohms, henries, farads, brakes, turn, damps }
    }

    /// Electrical turns for one of its axis.
    fn pairs(&self) -> f64 {
        match self.sort {
            Sort::Stepper => self.made.speed / 4.0,
            Sort::Phases => PAIRS,
            Sort::Fan => TACHO,
            _ => 1.0,
        }
    }

    /// What of it can be changed.
    pub fn feels(&self) -> [Feel; 4] {
        let feel = |name, unit, least, most, value| Feel { name, unit, least, most, value };
        let Made { volts, amps, speed, load } = self.made;
        let is_step = self.sort == Sort::Stepper;
        [
            feel("load", "%", 0.0, 120.0, load),
            feel("made for", "V", 1.0, 60.0, volts),
            feel(if is_step { "coil current" } else { "stall current" }, "A", 0.02, 30.0, amps),
            match is_step {
                true => feel("steps a turn", "", 4.0, 4096.0, speed),
                false => feel("top speed", "/min", 1.0, 20000.0, speed),
            },
        ]
    }

    pub fn feel(&mut self, which: usize, value: f64) {
        let Feel { least, most, .. } = self.feels()[which];
        let value = value.clamp(least, most);
        *[&mut self.made.load, &mut self.made.volts, &mut self.made.amps, &mut self.made.speed][which] = value;
    }
}

/// What stands for it in the circuit.
#[derive(Clone, Copy, Debug)]
struct Figures {
    ohms: f64,
    henries: f64,
    farads: f64,
    brakes: f64,
    /// Electrical radians a second for each volt that it makes.
    turn: f64,
    damps: f64,
}

/// A motor of a board that runs, with the places of what stands for it.
#[derive(Clone, Debug)]
pub(crate) struct Spin {
    pub motor: Motor,
    pub is_in: bool,
    ohms: Vec<usize>,
    iron: Vec<usize>,
    henries: Vec<usize>,
    meters: Vec<usize>,
    farads: usize,
    damps: usize,
    brakes: usize,
    turn: usize,
    speed: usize,
    angle: Option<[usize; 2]>,
    turn_now: f64,
    /// Electrical radians since the start.
    gone: f64,
    /// How far the field of the coils is ahead of the rotor.
    ahead: Option<f64>,
    /// How many whole turns ahead it was when it first settled.
    first: Option<f64>,
    /// The time and the speed at the last step, and the time and the angle at the start of lately.
    before: (f64, f64),
    since: (f64, f64),
    squares: Vec<f64>,
}

impl Spin {
    pub fn new(motor: Motor, circuit: &ecad_sim::Live) -> Option<Spin> {
        let m = motor.part;
        let element = |name: &str| circuit.element(name);
        let each = |start: &str| -> Option<Vec<usize>> {
            (0..motor.coils.len()).map(|k| element(&format!("{start}mo{m}k{k}"))).collect()
        };
        let node = |end: &str| circuit.node(&format!("mo{m}{end}"));
        let angle = if motor.has_angle() { Some([node("c")?, node("s")?]) } else { None };
        Some(Spin {
            is_in: true,
            ohms: each("r")?,
            iron: (0..motor.coils.len()).map(|k| element(&format!("rmo{m}i{k}"))).collect::<Option<_>>()?,
            henries: each("l")?,
            meters: each("v")?,
            farads: element(&format!("cmo{m}w"))?,
            damps: element(&format!("rmo{m}w"))?,
            brakes: element(&format!("rmo{m}f"))?,
            turn: element(&format!("rmo{m}q"))?,
            speed: node("w")?,
            angle,
            turn_now: motor.figures(true).turn,
            gone: 0.0,
            ahead: None,
            first: None,
            before: (0.0, 0.0),
            since: (0.0, 0.0),
            squares: vec![0.0; motor.coils.len()],
            motor,
        })
    }

    /// Tells the circuit what has changed of it.
    pub fn tell(&mut self, circuit: &mut ecad_sim::Live) {
        let f = self.motor.figures(self.is_in);
        self.ohms.iter().for_each(|e| circuit.set(*e, f.ohms));
        self.iron.iter().for_each(|e| circuit.set(*e, (IRON * f.ohms).min(OUT)));
        self.henries.iter().for_each(|e| circuit.resize(*e, f.henries));
        circuit.resize(self.farads, f.farads);
        circuit.set(self.damps, f.damps);
        circuit.set(self.brakes, f.brakes);
        circuit.set(self.turn, f.turn);
        self.turn_now = f.turn;
    }

    /// Its coils and its speed needn't be as exact as signals: a thousandth is still less than one sees.
    pub fn calm(&self, circuit: &mut ecad_sim::Live) {
        self.henries.iter().chain([&self.farads]).for_each(|e| circuit.bear(*e, CALM));
    }

    /// From now on is lately.
    pub fn begin(&mut self, now: f64) {
        self.since = (now, self.gone);
        self.before.0 = now;
        self.squares.iter_mut().for_each(|s| *s = 0.0);
    }

    /// Follows it after each step of the circuit.
    pub fn follow(&mut self, circuit: &ecad_sim::Live) {
        let wrap = |a: f64| a - TAU * (a / TAU).round();
        let (now, took) = (circuit.time(), circuit.time() - self.before.0);
        let amps = |e: &usize| circuit.amps(*e, 0);
        for (sum, meter) in self.squares.iter_mut().zip(&self.meters) {
            *sum += amps(meter).powi(2) * took;
        }
        match self.angle.map(|a| a.map(|n| circuit.volts(n))) {
            None => {
                let speed = circuit.volts(self.speed) * self.turn_now;
                self.gone += 0.5 * (speed + self.before.1) * took;
                self.before = (now, speed);
            }
            Some([cos, sin]) => {
                self.gone += wrap(sin.atan2(cos) - self.gone);
                self.before.0 = now;
            }
        }
        if self.motor.sort != Sort::Stepper {
            return;
        }
        // The field points to where the rotor should be.
        let field = self.motor.coils.iter().zip(&self.meters).fold((0.0, 0.0), |sum, (coil, meter)| {
            let (sin, cos) = coil.angle.sin_cos();
            let i = amps(meter);
            (sum.0 + i * cos, sum.1 + i * sin)
        });
        if field.0.hypot(field.1) > WEAK * self.motor.made.amps {
            let ahead = field.1.atan2(field.0) - self.gone;
            let last = self.ahead.unwrap_or_else(|| wrap(ahead));
            let ahead = last + wrap(ahead - last);
            self.ahead = Some(ahead);
            // Where it settles first is right.
            if self.first.is_none() && wrap(ahead).abs() < 0.5 {
                self.first = Some((ahead / TAU).round());
            }
        }
    }

    pub fn turning(&self, now: f64) -> Turning {
        let took = (now - self.since.0).max(1e-9);
        let pairs = self.motor.pairs();
        let speed = (self.gone - self.since.1) / TAU / pairs / took * 60.0;
        let made = self.motor.made;
        let top = if self.motor.sort == Sort::Stepper { 0.0 } else { made.speed };
        let speed = if speed.abs() < 1.5 * STANDS * top { 0.0 } else { speed };
        let most = self.squares.iter().copied().fold(0.0, f64::max);
        let amps = (most / took).sqrt();
        let slips = self.first.zip(self.ahead).map_or(0.0, |(first, a)| (a / TAU).round() - first);
        Turning {
            part: self.motor.part,
            sort: self.motor.sort,
            speed,
            turns: self.gone / TAU / pairs,
            amps,
            lost: (4.0 * slips.abs()) as u32,
            is_stuck: top > 0.0 && speed == 0.0 && amps > 0.15 * made.amps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_tell_what_a_motor_is_made_for() {
        let of = |sort, words| made(sort, words, 9.0, false);
        let told = of(Sort::Plain, "M1 JGA25-370 12V 1.8A 280RPM");
        assert_eq!((told.volts, told.amps, told.speed), (12.0, 1.8, 280.0));
        // A usual one for the supply of its driver.
        let usual = of(Sort::Plain, "J3 CONN_01X02");
        assert_eq!((usual.volts, usual.speed), (9.0, 200.0));
        let fan = of(Sort::Fan, "M2 FAN 24 VDC 80MA");
        assert!((fan.volts - 24.0).abs() < 1e-9 && (fan.amps * BLOWS - 0.08).abs() < 1e-9);
        assert_eq!(of(Sort::Stepper, "M3 28BYJ-48 5V").speed, 2048.0);
        assert_eq!(number("A4988 SOIC-8", &[("A", 1.0)]), None);
    }
}
