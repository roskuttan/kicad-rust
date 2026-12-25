//! Independent sources.

use super::{Branch, Device, Setup, into};
use crate::matrix::Complex;
use crate::random::Random;
use crate::state::{Goal, Sim, SmallSignal};
use ecad_spice::{Element, Shape, Source, Wave};
use std::f64::consts::TAU;

/// What a source puts out over time.
struct Signal {
    source: Source,
    /// From this moment on the next jump is asked for.
    ask: f64,
    random: Random,
    /// Noise at equal steps in time.
    noise: Vec<f64>,
    /// The last random value, or when a trap captures and releases its charge.
    held: f64,
    release: f64,
}

/// The times of a pulse.
struct Pulse {
    delay: f64,
    rise: f64,
    fall: f64,
    width: f64,
    period: f64,
    /// When the last pulse ends.
    end: f64,
}

/// A value, or the default for it if it is missing.
fn at(wave: &Wave, place: usize) -> f64 {
    wave.args.get(place).copied().unwrap_or(0.0)
}

/// The same where a zero stands for the default too.
fn or(wave: &Wave, place: usize, default: f64) -> f64 {
    wave.args.get(place).copied().filter(|&value| value != 0.0).unwrap_or(default)
}

impl Pulse {
    fn new(wave: &Wave, sim: &Sim) -> Pulse {
        let period = or(wave, 6, sim.stop);
        let count = at(wave, 7);
        Pulse {
            delay: at(wave, 2),
            rise: or(wave, 3, sim.step),
            fall: or(wave, 4, sim.step),
            width: or(wave, 5, sim.stop),
            period,
            end: if count > 0.0 { count * period } else { f64::INFINITY },
        }
    }
}

/// The time within the repeated part of a curve through points, if there is one.
fn repeated(wave: &Wave, time: f64, end: f64) -> Option<f64> {
    let start = wave.repeat.filter(|&start| start >= 0.0)?;
    let period = end - start;
    let time = time - start;
    Some(time - period * (time / period).floor() + start)
}

impl Signal {
    fn new(source: &Source, seed: u64) -> Signal {
        Signal {
            source: source.clone(),
            ask: -1.0,
            random: Random::new(seed),
            noise: Vec::new(),
            held: 0.0,
            release: 0.0,
        }
    }

    fn value(&self, sim: &Sim) -> f64 {
        let dc = self.source.dc;
        let is_static = matches!(sim.goal, Goal::OperatingPoint | Goal::Sweep);
        let value = match (&self.source.wave, dc) {
            (_, Some(dc)) if is_static => return dc * sim.source_factor,
            (Some(wave), _) => {
                let time = if sim.is_dc() { 0.0 } else { sim.time };
                self.wave(wave, time, sim)
            }
            (None, dc) => dc.unwrap_or(0.0),
        };
        if sim.is_dc() { value * sim.source_factor } else { value }
    }

    fn wave(&self, wave: &Wave, time: f64, sim: &Sim) -> f64 {
        let radians = f64::to_radians;
        match wave.shape {
            Shape::Pulse => {
                let pulse = Pulse::new(wave, sim);
                let (low, high) = (at(wave, 0), at(wave, 1));
                let mut time = time - pulse.delay;
                if time > pulse.end {
                    return low;
                }
                if time > pulse.period {
                    time -= pulse.period * (time / pulse.period).floor();
                }
                let falls = pulse.rise + pulse.width;
                if time <= 0.0 || time >= falls + pulse.fall {
                    low
                } else if time < pulse.rise {
                    low + (high - low) * time / pulse.rise
                } else if time <= falls {
                    high
                } else {
                    high + (low - high) * (time - falls) / pulse.fall
                }
            }
            Shape::Sine => {
                let phase = radians(at(wave, 5));
                let time = time - at(wave, 3);
                let swing = if time <= 0.0 {
                    phase.sin()
                } else {
                    let frequency = or(wave, 2, 1.0 / sim.stop);
                    (frequency * time * TAU + phase).sin() * (-time * at(wave, 4)).exp()
                };
                at(wave, 0) + at(wave, 1) * swing
            }
            Shape::Exponential => {
                let (low, high) = (at(wave, 0), at(wave, 1));
                let start = or(wave, 2, sim.step);
                let end = or(wave, 4, start + sim.step);
                let part = |start: f64, constant: f64| match time > start {
                    true => 1.0 - (-(time - start) / constant).exp(),
                    false => 0.0,
                };
                low + (high - low)
                    * (part(start, or(wave, 3, sim.step)) - part(end, or(wave, 5, sim.step)))
            }
            Shape::Sffm => {
                let default = 1.0 / sim.stop;
                let carrier = TAU * or(wave, 2, default) * time + radians(at(wave, 5));
                let signal = TAU * or(wave, 4, default) * time + radians(at(wave, 6));
                at(wave, 0) + at(wave, 1) * (carrier + at(wave, 3) * signal.sin()).sin()
            }
            Shape::Am => {
                let time = time - at(wave, 4);
                if time <= 0.0 {
                    return 0.0;
                }
                let phase = radians(at(wave, 6));
                let signal = (TAU * or(wave, 2, 1.0 / sim.stop) * time + phase).sin();
                at(wave, 0) * (at(wave, 1) + signal) * (TAU * at(wave, 3) * time + phase).sin()
            }
            Shape::Points => {
                let points = wave.args.as_chunks::<2>().0;
                let (Some(first), Some(last)) = (points.first(), points.last()) else {
                    return 0.0;
                };
                let mut time = time - wave.delay;
                if time <= first[0] {
                    return first[1];
                }
                if time > last[0] {
                    match repeated(wave, time, last[0]) {
                        Some(within) => time = within,
                        None => return last[1],
                    }
                }
                let next = points.partition_point(|point| point[0] < time).max(1);
                let [[t0, v0], [t1, v1]] = [points[next - 1], points[next]];
                v0 + (v1 - v0) * (time - t0) / (t1 - t0)
            }
            Shape::Noise => {
                let step = at(wave, 1);
                let mut value = self.source.dc.unwrap_or(0.0);
                if step > 0.0 && time > 0.0 && !self.noise.is_empty() {
                    let place = time / step;
                    let before = (place as usize).min(self.noise.len() - 2);
                    let (a, b) = (self.noise[before], self.noise[before + 1]);
                    value += a + (b - a) * (place - before as f64);
                }
                if at(wave, 4) > 0.0 && time > 0.0 && time >= self.held {
                    value += at(wave, 4);
                }
                value
            }
            Shape::Random => self.held + self.source.dc.unwrap_or(0.0),
        }
    }

    /// Asks for the next moment at which the signal bends.
    fn accept(&mut self, sim: &mut Sim) {
        let Some(wave) = &self.source.wave else { return };
        if sim.is_dc() {
            return;
        }
        let now = sim.time;
        let near = sim.breaks.near;
        if now == 0.0 {
            self.ask = -1.0;
        }
        match wave.shape {
            Shape::Pulse => {
                let pulse = Pulse::new(wave, sim);
                // A step that ends at a bend may be too early or too late by a rounding error.
                let mut time = now + near - pulse.delay;
                if time > pulse.end || now < self.ask {
                    return;
                }
                if time >= pulse.period {
                    time -= pulse.period * (time / pulse.period).floor();
                }
                let falls = pulse.rise + pulse.width;
                let next = [0.0, pulse.rise, falls, falls + pulse.fall]
                    .into_iter()
                    .find(|&bend| time < bend)
                    .unwrap_or(pulse.period);
                self.ask = now + near + next - time;
            }
            Shape::Points if now >= self.ask => {
                let points = wave.args.as_chunks::<2>().0;
                let Some(last) = points.last() else { return };
                let mut time = now + near - wave.delay;
                if time > last[0] {
                    match repeated(wave, time, last[0]) {
                        Some(within) => time = within,
                        None => {
                            self.ask = f64::INFINITY;
                            return;
                        }
                    }
                }
                let Some(next) = points.iter().find(|point| point[0] > time) else { return };
                self.ask = now + near + next[0] - time;
            }
            Shape::Noise => {
                let step = at(wave, 1);
                let trap = at(wave, 4) > 0.0;
                if now == 0.0 {
                    let count = if step > 0.0 { (sim.stop / step) as usize + 10 } else { 0 };
                    let slow = at(wave, 2) > 0.0 && at(wave, 3) > 0.0;
                    self.noise = match slow {
                        true => self.random.colored(count, at(wave, 3), at(wave, 2)),
                        false => vec![0.0; count],
                    };
                    let first = self.noise.first().copied().unwrap_or(0.0);
                    for value in &mut self.noise {
                        *value += at(wave, 0) * self.random.normal() - first;
                    }
                    if let Some(first) = self.noise.first_mut() {
                        *first = 0.0;
                    }
                }
                if trap && (now == 0.0 || now >= self.release - near) {
                    self.held = now + self.random.wait(at(wave, 5));
                    self.release = self.held + self.random.wait(at(wave, 6));
                    sim.breaks.add(self.held, now);
                    sim.breaks.add(self.release, now);
                }
                if step <= 0.0 || now < self.ask {
                    return;
                }
                self.ask = ((now + near) / step).floor() * step + step;
            }
            Shape::Random if now >= self.ask => {
                let (step, delay) = (at(wave, 1), at(wave, 2));
                if step <= 0.0 {
                    return;
                }
                if now + near < delay {
                    self.ask = delay;
                } else {
                    let scale = wave.args.get(3).copied().unwrap_or(1.0);
                    self.held = at(wave, 4)
                        + match at(wave, 0) as i64 {
                            2 => scale * self.random.normal(),
                            3 => self.random.wait(scale),
                            4 => self.random.count(scale),
                            _ => scale * (2.0 * self.random.unit() - 1.0),
                        };
                    self.ask = ((now + near - delay) / step).floor() * step + step + delay;
                }
            }
            _ => return,
        }
        sim.breaks.add(self.ask, now);
        // A step may end just before the bend.
        self.ask -= near;
    }

    fn small(&self) -> Complex {
        let (magnitude, phase) = self.source.ac.unwrap_or((0.0, 0.0));
        Complex::polar(magnitude, phase)
    }
}

pub struct VoltageSource {
    branch: Branch,
    signal: Signal,
}

impl VoltageSource {
    pub fn new(setup: &mut Setup, at: usize, _: &Element, source: &Source) -> VoltageSource {
        VoltageSource { branch: setup.branch(at), signal: Signal::new(source, at as u64) }
    }
}

impl Device for VoltageSource {
    fn load(&mut self, sim: &mut Sim) {
        self.branch.load(sim);
        sim.right[self.branch.current] += self.signal.value(sim);
    }

    fn load_small(&self, _: &Sim, small: &mut SmallSignal) {
        self.branch.small(small);
        small.right[self.branch.current] += self.signal.small();
    }

    fn accept(&mut self, sim: &mut Sim) {
        self.signal.accept(sim);
    }

    fn set_value(&mut self, value: f64) {
        self.signal.source.dc = Some(value);
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        let current = sim.x[self.branch.current];
        into(terminal, current)
    }

    fn small_current(&self, _: &Sim, _: &SmallSignal, x: &[Complex], terminal: usize) -> Complex {
        into(terminal, x[self.branch.current])
    }
}

pub struct CurrentSource {
    nodes: [usize; 2],
    count: f64,
    signal: Signal,
}

impl CurrentSource {
    pub fn new(_: &mut Setup, at: usize, element: &Element, source: &Source) -> CurrentSource {
        CurrentSource {
            nodes: [element.nodes[0], element.nodes[1]],
            count: element.settings.or("m", 1.0),
            signal: Signal::new(source, at as u64),
        }
    }
}

impl Device for CurrentSource {
    fn load(&mut self, sim: &mut Sim) {
        let current = self.count * self.signal.value(sim);
        sim.right[self.nodes[0]] -= current;
        sim.right[self.nodes[1]] += current;
    }

    fn load_small(&self, _: &Sim, small: &mut SmallSignal) {
        let current = Complex::from(self.count) * self.signal.small();
        small.right[self.nodes[0]] -= current;
        small.right[self.nodes[1]] += current;
    }

    fn accept(&mut self, sim: &mut Sim) {
        self.signal.accept(sim);
    }

    fn set_value(&mut self, value: f64) {
        self.signal.source.dc = Some(value);
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        let current = self.count * self.signal.value(sim);
        into(terminal, current)
    }

    fn small_current(&self, _: &Sim, _: &SmallSignal, _: &[Complex], terminal: usize) -> Complex {
        into(terminal, Complex::from(self.count) * self.signal.small())
    }
}
