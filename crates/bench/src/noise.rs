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
use crate::view::View;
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
pub const ABOVE: f64 = 3e7;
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
/// The current of a chip doesn't go up and down for ever, but some turns in a row. Without this,
/// filters of a coil and a capacitor would look far too bad.
const FADES: f64 = 0.1;
/// What modules have inside: the capacitors that are left under voltage, and their coil.
const INSIDE: (f64, f64) = (5e-6, 1.5e-9);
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
    /// Where it is highest for a current that goes up and down some times, up to [`ABOVE`].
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
    /// The voltage there over one turn, around its middle.
    pub wave: Vec<f32>,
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
    /// What flows through it at one volt that turns and grows by `s`.
    fn gives(self, s: Complex) -> Complex {
        let one: Complex = 1.0.into();
        match self {
            Link::Series { ohms, henries, farads } => {
                let mut sum = Complex::from(ohms.max(1e-5)) + s * henries.into();
                if farads > 0.0 {
                    sum += one / (s * farads.into());
                }
                one / sum
            }
            Link::Bead { ohms, most } => {
                // Coil and resistance of the core are alike at about 60 MHz.
                let coil = s * (most / (TAU * 6e7)).into();
                one / (Complex::from(ohms) + coil * most.into() / (coil + most.into()))
            }
            Link::Regulator { gain, growth, speed } => {
                (Complex::from(gain) + Complex::from(growth) / s)
                    / (one + s / (GIVES_UP * speed).into())
            }
        }
    }

    /// Whether steady current flows through it.
    fn is_steady(self) -> bool {
        !matches!(self, Link::Series { farads, .. } if farads > 0.0)
    }
}

/// A current that a regulator sends into a place.
struct Pulse {
    place: usize,
    ripple: Ripple,
    /// The current over one turn.
    shape: Vec<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Brings {
    Nothing,
    /// Capacitors, for a short time.
    Fast,
    Steady,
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

    /// For each place, what brings current to it: nothing, only capacitors, or something steady.
    fn brings(&self) -> Vec<Brings> {
        let mut of: Vec<usize> = (0..self.places.len()).collect();
        fn top(of: &mut [usize], mut i: usize) -> usize {
            while of[i] != i {
                of[i] = of[of[i]];
                i = of[i];
            }
            i
        }
        let mut join = |a: usize, b: usize| {
            let (a, b) = (top(&mut of, a), top(&mut of, b));
            of[a] = b;
        };
        for (own, loops) in &self.coppers {
            for (i, &a) in own.iter().enumerate() {
                let row = &loops.growth[i * loops.count..][..i];
                row.iter().zip(own).filter(|l| *l.0 != 0.0).for_each(|(_, &b)| join(a, b));
            }
        }
        for &(a, b, _) in &self.links {
            b.into_iter().for_each(|b| join(a, b));
        }
        let mut brings = vec![Brings::Nothing; self.places.len()];
        for &(a, b, link) in &self.links {
            if b.is_none() {
                let a = top(&mut of, a);
                let own = if link.is_steady() { Brings::Steady } else { Brings::Fast };
                brings[a] = brings[a].max(own);
            }
        }
        (0..self.places.len()).map(|i| brings[top(&mut of, i)]).collect()
    }

    /// The voltages at `at` for a current of 1 A into each of `from`, one row for each of these.
    /// The current goes up and down `hertz` times a second, for ever or only some times in a row.
    fn solve(&self, hertz: f64, fades: bool, from: &[usize], at: &[usize]) -> Vec<Vec<Complex>> {
        let (n, turn) = (self.places.len(), TAU * hertz);
        let s = Complex::new(if fades { FADES * turn } else { 0.0 }, turn);
        // The lower half of a matrix that is the same along both sides of its diagonal.
        let mut m = vec![Complex::default(); n * n];
        for i in 0..n {
            m[i * n + i] = 1e-9.into();
        }
        for (own, loops) in &self.coppers {
            // Copper resists as well, more so where currents only use its skin.
            let ohms = loops.ratio * (1.0 + hertz / SKIN).sqrt();
            let factor = Complex::from(1.0) / (s + ohms.into());
            for (i, &a) in own.iter().enumerate() {
                for (j, &b) in own.iter().enumerate().filter(|(_, b)| **b <= a) {
                    m[a * n + b] += factor * loops.growth[i * loops.count + j].into();
                }
            }
        }
        for &(a, b, link) in &self.links {
            let gives = link.gives(s);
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

/// A voltage over one turn, from a current with a shape through `ohms` at each frequency
/// of a grid.
fn wave(shape: &[f64], hertz: f64, grid: &[f64], ohms: &[Complex]) -> Vec<f64> {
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
    volts
}

/// How far it goes up and down.
fn swing(volts: &[f64]) -> f64 {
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
                Does::Resistor { .. }
                | Does::Coil { .. }
                | Does::Switch { .. }
                | Does::Diode(_)
                | Does::Bipolar { .. }
                | Does::Field { .. } => {
                    let last = e.ends.len() - 1;
                    let amps = most.amps[i][0].abs();
                    let series = |ohms, henries| Link::Series { ohms, henries, farads: 0.0 };
                    let link = match e.does {
                        Does::Coil { henries, ohms } => series(ohms, henries),
                        Does::Resistor { ohms } if view.part_kind(e.part) == Kind::Ferrite => {
                            Link::Bead { ohms, most: bead(&view, e.part) }
                        }
                        Does::Resistor { ohms }
                        | Does::Switch { ohms }
                        | Does::Field { ohms, .. } => series(ohms, 1e-9),
                        // Those that hardly conduct aren't a way.
                        _ => series(0.05 + 0.04 / amps.max(1e-9), 1e-9),
                    };
                    let is_way =
                        matches!(e.does, Does::Resistor { .. } | Does::Coil { .. }) || amps > 1e-6;
                    match (own(e.ends[0]), own(e.ends[last])) {
                        (Some(a), Some(b)) if a != b && is_way => {
                            let (a, b) = (web.place(e.part, a), web.place(e.part, b));
                            web.links.push((a, Some(b), link));
                        }
                        // From another supply, which is taken as quiet.
                        (Some(net), None) | (None, Some(net)) => {
                            let volts = [0, last].map(|k| self.volts_of(most, e.ends[k]).abs());
                            let from = volts[0].max(volts[1]);
                            if is_way && from > self.volts_of(most, End::Net(net)).abs() + 1e-6 {
                                let place = web.place(e.part, net);
                                web.links.push((place, None, link));
                            }
                        }
                        _ => {}
                    }
                }
                Does::Load { most, .. } => {
                    let Some(net) = own(e.ends[0]) else { continue };
                    let place = if e.part == crate::input::NOBODY {
                        continue;
                    } else {
                        web.place(e.part, net)
                    };
                    if let Some(load) = loads.iter_mut().find(|l| l.0 == place) {
                        load.1 += most;
                        continue;
                    }
                    loads.push((place, most));
                    if known::is_module(&view.names(e.part)) {
                        let (farads, henries) = INSIDE;
                        web.links.push((
                            place,
                            None,
                            Link::Series { ohms: 0.005, henries, farads },
                        ));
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

        // Boards that aren't finished have chips that nothing reaches.
        let brings = web.brings();
        loads.retain(|l| brings[l.0] != Brings::Nothing);
        pulses.retain(|p| brings[p.place] != Brings::Nothing);
        let largest = largest.filter(|l| brings[l.1] != Brings::Nothing);
        if loads.is_empty() && pulses.is_empty() {
            return None;
        }

        // Everywhere it is asked for the voltage at all chips and at the largest capacitor.
        let mut from: Vec<usize> = loads.iter().map(|l| l.0).collect();
        from.extend(pulses.iter().map(|p| p.place));
        let mut at: Vec<usize> = loads.iter().map(|l| l.0).collect();
        at.extend(largest.map(|l| l.1));
        let solved: Vec<Vec<Vec<Complex>>> =
            hertz.par_iter().map(|&f| web.solve(f, false, &from, &at)).collect();
        let below: Vec<f64> = hertz.iter().copied().filter(|&f| f <= ABOVE).collect();
        let fading: Vec<Vec<Vec<Complex>>> =
            below.par_iter().map(|&f| web.solve(f, true, &from[..loads.len()], &at)).collect();
        let mut chips: Vec<Quiet> = loads
            .iter()
            .enumerate()
            .map(|(i, &(place, most))| {
                let (part, net) = web.places[place];
                let ohms = solved.iter().map(|s| s[i][i].magnitude() as f32).collect();
                let own: Vec<f64> = fading.iter().map(|s| s[i][i].magnitude()).collect();
                // Where it isn't known what fills the capacitors, slow currents tell nothing.
                let is_steady = brings[place] == Brings::Steady;
                let falls = own.windows(2).take_while(|w| w[1] <= w[0]).count();
                let first = if is_steady { 0 } else { falls };
                let own = below.iter().copied().zip(own).skip(first);
                let worst = own.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0.0, 0.0));
                Quiet { part, net, step: STEP * most.abs(), ohms, worst }
            })
            .collect();
        chips.sort_by(|a, b| b.volts().total_cmp(&a.volts()));
        let ripples = pulses.into_iter().enumerate().map(|(k, p)| {
            let of = |j: usize| {
                let ohms: Vec<Complex> = solved.iter().map(|s| s[loads.len() + k][j]).collect();
                wave(&p.shape, p.ripple.hertz, hertz, &ohms)
            };
            let seen = loads.iter().enumerate().map(|(j, l)| (web.places[l.0].0, of(j)));
            let seen = seen.map(|(part, wave)| (part, swing(&wave), wave));
            let seen = seen.max_by(|a, b| a.1.total_cmp(&b.1));
            let at = seen.as_ref().map(|s| (s.0, s.1));
            let wave = match largest {
                Some(_) => of(loads.len()),
                None => seen.map_or(Vec::new(), |s| s.2),
            };
            let volts = if wave.is_empty() { 0.0 } else { swing(&wave) };
            let wave = wave.into_iter().map(|v| v as f32).collect();
            Ripple { volts, wave, at, ..p.ripple }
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
            wave: Vec::new(),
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

/// Ohms of a bead at 100 MHz, by its value or its name.
fn bead(view: &View, part: u32) -> f64 {
    let value = view.footprint(part).value();
    let first = value.split(['@', ' ', '/', ',']).next().unwrap_or(value);
    let told = crate::stand::ohms(first).filter(|o| (5.0..5000.0).contains(o));
    let is_told = value.contains('@') || !first.contains(|c: char| c.is_ascii_alphabetic());
    let named = known::bead(&view.names(part));
    told.filter(|_| is_told).or(named).or(told).unwrap_or(300.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_sim::Simulation;
    use ecad_spice::{Dialect, Netlist};

    /// A chip, two capacitors and a supply behind a bead, with copper between them, against the
    /// circuit simulator.
    #[test]
    fn same_as_the_simulator() {
        let mut web = Web::default();
        let [chip, near, far, before, after] = [0, 1, 2, 3, 4].map(|p| web.place(p, NetId(1)));
        let series = |ohms, henries, farads| Link::Series { ohms, henries, farads };
        web.links = vec![
            (near, None, series(0.02, 1e-9, 1e-7)),
            (far, None, series(0.004, 2e-9, 1e-5)),
            (before, Some(after), Link::Bead { ohms: 0.03, most: 600.0 }),
            (before, None, series(0.05, 1e-7, 0.0)),
        ];
        // Copper of 2 nH from the chip to the first capacitor, and 5 nH from there to the others.
        let mut growth = vec![0.0; 16];
        for (a, b, henries) in [(0, 1, 2e-9), (1, 2, 5e-9), (2, 3, 1e-9)] {
            for (i, j, sign) in [(a, a, 1.0), (b, b, 1.0), (a, b, -1.0), (b, a, -1.0)] {
                growth[i * 4 + j] += sign / henries;
            }
        }
        web.coppers = vec![(vec![chip, near, far, after], Loops { count: 4, growth, ratio: 0.0 })];

        let bead = 600.0 / (TAU * 6e7);
        let text = format!(
            "test\nI1 0 chip AC 1\nL1 chip near 2n\nL2 near far 5n\nL3 far after 1n\n\
             C1 near a1 100n\nL4 a1 a2 1n\nR1 a2 0 0.02\nC2 far b1 10u\nL5 b1 b2 2n\nR2 b2 0 0.004\n\
             R3 after c 0.03\nL6 c before {bead:e}\nR4 c before 600\nL7 before d 100n\nR5 d 0 0.05\n\
             .ac dec 5 10k 100meg\n.end\n"
        );
        let netlist = Netlist::parse(&text, Dialect::LTSPICE_PSPICE).unwrap();
        let simulation = Simulation::new(&netlist).unwrap();
        let probes = ["chip", "far"].map(|n| simulation.voltage(n).unwrap());
        let analysis = &netlist.analyses().unwrap()[0];
        let results = simulation.run(analysis, &probes, &mut |_| true).unwrap();
        assert_eq!(results.axis.len(), 21);
        for (i, &hertz) in results.axis.iter().enumerate() {
            let own = &web.solve(hertz, false, &[chip], &[chip, far])[0];
            for (own, theirs) in own.iter().zip([0, 1].map(|p| results.complex(p)[i])) {
                let error = (*own - theirs).magnitude() / theirs.magnitude();
                assert!(error < 1e-3, "{hertz}: {own:?}, {theirs:?}");
            }
        }
    }

    /// A coil and a capacitor without any loss would ring for ever.
    #[test]
    fn sharp_peaks() {
        let mut web = Web::default();
        let place = web.place(0, NetId(1));
        for (henries, farads) in [(1e-5, 0.0), (0.0, 1e-7)] {
            web.links.push((place, None, Link::Series { ohms: 1e-5, henries, farads }));
        }
        assert_eq!(web.brings(), [Brings::Steady]);
        let hertz = 1.0 / (TAU * (1e-5_f64 * 1e-7).sqrt());
        let ohms = web.solve(hertz, true, &[place], &[place])[0][0].magnitude();
        // 10 ohms is what one step makes of it, and 5 times that some steps in a row.
        assert!((ohms - 50.0).abs() < 1.0, "{ohms}");
    }

    /// Slow parts of a current pass a ripple unchanged, and its shape is kept.
    #[test]
    fn swing_through_a_resistor() {
        let grid: Vec<f64> = (0..=96).map(|i| 1e4 * 10_f64.powf(f64::from(i) / 24.0)).collect();
        let ohms = vec![Complex::from(0.1); grid.len()];
        let volts = swing(&wave(&triangle(2.0, 0.3), 2e4, &grid, &ohms));
        assert!((volts - 0.2).abs() < 0.004, "{volts}");
    }
}
