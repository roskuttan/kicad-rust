//! The board over time: a live cable is plugged in, the supplies come up one after another, and then
//! all chips start to take their most at once.
//!
//! Regulators are taken on average, without the ripple of their switching. One that sees its output
//! too low adds current in proportion (as if it had a small resistance), and more and more the longer
//! it lasts (as if a coil were across that resistance). This is what the usual control of a regulator
//! comes to: with the figures of an example of TI (SLUA847) it gives the dip that is worked out there.

use crate::capacitor::{Make, make};
use crate::element::{Curve, Does, Element, End};
use crate::figures::{Edge, Loss};
use crate::guard::Guard;
use crate::input::{NOBODY, looks};
use crate::view::is_called;
use crate::{Bench, State};
use ecad_board::NetId;
use ecad_roles::{Kind, NetKind, PadRef};
use ecad_schematic::PinKind;
use ecad_sim::{Error, Method, Probe, Samples, Simulation};
use ecad_spice::{Dialect, Netlist};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::TAU;
use std::fmt::Write;

/// When the cable is plugged in, in seconds, and how fast the contact closes.
const PLUG: f64 = 1e-5;
const CONTACT: f64 = 1e-6;
/// How long the chips take their most.
const BURST: f64 = 1e-3;
/// The time that a board gets to come up. Longer ones are tried if some supply isn't there by then.
const TRIES: [f64; 3] = [0.01, 0.06, 0.4];

/// A supply counts as up when it has this part of its voltage.
const UP: f64 = 0.9;

/// The voltage from which on a pin turns a regulator on.
const ON: f64 = 1.2;
/// A regulator says that its output is good from this part of its voltage on.
const GOOD: f64 = 0.92;

/// How fast regulators follow their load, in hertz: with a coil, and without.
const SPEED: [f64; 2] = [5e4, 1e5];
/// How long they take to come up, in seconds.
const START: [f64; 2] = [1e-3, 2e-4];
/// The most they give if nothing tells, in amperes.
const MOST: [f64; 2] = [3.0, 1.0];
/// Regulators are made for so much at their output, in farads.
const MADE_FOR: (f64, f64) = (1e-6, 1e-4);
/// Below this part of its speed a regulator makes up for all of an error.
const SLOW: f64 = 4.0;

/// What stands across a coil or cable for fast changes, in ohms for each henry: with 1 µH it is the
/// 100 ohms of a cable. Without it, cutting a coil off would make millions of volts.
const COIL: f64 = 1e8;

/// What a cable resists and how much coil it is: ohms and henries for there and back.
struct Cable {
    ohms: f64,
    henries: f64,
}

/// One supply over time.
#[derive(Clone, PartialEq, Debug)]
pub struct Course {
    /// The net that people know it by.
    pub net: NetId,
    pub volts: Vec<f64>,
    /// What it comes to rest at.
    pub rest: f64,
    /// How long after plugging in it is up. None if it never is.
    pub up: Option<f64>,
    /// The furthest it gets from zero before the chips take their most.
    pub peak: f64,
    /// The least it has while they do, and what it still has at the end of that.
    pub dip: f64,
    pub sag: f64,
    /// The part on it that is made for the least, and how much that is, as far as this is known.
    pub weakest: Option<(u32, f64)>,
}

/// What comes in where the board is plugged in.
#[derive(Clone, PartialEq, Debug)]
pub struct Plugged {
    /// By its place in [`Bench::inputs`].
    pub input: usize,
    pub net: NetId,
    pub amps: Vec<f64>,
    /// The most that flows at first.
    pub peak: f64,
}

/// The board from being plugged in until all chips had their most for a while.
#[derive(Clone, PartialEq, Debug)]
pub struct Story {
    /// In seconds since the cable was plugged in, from a bit before.
    pub times: Vec<f64>,
    /// The first that is up comes first.
    pub courses: Vec<Course>,
    pub plugged: Vec<Plugged>,
    /// From when until when all chips take their most.
    pub burst: [f64; 2],
    /// What its regulators seem to wait for.
    pub(crate) waits: Waits,
}

/// Capacitors of one kind between the same two nodes.
struct Bank {
    farads: f64,
    make: Make,
    count: f64,
}

/// A regulator, as far as it matters over time.
struct Pace {
    /// How long it takes to come up.
    start: f64,
    /// The current that it adds for each volt that is missing.
    gain: f64,
    /// The same for each volt and second.
    growth: f64,
    /// In radians a second.
    speed: f64,
    most: f64,
}

/// What the circuit over time is made for.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Made<'a> {
    /// To come up for so many seconds, and then to have all chips take their most.
    Story(f64),
    /// To run on and on. What some elements do is written in `text` instead.
    Live { text: &'a str, without: &'a HashSet<usize>, moved: &'a HashSet<NetId> },
}

/// What a regulator waits for, besides its input.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Waits {
    /// For the pin that turns it on, and for the chip that drives this pin.
    Chips,
    /// Only for a pin that parts without a program pull up.
    Pins,
    Nothing,
}

impl Bench<'_> {
    /// Plugs the board in and lets it run. `rest` is [`crate::Work::Normal`] at rest,
    /// `most` [`crate::Work::Most`].
    pub fn story(&self, rest: &State, most: &State) -> Result<Story, String> {
        let mut best: Result<Story, String> = Err("nothing was tried".to_owned());
        let count = |s: &Story| s.courses.iter().filter(|c| c.up.is_some()).count();
        // Which chip turns what on is a guess. If two wait for each other by it, it is wrong.
        for waits in [Waits::Chips, Waits::Pins, Waits::Nothing] {
            for until in TRIES {
                let story = self.story_of(rest, most, waits, until);
                if story.as_ref().is_ok_and(|s| count(s) == s.courses.len()) {
                    return story;
                }
                let is_better = match (&story, &best) {
                    (Ok(new), Ok(old)) => count(new) > count(old),
                    (new, old) => new.is_ok() || old.is_err(),
                };
                if is_better {
                    best = story;
                }
            }
        }
        best
    }

    /// The same as text that any SPICE simulator reads.
    pub fn story_as_spice(&self, rest: &State, most: &State) -> String {
        self.over_time(rest, most, Waits::Chips, Made::Story(TRIES[0]))
    }

    fn story_of(
        &self,
        rest: &State,
        most: &State,
        waits: Waits,
        until: f64,
    ) -> Result<Story, String> {
        let text = self.over_time(rest, most, waits, Made::Story(until));
        let netlist = Netlist::parse(&text, Dialect::LTSPICE_PSPICE).map_err(|e| e.to_string())?;
        let mut simulation = Simulation::new(&netlist).map_err(|e| e.to_string())?;
        simulation.options_mut().method = Method::Gear;
        let view = self.view();
        let mut probes = Vec::new();
        let supplies = self.supplies(rest);
        for s in &supplies {
            let node = End::Net(s.net).node(&view, &HashMap::new());
            probes.push(simulation.voltage(&node).unwrap_or(Probe::Voltage(0)));
        }
        for input in &self.inputs {
            let source = format!("r{}", input.element);
            probes.push(simulation.current(&source).ok_or("a source got lost")?);
        }
        let analysis = netlist
            .analyses()
            .map_err(|e| e.to_string())?
            .into_iter()
            .next()
            .ok_or("no analysis")?;
        let results = match simulation.run(&analysis, &probes, &mut |_| true) {
            Ok(results) => results,
            Err(Error::Partly(why, _)) => return Err(why.to_string()),
            Err(why) => return Err(why.to_string()),
        };
        let times: Vec<f64> = results.axis.iter().map(|t| t - PLUG).collect();
        let of = |i: usize| match &results.samples[i] {
            Samples::Real(values) => values.clone(),
            Samples::Complex(_) => Vec::new(),
        };
        let burst = [until, until + BURST];
        let is_before = |t: f64| t < burst[0];
        let mut courses: Vec<Course> = Vec::new();
        for (i, s) in supplies.iter().enumerate() {
            let volts = of(i);
            let at_rest = rest.volts[s.net.0 as usize];
            if at_rest.abs() < 0.3 {
                continue;
            }
            let sign = at_rest.signum();
            let mut up = None;
            let (mut peak, mut dip, mut sag) = (0.0_f64, f64::INFINITY, 0.0);
            for (&t, &v) in times.iter().zip(&volts) {
                if is_before(t) {
                    // The last time that it gets there counts, if it falls again.
                    match v * sign >= UP * at_rest * sign {
                        true => up = up.or(Some(t)),
                        false => up = None,
                    }
                    peak = peak.max(v * sign);
                } else if t <= burst[1] {
                    dip = dip.min(v * sign);
                    sag = v;
                }
            }
            let (peak, dip) = (peak * sign, dip * sign);
            let weakest = self.weakest(s.net);
            courses.push(Course { net: s.net, volts, rest: at_rest, up, peak, dip, sag, weakest });
        }
        let first = |c: &Course| c.up.unwrap_or(f64::INFINITY);
        courses.sort_by(|a, b| first(a).total_cmp(&first(b)));
        let plugged = (0..self.inputs.len()).map(|input| {
            // The current into a source is that out of its other end.
            let amps: Vec<f64> = of(supplies.len() + input).iter().map(|a| -a).collect();
            let start = times.iter().zip(&amps).filter(|(t, _)| is_before(**t));
            let peak = start.map(|(_, a)| *a).fold(0.0, f64::max);
            Plugged { input, net: self.inputs[input].net, amps, peak }
        });
        let plugged = plugged.collect();
        Ok(Story { times, courses, plugged, burst, waits })
    }

    /// The cable, wires or cells that bring power. None if it comes up slowly, as from another board
    /// or from the sun.
    fn cable(&self, element: usize, ohms: f64) -> Option<Cable> {
        let view = self.view();
        let input = self.inputs.iter().find(|i| i.element == element);
        let part = input.and_then(|i| i.part);
        let about = part.map(|p| view.about(p)).unwrap_or_default();
        let name = input.map_or("", |i| view.net_name(i.net)).to_uppercase();
        // Boards that are put on one another first touch with ground, and have no cable between them.
        let is_no_cable = ["SOLAR", "JUMPER", "MEZZ", "SAMTEC", "BOARD-TO-BOARD", "BOARD TO BOARD"];
        let is_one = |w: &&str| name.contains(*w) || about.contains(*w);
        if is_no_cable.iter().any(is_one) || looks(&view, part?) < 3 {
            return None;
        }
        // The mains have no such cable, and come up within a wave.
        if input.is_some_and(|i| i.is_mains) {
            return None;
        }
        let is_battery = input.is_some_and(|i| i.cells > 0)
            || part.is_some_and(|p| view.part(p).kind == Kind::Battery);
        Some(if is_battery {
            Cable { ohms, henries: 2e-7 }
        } else if about.contains("USB") {
            Cable { ohms: 0.15, henries: 6e-7 }
        } else {
            // That to a power supply of the usual kind. With these a measured 24 V input with 22 µF
            // comes out right (Linear Technology, application note 88).
            Cable { ohms: 0.05, henries: 1e-6 }
        })
    }

    /// The nets that are as good as one with this one.
    fn is_joined(&self, end: End, rail: u32) -> bool {
        end.net(&self.view()).is_some_and(|n| self.rails.of(n) == rail)
    }

    /// How a regulator reacts. `amps`: what it gives when all chips take their most.
    fn pace(&self, e: &Element, amps: f64) -> Pace {
        let view = self.view();
        let kind = usize::from(matches!(e.does, Does::Linear { .. }));
        let limits = view.limits(e.part);
        let works = view.works(e.part);
        let told = view.rating(e.part);
        // They cut in a bit above what they are made for.
        // Its sheet says it, even if that is too little for the board.
        let usual = told.unwrap_or(MOST[kind]).max(1.2 * amps.abs()) * 1.3;
        let most = works.through.or(works.most).unwrap_or(usual);
        let made = match e.does {
            Does::Linear { volts, .. } | Does::Switching { volts, .. } => volts,
            _ => 0.0,
        };
        let rail = e.ends[3].net(&view).map(|n| self.rails.of(n));
        let own = self.elements.iter().filter_map(|c| {
            let Does::Capacitor { farads } = c.does else { return None };
            let is_low =
                |end: End| end.net(&view).is_none_or(|n| {
                    view.roles.kind(n) == NetKind::Ground || view.is_low(n)
                });
            let is_on = rail.is_some_and(|r| {
                self.is_joined(c.ends[0], r) && is_low(c.ends[1])
                    || self.is_joined(c.ends[1], r) && is_low(c.ends[0])
            });
            is_on.then(|| farads * make(&view, c.part, farads).left(made))
        });
        let farads = own.sum::<f64>().clamp(MADE_FOR.0, MADE_FOR.1);
        let speed = TAU * limits.speed.unwrap_or(SPEED[kind]);
        let gain = speed * farads;
        let start = limits.start.unwrap_or(START[kind]);
        Pace { start, gain, growth: gain * speed / SLOW, speed, most }
    }

    /// How a regulator follows its load: the current that it adds for each volt that is missing, the
    /// same for each volt and second, and how fast it is, in radians a second.
    pub(crate) fn follows(&self, e: &Element, amps: f64) -> (f64, f64, f64) {
        let Pace { gain, growth, speed, .. } = self.pace(e, amps);
        (gain, growth, speed)
    }

    /// The resistance and coil of the cable or wires that bring power.
    pub(crate) fn cable_of(&self, element: usize, ohms: f64) -> (f64, f64) {
        self.cable(element, ohms).map_or((ohms, 1e-7), |c| (c.ohms, c.henries))
    }

    /// The nets at the pins that turn a regulator on.
    pub(crate) fn enables(&self, e: &Element) -> Vec<NetId> {
        let view = self.view();
        let input = e.ends[0].net(&view);
        let mut nets: Vec<NetId> = Vec::new();
        for r in view.pads(e.part) {
            let is_inverted = view.roles.pad(r).function.contains("~{");
            let is_on = match &*view.pin(r) {
                "SHDN" | "SD" | "SHUTDOWN" => is_inverted,
                "CE" | "ON" => !is_inverted,
                name => !is_inverted && is_called(name, &["EN", "ENABLE", "RUN", "CHIP_EN"]),
            };
            let net = view.net(r);
            if is_on && net != NetId::NONE && Some(net) != input && !nets.contains(&net) {
                nets.push(net);
            }
        }
        nets
    }

    /// What has to be there before a regulator starts, besides its input: a net and the voltage that
    /// it needs.
    /// `moved` are nets that pins of chips move.
    fn turned_on_by(
        &self,
        e: &Element,
        rest: &State,
        waits: Waits,
        moved: &HashSet<NetId>,
    ) -> Option<(NetId, f64)> {
        let nets = self.enables(e);
        // With several it isn't clear which one belongs to this output.
        let &[net] = &nets[..] else { return None };
        if waits == Waits::Chips && moved.contains(&net) {
            return Some((net, ON));
        }
        let volts = rest.volts[net.0 as usize];
        if volts > 0.6 {
            return Some((net, ON.min(0.8 * volts))).filter(|_| waits != Waits::Nothing);
        }
        if waits != Waits::Chips {
            return None;
        }
        self.driver_of(e, net, rest).map(|(_, net, volts)| (net, volts))
    }

    /// The pins of chips that turn regulators on, as far as anything tells.
    pub(crate) fn wakers(&self, rest: &State) -> Vec<PadRef> {
        let is_regulator =
            |e: &&Element| matches!(e.does, Does::Linear { .. } | Does::Switching { .. });
        let found = self.elements.iter().filter(is_regulator).filter_map(|e| {
            let by =
                |net| self.driver_of(e, net, rest).filter(|_| rest.volts[net.0 as usize] <= 0.6);
            self.enables(e).into_iter().find_map(by)
        });
        found.map(|f| f.0).collect()
    }

    /// The pin of a chip that turns a regulator on by this net, with the supply of the chip and the
    /// voltage from which on it runs.
    fn driver_of(&self, e: &Element, net: NetId, rest: &State) -> Option<(PadRef, NetId, f64)> {
        let view = self.view();
        let is_able = |r: &PadRef| {
            use PinKind::{Bidirectional, OpenCollector, Output, TriState};
            let pin = view.roles.pad(*r).pin;
            r.part != e.part
                && matches!(pin, Some(Output | Bidirectional | TriState | OpenCollector))
        };
        let supply = |r: &PadRef| {
            let mut own = self.elements.iter().filter(|e| e.part == r.part);
            let load = own.find(|e| matches!(e.does, Does::Load { .. }))?;
            let net = load.ends[0].net(&view)?;
            let volts = rest.volts[net.0 as usize];
            // Not one that this regulator feeds itself.
            let is_own =
                e.ends[3].net(&view).is_some_and(|n| self.rails.of(n) == self.rails.of(net));
            (volts > 0.9 && !is_own).then_some((net, UP * volts))
        };
        let mut able = view.on(net).iter().filter(|r| is_able(r));
        able.find_map(|r| supply(r).map(|(net, volts)| (*r, net, volts)))
    }

    pub(crate) fn over_time(&self, rest: &State, most: &State, waits: Waits, made: Made) -> String {
        let view = self.view();
        let none = HashMap::new();
        let node = |end: End| end.node(&view, &none);
        let mut out =
            "* A board that is plugged in, and whose chips then take their most\n".to_owned();
        for (i, net) in self.board.nets.iter().enumerate().filter(|(_, n)| !n.is_empty()) {
            let _ = writeln!(out, "* n{i} is {}", net.replace(['\n', '\r'], " "));
        }
        let (is_live, stays) = match made {
            Made::Story(until) => {
                let burst = PLUG + until;
                let _ = writeln!(out, "Vburst burst 0 PULSE(0 1 {burst:e} 1u 1u {BURST:e} 1000)");
                (false, "1000 2000")
            }
            Made::Live { text, .. } => {
                out.push_str(text);
                (true, "1e12 2e12")
            }
        };
        let nothing = HashSet::new();
        let moved = match made {
            Made::Live { moved, .. } => moved,
            Made::Story(_) => &nothing,
        };
        // The coils of regulators count with them.
        let mut coils: HashSet<(String, String)> = HashSet::new();
        for e in &self.elements {
            if matches!(e.does, Does::Linear { .. } | Does::Switching { .. }) {
                let (a, b) = (node(e.ends[1]), node(e.ends[3]));
                coils.insert((b.clone(), a.clone()));
                coils.insert((a, b));
            }
        }
        let mut banks: BTreeMap<(String, String, String), Bank> = BTreeMap::new();
        for (i, e) in self.elements.iter().enumerate() {
            if matches!(made, Made::Live { without, .. } if without.contains(&i)) {
                continue;
            }
            let n: Vec<String> = e.ends.iter().map(|&end| node(end)).collect();
            match e.does {
                Does::Capacitor { farads } => {
                    if n[0] == n[1] {
                        continue;
                    }
                    let make = make(&view, e.part, farads);
                    // Ground is the second one.
                    let (a, b) = if n[0] > n[1] { (&n[0], &n[1]) } else { (&n[1], &n[0]) };
                    // Small ones make no difference among themselves.
                    let kind = match make {
                        Make::Steady => String::new(),
                        _ => format!("{make:?} {farads:e}"),
                    };
                    let new = Bank { farads: 0.0, make, count: 0.0 };
                    let bank = banks.entry((a.clone(), b.clone(), kind)).or_insert(new);
                    bank.farads += farads;
                    bank.count += 1.0;
                }
                Does::Coil { .. } if coils.contains(&(n[0].clone(), n[1].clone())) => {}
                Does::Coil { henries, .. } if is_live => {
                    e.write(i, false, false, &n, &mut out);
                    let _ = writeln!(out, "Rp{i} {} x{i} {:e}", n[0], henries * COIL);
                }
                Does::Load { .. } if is_live => {
                    e.write(i, false, false, &n, &mut out);
                }
                Does::Amplifier if is_live => {
                    crate::live::amplifier(i, &view.names(e.part), &n, &mut out);
                }
                Does::Load { normal, most, volts } => {
                    let _ = writeln!(
                        out,
                        "B{i} {a} {b} I=({normal:e}+{:e}*v(burst))*tanh(3*v({a},{b})/{volts})",
                        most - normal,
                        a = n[0],
                        b = n[1]
                    );
                }
                Does::Linear { .. } | Does::Switching { .. } => {
                    self.regulator_over_time(i, e, &n, (rest, most), waits, moved, &mut out);
                }
                Does::Amplifier | Does::Comparator { is_open: false } => {
                    let [_, _, output, high, low] = &n[..] else { continue };
                    let at = |k: usize| self.volts_of(rest, e.ends[k]);
                    // It stays where it is at rest.
                    let inside = at(2) - 50.0 * rest.amps[i][2];
                    let span = (at(3) - at(4)).max(0.1);
                    let part = ((inside - at(4)) / span).clamp(0.0, 1.0);
                    let _ = writeln!(
                        out,
                        "B{i} x{i} 0 V=v({low})+{part}*v({high},{low})\nV{i} x{i} y{i} 0\n\
                         R{i} y{i} {output} 50\nBh{i} {high} 0 I=max(0,i(V{i}))\n\
                         Bl{i} 0 {low} I=max(0,-i(V{i}))"
                    );
                }
                Does::Comparator { is_open: true } => {
                    let at = |k: usize| self.volts_of(rest, e.ends[k]);
                    if at(0) < at(1) {
                        let _ = writeln!(out, "R{i} {} {} 20", n[2], n[4]);
                    }
                }
                Does::Source { volts, ohms } => {
                    let (a, b) = (&n[0], &n[1]);
                    let Some(Cable { ohms, henries }) = self.cable(i, ohms) else {
                        let _ = writeln!(
                            out,
                            "V{i} x{i} {b} PULSE(0 {volts:e} {PLUG:e} 1m 1m {stays})\n\
                             R{i} {a} x{i} {ohms}"
                        );
                        continue;
                    };
                    let _ = writeln!(
                        out,
                        "V{i} x{i} {b} PULSE(0 {volts:e} {PLUG:e} {CONTACT:e} {CONTACT:e} {stays})\n\
                         L{i} x{i} y{i} {henries:e}\nR{i} {a} y{i} {ohms}"
                    );
                    if is_live {
                        let _ = writeln!(out, "Rp{i} x{i} y{i} {:e}", henries * COIL);
                    }
                }
                // Chips that switch a supply on do so slowly.
                Does::Switch { ohms } if self.is_slow(e) => {
                    let _ = writeln!(
                        out,
                        "Bs{i} 0 s{i} I=1e-6*min(1,50*max(0,tanh(5*(v({a})-1)))-50*v(s{i}))/{:e}\n\
                         Cs{i} s{i} 0 1u\nB{i} {a} {b} I=max(0,v({a})*v(s{i})-v({b}))/{ohms}",
                        START[0] / 2.0,
                        a = n[0],
                        b = n[1]
                    );
                }
                _ => {
                    e.write(i, false, false, &n, &mut out);
                }
            }
        }
        for (i, ((a, b, _), bank)) in banks.iter().enumerate() {
            let Bank { farads, make, count } = bank;
            let ohms = make.ohms(farads / count) / count;
            let own = make.write(*farads, &format!("v({a},b{i})"));
            let _ = writeln!(out, "Cb{i} {a} b{i} {own}\nRb{i} b{i} {b} {ohms:e}");
        }
        for (i, guard) in self.guards().iter().enumerate() {
            let (a, b) = (node(guard.from), node(guard.to));
            // One that is made for less than the supply has is something else.
            if self.volts_of(rest, guard.from).abs() < guard.volts {
                let Guard { volts, ohms, .. } = guard;
                let _ = writeln!(out, "Bz{i} {a} {b} I=max(0,v({a},{b})-{volts})/{ohms:e}");
            }
        }
        let end = match made {
            Made::Story(until) => PLUG + until + BURST + 0.5e-3,
            Made::Live { .. } => 1.0,
        };
        let _ = writeln!(
            out,
            ".options rshunt=1e10 method=gear\n.tran {:e} {end:e} 0 {:e} uic\n.end",
            end / 1000.0,
            end / 200.0
        );
        out
    }

    /// Whether an element is a chip that switches a supply on.
    fn is_slow(&self, e: &Element) -> bool {
        e.part != NOBODY && self.view().part_kind(e.part) == Kind::Regulator
    }

    pub(crate) fn volts_of(&self, state: &State, end: End) -> f64 {
        end.net(&self.view()).map_or(0.0, |n| state.volts[n.0 as usize])
    }

    /// Writes a regulator with how it starts, how fast it is, and the most that it gives.
    fn regulator_over_time(
        &self,
        i: usize,
        e: &Element,
        n: &[String],
        (rest, most): (&State, &State),
        waits: Waits,
        moved: &HashSet<NetId>,
        out: &mut String,
    ) {
        let [input, _, g, sense, ..] = n else { return };
        // What is isolated has a way back of its own.
        let back = n.get(4).unwrap_or(g);
        let (volts, is_up) = match e.does {
            Does::Linear { volts, .. } => (volts, false),
            Does::Switching { volts, is_up, .. } => (volts, is_up || volts < 0.0),
            _ => return,
        };
        let Pace { start, gain, growth, most: limit, .. } = self.pace(e, most.amps[i][1]);
        let is_negative = volts < 0.0;
        let set = volts.abs();
        // Seen from ground, away from zero.
        let made = if is_negative { format!("v({g},{sense})") } else { format!("v({sense},{g})") };
        let is_low = is_negative && matches!(e.does, Does::Linear { .. });
        let over = if is_low { format!("v({g},{input})") } else { format!("v({input},{back})") };
        // It waits for its input, and for the pin that turns it on.
        let at_input = self.volts_of(rest, e.ends[0]).abs();
        let wakes = match e.does {
            Does::Linear { .. } => (0.5 * at_input).min(1.5),
            _ => (0.7 * at_input).min(4.0),
        };
        let works = self.view().works(e.part);
        // Once it runs, it takes less to keep it going.
        let from = |edge: Edge| {
            format!("({:.4}-{:.4}*min(1,20*v(s{i})))", edge.up, edge.up - edge.down)
        };
        let wakes = works.input.map_or_else(|| format!("{wakes:.3}"), from);
        let mut is_on = format!("(0.5+0.5*tanh(20*({over}-{wakes})))");
        if let Some((net, least)) = self.turned_on_by(e, rest, waits, moved) {
            // Or it is the supply of the chip that turns it on.
            let is_pin = self.enables(e).contains(&net);
            let own = works.enable.filter(|_| is_pin);
            let least = own.map_or_else(|| format!("{least:.3}"), from);
            let net = End::Net(net).node(&self.view(), &HashMap::new());
            let _ = write!(is_on, "*(0.5+0.5*tanh(20*(v({net})-{least})))");
        }
        let reach = match e.does {
            Does::Linear { drop, ohms, .. } => format!("{over}-{drop}-{ohms:e}*i(V{i})"),
            Does::Switching { loss: Loss { follows: Some(usual), holds, .. }, .. } => {
                format!("{set:e}/{usual}*{over}-{holds:e}*i(V{i})")
            }
            _ if is_up => format!("{:e}", 2.0 * set),
            Does::Switching { loss, .. } => format!("{}*{over}", loss.most),
            _ => return,
        };
        // The limit of one that steps up is that of its switch.
        let limit = match is_up && !is_negative && works.through.is_some() {
            true => format!("{limit:e}*min(1,max(0,{over})/{set:e})"),
            false => format!("{limit:e}"),
        };
        let aim = match e.does {
            Does::Switching { loss: Loss { follows: Some(_), .. }, .. } => 2.0 * set,
            _ => set,
        };
        // `s` goes from 0 to 1 as it starts, `x` is the voltage that it aims at, `k` the current that
        // it has settled for.
        let _ = writeln!(
            out,
            "Bon{i} on{i} 0 V={is_on}\n\
             Bs{i} 0 s{i} I=1e-6*(v(on{i})*min(1,50*(1-v(s{i})))/{start:e}-(1-v(on{i}))*v(s{i})/1e-4)\n\
             Cs{i} s{i} 0 1u\n\
             Bx{i} x{i} 0 V=max(0,min({aim:e}*v(s{i}),{reach}))\n\
             Bk{i} 0 k{i} I=max(-v(k{i}),min({limit}-v(k{i}),1e-6*{growth:e}*(v(x{i})-{made})))\n\
             Ck{i} k{i} 0 1u"
        );
        let gives = format!("max(0,min({limit},{gain:e}*(v(x{i})-{made})+v(k{i})))");
        // Through a source without a voltage, which tells the current.
        let _ = match is_negative {
            false => writeln!(out, "Bo{i} {g} m{i} I={gives}\nV{i} m{i} {sense} 0"),
            true => writeln!(out, "Bo{i} m{i} {g} I={gives}\nV{i} {sense} m{i} 0"),
        };
        let _ = match e.does {
            Does::Linear { .. } if is_low => writeln!(out, "Bi{i} {g} {input} I=i(V{i})"),
            Does::Linear { .. } => writeln!(out, "Bi{i} {input} {g} I=i(V{i})"),
            Does::Switching { loss: Loss { efficiency, ohms, idle, .. }, .. } => writeln!(
                out,
                "Bi{i} {input} {back} I=(max(0,{made}*i(V{i}))/{efficiency}+{ohms:e}*i(V{i})^2)/max(0.5,v({input},{back}))+{idle:e}*tanh(v({input},{back}))"
            ),
            _ => Ok(()),
        };
        // One that steps up passes its input on before it starts.
        if is_up && !is_negative && n.len() == 4 && !self.has_diode_into(e) {
            let ideal = Element { part: e.part, does: Does::Diode(Curve::Schottky), ends: vec![] };
            ideal.write(100_000 + i, false, false, &[input.clone(), sense.clone()], out);
        }
        self.good(i, e, &made, set, out);
    }

    /// Whether a diode of its own brings the output of a regulator.
    fn has_diode_into(&self, e: &Element) -> bool {
        let view = self.view();
        let rail = e.ends[3].net(&view).map(|n| self.rails.of(n));
        self.elements.iter().any(|d| {
            matches!(d.does, Does::Diode(Curve::Schottky | Curve::Silicon))
                && rail.is_some_and(|r| self.is_joined(d.ends[1], r))
        })
    }

    /// The pin that says whether the output is good holds its net down until it is.
    fn good(&self, i: usize, e: &Element, made: &str, set: f64, out: &mut String) {
        let view = self.view();
        let is_one = |r: &PadRef| {
            is_called(&view.pin(*r), &["PG", "PGOOD", "POK", "PWRGD", "PWR_GOOD", "POWERGOOD"])
        };
        let outputs = self.elements.iter().filter(|o| {
            o.part == e.part && matches!(o.does, Does::Linear { .. } | Does::Switching { .. })
        });
        let Some(pad) = view.pads(e.part).find(is_one).filter(|_| outputs.count() == 1) else {
            return;
        };
        if view.on(view.net(pad)).len() < 2 || view.kind(pad) == NetKind::Ground {
            return;
        }
        let pin = End::Pad(pad).node(&view, &HashMap::new());
        let _ = writeln!(
            out,
            "Bg{i} {pin} 0 I=v({pin})/100*(0.5-0.5*tanh(50*({made}/{set:e}-{GOOD})))"
        );
    }
}

/// The resistance and coil across it that stand for a regulator, for tests.
#[cfg(test)]
mod tests {
    use super::*;

    /// The example of TI's SLUA847: 5 V, 47 µF, 50 kHz, 1 to 3 A. The least is 4.9 V after 6.5 µs.
    #[test]
    fn dips_as_worked_out_by_ti() {
        // Gm 1.3 mA/V, 8 A/V, 0.8 V at the feedback pin, 8.87 kΩ and 1.5 nF.
        let gain = 1.3e-3 * 8.0 * 0.8 * 8870.0 / 5.0;
        let growth = 1.3e-3 * 8.0 * 0.8 / 5.0 / 1.5e-9;
        // They fit what is taken here: 50 kHz with 47 µF, and a quarter of it.
        assert!((TAU * SPEED[0] * 47e-6 / gain - 1.0).abs() < 0.01);
        assert!((gain * TAU * SPEED[0] / SLOW / growth - 1.0).abs() < 0.07);
        let (mut volts, mut held, mut least, mut at) = (0.0, 0.0, 0.0, 0.0);
        let step = 1e-9;
        for i in 0..100_000 {
            held -= growth * volts * step;
            volts += (held - gain * volts - 2.0) / 47e-6 * step;
            if volts < least {
                (least, at) = (volts, i as f64 * step);
            }
        }
        assert!((least + 0.1).abs() < 0.003, "{least}");
        assert!((at - 6.46e-6).abs() < 2e-7, "{at}");
    }
}
