//! How quiet the supplies are. Chips take their current in steps, and regulators with a coil switch
//! on and off all the time. How much of it comes through at a chip depends on the capacitors, on
//! where they are, and on the copper in between.
//!
//! Every supply becomes a small circuit: its capacitors with what they lose under voltage, their
//! resistance and the coil that their bodies are, the copper between all parts as coils over the
//! planes of ground ([`ecad_copper::Loops`]), its beads, filter coils and cables, and its regulator,
//! which only follows slow changes. That is solved for each of many frequencies.
//!
//! Capacitance inside of chips isn't known. It takes over at high frequencies, so what boards can do
//! ends at [`ABOVE`].

use crate::capacitor::make;
use crate::element::{Does, Element, End};
use crate::known;
use crate::{Bench, State};
use ecad_board::NetId;
use ecad_copper::{Grounds, Loops, Picture};
use ecad_geom::MM;
use ecad_roles::{Kind, NetKind, PadRef};
use ecad_signal::current::loop_over_plane;
use ecad_sim::Complex;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

/// From where to where is looked, in hertz, and how closely.
const FROM: f64 = 1e4;
const TO: f64 = 1e8;
const PER_DECADE: f64 = 24.0;
/// Above this, chips live from what is inside of them and of their packages.
const ABOVE: f64 = 3e7;
/// The part of its most that a chip takes in one step.
const STEP: f64 = 0.5;
/// How often regulators switch if it isn't known.
const SWITCHES: f64 = 5e5;
/// How fast they switch from on to off, in seconds.
const EDGE: f64 = 1e-8;
/// Above so many times its speed a regulator doesn't answer any more.
const GIVES_UP: f64 = 3.0;
/// From here on fast currents only use the skin of the copper, in hertz.
const SKIN: f64 = 3.5e6;
/// How far the first plate of a ceramic capacitor is above the board, in millimetres.
const LIFTED: f64 = 0.15;
/// Ripple is told without the spikes of each switching, which are much faster than this, in hertz.
const SEEN: f64 = 1e7;
/// Points in one turn of what a regulator does.
const TURN: usize = 512;

/// What a chip has of one of its supplies.
#[derive(Clone, PartialEq, Debug)]
pub struct Quiet {
    pub part: u32,
    pub net: NetId,
    /// How much its current changes at once, in amperes.
    pub step: f64,
    /// The impedance of the supply at its pins, in ohms, for each of [`Noise::hertz`].
    pub ohms: Vec<f32>,
    /// Where it is highest, up to [`ABOVE`].
    pub worst: (f64, f64),
}

impl Quiet {
    /// The most that steps of the chip make of noise, in volts.
    pub fn volts(&self) -> f64 {
        self.step * self.worst.1
    }
}

/// What a switching regulator leaves on a supply.
#[derive(Clone, PartialEq, Debug)]
pub struct Ripple {
    pub part: u32,
    /// Whether it takes its power from this supply, rather than bringing it.
    pub is_input: bool,
    pub hertz: f64,
    pub is_guess: bool,
    /// How much its current goes up and down.
    pub amps: f64,
    /// How much the voltage goes up and down at its largest capacitor.
    pub volts: f64,
    /// The chip that sees the most of it.
    pub at: Option<(u32, f64)>,
}

/// One supply, with all that hangs on it through beads and coils.
#[derive(Clone, PartialEq, Debug)]
pub struct Hum {
    pub net: NetId,
    pub volts: f64,
    /// Those with the most noise of their own first.
    pub chips: Vec<Quiet>,
    pub ripples: Vec<Ripple>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Noise {
    pub hertz: Vec<f64>,
    pub supplies: Vec<Hum>,
    /// Whether the board has a plane of ground. Without one the way back is only a guess.
    pub has_plane: bool,
}

/// Something between two places, or between one and ground.
#[derive(Clone, Copy, Debug)]
enum Link {
    Series {
        ohms: f64,
        henries: f64,
        farads: f64,
    },
    /// `ohms` for steady currents, and as much as `most` for fast ones.
    Bead {
        ohms: f64,
        most: f64,
    },
    Regulator {
        gain: f64,
        growth: f64,
        speed: f64,
    },
}

impl Link {
    /// What flows through it at one volt.
    fn gives(self, turn: f64) -> Complex {
        let one = Complex::new(1.0, 0.0);
        match self {
            Link::Series { ohms, henries, farads } => {
                let back = if farads > 0.0 { 1.0 / (turn * farads) } else { 0.0 };
                one / Complex::new(ohms.max(1e-5), turn * henries - back)
            }
            Link::Bead { ohms, most } => {
                // Coil and resistance of the core are alike at about 60 MHz.
                let coil = Complex::new(0.0, turn * most / (TAU * 6e7));
                one / (Complex::new(ohms, 0.0)
                    + coil * Complex::new(most, 0.0) / (coil + most.into()))
            }
            Link::Regulator { gain, growth, speed } => {
                Complex::new(gain, -growth / turn) / Complex::new(1.0, turn / (GIVES_UP * speed))
            }
        }
    }
}

/// A current that a regulator sends into a place.
struct Pulse {
    place: usize,
    ripple: Ripple,
    /// The current over one turn.
    shape: Vec<f64>,
}

/// A supply as a circuit.
#[derive(Default)]
struct Web {
    /// By part and net: the place, and its pads.
    places: Vec<(u32, NetId)>,
    index: HashMap<(u32, NetId), usize>,
    links: Vec<(usize, Option<usize>, Link)>,
    coppers: Vec<(Vec<usize>, Loops)>,
}

impl Web {
    fn place(&mut self, part: u32, net: NetId) -> usize {
        *self.index.entry((part, net)).or_insert_with(|| {
            self.places.push((part, net));
            self.places.len() - 1
        })
    }

    /// The voltages at `at` for a current of 1 A into each of `from`, one row for each of these.
    fn solve(&self, hertz: f64, from: &[usize], at: &[usize]) -> Vec<Vec<Complex>> {
        let (n, turn) = (self.places.len(), TAU * hertz);
        // The lower half of a matrix that is the same along both sides of its diagonal.
        let mut m = vec![Complex::default(); n * n];
        for i in 0..n {
            m[i * n + i] = 1e-9.into();
        }
        for (own, loops) in &self.coppers {
            // Copper resists as well, more so where currents only use its skin.
            let ohms = loops.ratio * (1.0 + hertz / SKIN).sqrt();
            let factor = Complex::new(1.0, 0.0) / Complex::new(ohms, turn);
            for (i, &a) in own.iter().enumerate() {
                for (j, &b) in own.iter().enumerate().filter(|(_, b)| **b <= a) {
                    m[a * n + b] += factor * loops.growth[i * loops.count + j].into();
                }
            }
        }
        for &(a, b, link) in &self.links {
            let gives = link.gives(turn);
            m[a * n + a] += gives;
            if let Some(b) = b {
                m[b * n + b] += gives;
                m[a.max(b) * n + a.min(b)] -= gives;
            }
        }
        // Into a lower half with ones on its diagonal, and what stands on the diagonal.
        let mut own = vec![Complex::default(); n];
        for i in 0..n {
            let (above, row) = m.split_at_mut(i * n);
            for j in 0..i {
                let other = &above[j * n..j * n + j];
                let done = dot(&row[..j], other);
                row[j] -= done;
            }
            let mut sum = row[i];
            for j in 0..i {
                let scaled = row[j] / own[j];
                sum -= scaled * row[j];
                row[j] = scaled;
            }
            own[i] = sum;
        }
        let column = |&from: &usize| {
            let mut x = vec![Complex::default(); n];
            x[from] = 1.0.into();
            for i in from + 1..n {
                let done = dot(&m[i * n + from..i * n + i], &x[from..i]);
                x[i] -= done;
            }
            x.iter_mut().zip(&own).for_each(|(x, own)| *x = *x / *own);
            for i in (0..n).rev() {
                let value = x[i];
                for (x, factor) in x[..i].iter_mut().zip(&m[i * n..i * n + i]) {
                    *x -= *factor * value;
                }
            }
            at.iter().map(|&a| x[a]).collect()
        };
        from.iter().map(column).collect()
    }
}

fn dot(a: &[Complex], b: &[Complex]) -> Complex {
    let (mut re, mut im) = (0.0, 0.0);
    for (a, b) in a.iter().zip(b) {
        re += a.re * b.re - a.im * b.im;
        im += a.re * b.im + a.im * b.re;
    }
    Complex::new(re, im)
}

/// A current that rises for `duty` of a turn and falls for the rest, around zero.
fn triangle(amps: f64, duty: f64) -> Vec<f64> {
    let at = |i: usize| {
        let t = i as f64 / TURN as f64;
        let part = if t < duty { t / duty } else { (1.0 - t) / (1.0 - duty) };
        amps * (part - 0.5)
    };
    (0..TURN).map(at).collect()
}

/// A current that flows for `duty` of a turn, and rises by `more` while it does.
fn pulse(amps: f64, more: f64, duty: f64) -> Vec<f64> {
    let at = |i: usize| {
        let t = i as f64 / TURN as f64;
        if t < duty { amps + more * (t / duty - 0.5) } else { 0.0 }
    };
    (0..TURN).map(at).collect()
}

/// How far a voltage goes up and down, from a current with a shape through `ohms` at each frequency
/// of a grid.
fn swing(shape: &[f64], hertz: f64, grid: &[f64], ohms: &[Complex]) -> f64 {
    let mut volts = vec![0.0; TURN];
    let last = ((TO / hertz) as usize).min(TURN / 4);
    for k in 1..=last {
        let turns = |i: usize| TAU * ((k * i) % TURN) as f64 / TURN as f64;
        let mut own = Complex::default();
        for (i, amps) in shape.iter().enumerate() {
            let (sin, cos) = turns(i).sin_cos();
            own += Complex::new(amps * cos, -amps * sin);
        }
        // Steps take their time.
        let edge = TAU / 2.0 * k as f64 * hertz * EDGE;
        let soft = if edge > 1e-6 { edge.sin() / edge } else { 1.0 };
        let own = own * between(grid, ohms, k as f64 * hertz) * (2.0 * soft / TURN as f64).into();
        let slower = Complex::new(1.0, k as f64 * hertz / SEEN);
        let made = own / (slower * slower);
        for (i, v) in volts.iter_mut().enumerate() {
            let (sin, cos) = turns(i).sin_cos();
            *v += made.re * cos - made.im * sin;
        }
    }
    let most = volts.iter().copied().fold(f64::MIN, f64::max);
    most - volts.iter().copied().fold(f64::MAX, f64::min)
}

/// A value between those of a grid.
fn between(grid: &[f64], values: &[Complex], hertz: f64) -> Complex {
    let next = grid.partition_point(|&g| g < hertz).clamp(1, grid.len() - 1);
    let part = (hertz / grid[next - 1]).ln() / (grid[next] / grid[next - 1]).ln();
    let part = part.clamp(0.0, 1.0);
    values[next - 1] * (1.0 - part).into() + values[next] * part.into()
}

impl Bench<'_> {
    /// How quiet all supplies are. `most` is [`crate::Work::Most`].
    pub fn noise(&self, most: &State) -> Noise {
        let count = ((TO / FROM).log10() * PER_DECADE).round() as usize;
        let hertz: Vec<f64> =
            (0..=count).map(|i| FROM * 10_f64.powf(i as f64 / PER_DECADE)).collect();
        let view = self.view();
        let picture = Picture::new(self.board);
        let nets = (0..self.board.nets.len() as u32).map(NetId);
        let ground: Vec<NetId> = nets.filter(|&n| view.roles.kind(n) == NetKind::Ground).collect();
        let grounds = picture.grounds(&ground);
        let supplies: Vec<(NetId, f64)> =
            self.supplies(most).iter().map(|s| (s.net, s.volts)).collect();
        let supplies = supplies
            .into_par_iter()
            .filter(|s| s.1.abs() > 0.3)
            .filter_map(|(net, volts)| self.hum(&picture, &grounds, most, net, volts, &hertz))
            .collect();
        Noise { hertz, supplies, has_plane: grounds.has_plane() }
    }

    fn hum(
        &self,
        picture: &Picture,
        grounds: &Grounds,
        most: &State,
        net: NetId,
        volts: f64,
        hertz: &[f64],
    ) -> Option<Hum> {
        let view = self.view();
        let rail = self.rails.of(net);
        // Where a regulator switches its coil, nothing is quiet.
        let coils: HashSet<NetId> = self.elements.iter().filter_map(|e| self.switched(e)).collect();
        let own =
            |end: End| end.net(&view).filter(|n| self.rails.of(*n) == rail && !coils.contains(n));
        let is_low =
            |end: End| end.net(&view).is_none_or(|n| view.roles.kind(n) == NetKind::Ground);

        let mut web = Web::default();
        let mut loads: Vec<(usize, f64)> = Vec::new();
        let mut pulses: Vec<Pulse> = Vec::new();
        let mut largest: Option<(f64, usize)> = None;
        for (i, e) in self.elements.iter().enumerate() {
            match e.does {
                Does::Capacitor { farads } => {
                    let (a, b) = (own(e.ends[0]), own(e.ends[1]));
                    let make = make(&view, e.part, farads);
                    let link = |volts: f64| Link::Series {
                        ohms: make.ohms(farads),
                        henries: self.body(grounds, e) * 1e-9,
                        farads: farads * make.left(volts.abs()),
                    };
                    match (a, b) {
                        (Some(a), Some(b)) if a != b => {
                            let (a, b) = (web.place(e.part, a), web.place(e.part, b));
                            web.links.push((a, Some(b), link(0.0)));
                        }
                        (Some(net), None) | (None, Some(net)) => {
                            let other = if a.is_some() { e.ends[1] } else { e.ends[0] };
                            if !is_low(other) {
                                continue;
                            }
                            let place = web.place(e.part, net);
                            web.links.push((place, None, link(volts)));
                            if largest.is_none_or(|l| farads > l.0) {
                                largest = Some((farads, place));
                            }
                        }
                        _ => {}
                    }
                }
                Does::Resistor { .. } | Does::Coil { .. } => {
                    let (Some(a), Some(b)) = (own(e.ends[0]), own(e.ends[1])) else { continue };
                    if a == b {
                        continue;
                    }
                    let link = match e.does {
                        Does::Coil { henries, ohms } => Link::Series { ohms, henries, farads: 0.0 },
                        Does::Resistor { ohms } if view.part(e.part).kind == Kind::Ferrite => {
                            Link::Bead { ohms, most: bead(view.footprint(e.part).value()) }
                        }
                        Does::Resistor { ohms } => {
                            Link::Series { ohms, henries: 1e-9, farads: 0.0 }
                        }
                        _ => continue,
                    };
                    let (a, b) = (web.place(e.part, a), web.place(e.part, b));
                    web.links.push((a, Some(b), link));
                }
                Does::Load { most, .. } => {
                    let Some(net) = own(e.ends[0]) else { continue };
                    let place = if e.part == crate::input::NOBODY {
                        continue;
                    } else {
                        web.place(e.part, net)
                    };
                    match loads.iter_mut().find(|l| l.0 == place) {
                        Some(l) => l.1 += most,
                        None => loads.push((place, most)),
                    }
                }
                Does::Source { ohms, .. } => {
                    let Some(net) = own(e.ends[0]) else { continue };
                    let Some(part) = self.inputs.iter().find(|input| input.element == i) else {
                        continue;
                    };
                    let Some(part) = part.part else { continue };
                    let place = web.place(part, net);
                    let (ohms, henries) = self.cable_of(i, ohms);
                    web.links.push((place, None, Link::Series { ohms, henries, farads: 0.0 }));
                }
                Does::Linear { .. } | Does::Switching { .. } => {
                    if let Some(net) = own(e.ends[3]) {
                        // The current comes out of its coil, if it has one.
                        let coil = self.coil_of(e).map_or(e.part, |c| c.0);
                        let place = web.place(coil, net);
                        let (gain, growth, speed) = self.follows(e, most.amps[i][1]);
                        web.links.push((place, None, Link::Regulator { gain, growth, speed }));
                        pulses.extend(
                            self.ripple(i, e, most, false).map(|(ripple, shape)| Pulse {
                                place,
                                ripple,
                                shape,
                            }),
                        );
                    }
                    if let Some(net) = own(e.ends[0]) {
                        pulses.extend(self.ripple(i, e, most, true).map(|(ripple, shape)| Pulse {
                            place: web.place(e.part, net),
                            ripple,
                            shape,
                        }));
                    }
                }
                _ => {}
            }
        }
        if loads.is_empty() && pulses.is_empty() {
            return None;
        }

        // The copper of each net between its places.
        let mut nets: Vec<NetId> = web.places.iter().map(|p| p.1).collect();
        nets.sort_unstable();
        nets.dedup();
        let coppers = nets.into_par_iter().filter_map(|net| {
            let own: Vec<usize> =
                (0..web.places.len()).filter(|&i| web.places[i].1 == net).collect();
            let pads = |&i: &usize| {
                let part = web.places[i].0;
                let on = view.pads(part).filter(|&r| view.net(r) == net).collect();
                let low = view.pads(part).filter(|&r| view.kind(r) == NetKind::Ground).collect();
                (on, low)
            };
            let places: Vec<(Vec<PadRef>, Vec<PadRef>)> = own.iter().map(pads).collect();
            let loops = picture.loops(grounds, net, &places)?;
            Some((own, loops))
        });
        web.coppers = coppers.collect();

        // Everywhere it is asked for the voltage at all chips and at the largest capacitor.
        let mut from: Vec<usize> = loads.iter().map(|l| l.0).collect();
        from.extend(pulses.iter().map(|p| p.place));
        let mut at: Vec<usize> = loads.iter().map(|l| l.0).collect();
        at.extend(largest.map(|l| l.1));
        let solved: Vec<Vec<Vec<Complex>>> =
            hertz.par_iter().map(|&f| web.solve(f, &from, &at)).collect();
        let mut chips: Vec<Quiet> = loads
            .iter()
            .enumerate()
            .map(|(i, &(place, most))| {
                let ohms: Vec<f64> = solved.iter().map(|s| s[i][i].magnitude()).collect();
                let below =
                    hertz.iter().copied().zip(ohms.iter().copied()).filter(|p| p.0 <= ABOVE);
                let worst = below.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0.0, 0.0));
                let (part, net) = web.places[place];
                let ohms = ohms.into_iter().map(|o| o as f32).collect();
                Quiet { part, net, step: STEP * most.abs(), ohms, worst }
            })
            .collect();
        chips.sort_by(|a, b| b.volts().total_cmp(&a.volts()));
        let ripples = pulses.into_iter().enumerate().map(|(k, p)| {
            let of = |j: usize| {
                let ohms: Vec<Complex> = solved.iter().map(|s| s[loads.len() + k][j]).collect();
                swing(&p.shape, p.ripple.hertz, hertz, &ohms)
            };
            let seen = loads.iter().enumerate().map(|(j, l)| (web.places[l.0].0, of(j)));
            let seen = seen.max_by(|a, b| a.1.total_cmp(&b.1));
            let volts = if largest.is_some() { of(loads.len()) } else { seen.map_or(0.0, |s| s.1) };
            Ripple { volts, at: seen, ..p.ripple }
        });
        let ripples = ripples.collect();
        Some(Hum { net, volts, chips, ripples })
    }

    /// The coil of a switching regulator, and how much it is.
    fn coil_of(&self, e: &Element) -> Option<(u32, f64)> {
        let view = self.view();
        let Does::Switching { is_up, .. } = e.does else { return None };
        let (a, b) = (e.ends[1].net(&view)?, e.ends[3].net(&view)?);
        let input = e.ends[0].net(&view);
        let is_own = |n: NetId| view.pads(e.part).any(|r| view.net(r) == n);
        self.elements.iter().find_map(|c| {
            let Does::Coil { henries, .. } = c.does else { return None };
            let ends = [c.ends[0].net(&view)?, c.ends[1].net(&view)?];
            let is_between = a != b && ends.contains(&a) && ends.contains(&b);
            // One that steps up has it at its input.
            let is_before = |[one, other]: [NetId; 2]| {
                input.is_some_and(|i| self.rails.of(i) == self.rails.of(one)) && is_own(other)
            };
            let is_it = is_between || is_up && (is_before(ends) || is_before([ends[1], ends[0]]));
            is_it.then_some((c.part, henries))
        })
    }

    /// The net between a regulator and its coil.
    fn switched(&self, e: &Element) -> Option<NetId> {
        let (coil, _) = self.coil_of(e)?;
        let view = self.view();
        let ends = [e.ends[0].net(&view), e.ends[3].net(&view)];
        let nets = view.pads(coil).map(|r| view.net(r));
        let mut own = nets.filter(|n| view.pads(e.part).any(|r| view.net(r) == *n));
        own.find(|n| !ends.contains(&Some(*n)))
    }

    /// How much the current of a switching regulator goes up and down where it comes out or goes in,
    /// and its shape. None if its coil isn't known.
    fn ripple(
        &self,
        i: usize,
        e: &Element,
        most: &State,
        is_input: bool,
    ) -> Option<(Ripple, Vec<f64>)> {
        let (_, henries) = self.coil_of(e)?;
        let view = self.view();
        let told = known::switches(&view.names(e.part));
        let hertz = told.unwrap_or(SWITCHES);
        let [takes, makes] = [0, 3].map(|k| self.volts_of(most, e.ends[k]).abs());
        if takes < 0.5 || makes < 0.3 {
            return None;
        }
        // Switches and coils lose some of the voltage.
        let amps = most.amps[i][1].abs();
        let is_up = makes > takes;
        let (duty, over) = if is_up {
            let duty = (1.0 - 0.95 * takes / makes).clamp(0.05, 0.95);
            (duty, takes * duty)
        } else {
            let duty = (makes / (0.95 * takes)).min(0.98);
            (duty, makes * (1.0 - duty))
        };
        let more = over / (henries * hertz);
        // The side with the coil sees a triangle, the other one all of the current, on and off.
        let is_smooth = is_up == is_input;
        let shape = match (is_smooth, is_up) {
            (true, _) => triangle(more, duty),
            (false, false) => pulse(amps, more, duty),
            (false, true) => pulse(amps / (1.0 - duty), more, 1.0 - duty),
        };
        let swings = if is_smooth { more } else { shape.iter().copied().fold(0.0, f64::max) };
        let ripple = Ripple {
            part: e.part,
            is_input,
            hertz,
            is_guess: told.is_none(),
            amps: swings,
            volts: 0.0,
            at: None,
        };
        Some((ripple, shape))
    }

    /// The coil that the body of a capacitor is, over the plane below it, in nanohenries.
    fn body(&self, grounds: &Grounds, e: &Element) -> f64 {
        let (End::Pad(a), End::Pad(b)) = (e.ends[0], e.ends[1]) else { return 1.0 };
        let f = self.view().footprint(e.part);
        let (Some(a), Some(b)) = (f.pads.get(a.pad as usize), f.pads.get(b.pad as usize)) else {
            return 1.0;
        };
        let mm = |n: f64| n / f64::from(MM);
        let length = mm((f64::from(a.position.x) - f64::from(b.position.x))
            .hypot(f64::from(a.position.y) - f64::from(b.position.y)));
        let size = a.stack.on(f.side).size;
        // Pads of chips stand across the way from one to the other, or are about square.
        let width = mm(f64::from(size.x.max(size.y))).min(length).max(0.1);
        let height = grounds.height(f.side, f.transform.translate) + LIFTED;
        loop_over_plane(width, height) * length
    }
}

/// Ohms of a bead at 100 MHz, by its value.
fn bead(value: &str) -> f64 {
    let first = value.split(['@', ' ', '/', ',']).next().unwrap_or(value);
    let usual = 300.0;
    crate::stand::ohms(first).filter(|o| (5.0..5000.0).contains(o)).unwrap_or(usual)
}
