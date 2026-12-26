//! The servo of a model: a motor with gears that goes to an angle. The length of its pulses tells
//! which, from 0.544 ms for 0° to 2.4 ms for 180°, as most programs have it.

use crate::{Act, Change};

/// The pulses for both ends, in seconds, and the angle between them.
const ENDS: (f64, f64) = (5.44e-4, 2.4e-3);
const SPAN: f64 = 180.0;
/// Pulses that are meant for a servo, and how far apart they are.
const PULSE: (f64, f64) = (4e-4, 2.7e-3);
const APART: (f64, f64) = (2.5e-3, 0.05);
/// So many in a row show that it is one, if nothing on the board says so.
const SURE: u32 = 3;
/// Without pulses it lets go after this time.
const LETS_GO: f64 = 0.1;
/// A tenth of a second for 60°, as small ones need at 5 V, in degrees a second.
const SPEED: f64 = 600.0;
/// What it takes at rest and while it turns, in amperes.
const RESTS: f64 = 0.008;
const TURNS: f64 = 0.25;
/// It doesn't move for less than that, in degrees.
const NEAR: f64 = 0.5;

/// A servo at a plug. `is_told`: whether the board says that it is one, or only its pulses.
pub fn servo(is_told: bool) -> Box<dyn Act> {
    let rose = f64::NEG_INFINITY;
    Box::new(Servo { is_told, has_power: false, rose, pulses: 0, from: 90.0, since: 0.0, to: 90.0 })
}

#[derive(Clone, Debug)]
struct Servo {
    is_told: bool,
    has_power: bool,
    /// When its last pulse began.
    rose: f64,
    /// How many good ones there were in a row.
    pulses: u32,
    /// Where it was at that time, and where it is going.
    from: f64,
    since: f64,
    to: f64,
}

impl Servo {
    fn is_sure(&self) -> bool {
        self.is_told || self.pulses >= SURE
    }

    fn at(&self, now: f64) -> f64 {
        let way = self.to - self.from;
        self.from + way.signum() * way.abs().min(SPEED * (now - self.since).max(0.0))
    }

    /// When it gets there.
    fn there(&self) -> f64 {
        self.since + (self.to - self.from).abs() / SPEED
    }

    fn go(&mut self, now: f64, to: f64) {
        (self.from, self.since) = (self.at(now), now);
        self.to = to;
    }
}

impl Act for Servo {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn power(&mut self, now: f64, is_on: bool, _: &mut Vec<Change>) {
        self.has_power = is_on;
        self.go(now, self.at(now));
        self.rose = f64::NEG_INFINITY;
    }

    fn edge(&mut self, now: f64, _: usize, is_high: bool, _: &mut Vec<Change>) {
        if !self.has_power {
            return;
        }
        if is_high {
            let apart = now - self.rose;
            if self.rose.is_finite() && !(APART.0..APART.1).contains(&apart) {
                self.pulses = if self.pulses >= SURE { self.pulses } else { 0 };
            }
            self.rose = now;
            return;
        }
        let long = now - self.rose;
        if !(PULSE.0..PULSE.1).contains(&long) {
            self.pulses = if self.pulses >= SURE { self.pulses } else { 0 };
            return;
        }
        self.pulses = self.pulses.saturating_add(1);
        let part = ((long - ENDS.0) / (ENDS.1 - ENDS.0)).clamp(0.0, 1.0);
        if self.is_sure() && (SPAN * part - self.to).abs() > NEAR {
            self.go(now, SPAN * part);
        }
    }

    fn due(&self) -> f64 {
        let is_moving = self.to != self.from;
        if is_moving { self.there().min(self.rose + LETS_GO) } else { f64::INFINITY }
    }

    fn wake(&mut self, now: f64, _: &mut Vec<Change>) {
        // It is there, or nobody tells it any more where to go.
        let at = match now + 1e-9 {
            n if n >= self.there() => self.to,
            n if n >= self.rose + LETS_GO => self.at(now),
            _ => return,
        };
        (self.from, self.to, self.since) = (at, at, now);
    }

    fn amps(&self, now: f64) -> f64 {
        match self.has_power && self.is_sure() {
            false => 0.0,
            true if self.to != self.from && now < self.there() => TURNS,
            true => RESTS,
        }
    }

    fn is_there(&self) -> bool {
        self.is_sure()
    }

    fn turned(&self, now: f64) -> Option<f64> {
        self.is_sure().then(|| self.at(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pulses(servo: &mut Box<dyn Act>, from: f64, long: f64, count: u32) -> f64 {
        let mut out = Vec::new();
        for k in 0..count {
            let start = from + 0.02 * f64::from(k);
            for (at, is_high) in [(start, true), (start + long, false)] {
                while servo.due() <= at {
                    servo.wake(servo.due(), &mut out);
                }
                servo.edge(at, 0, is_high, &mut out);
            }
        }
        from + 0.02 * f64::from(count)
    }

    #[test]
    fn goes_where_its_pulses_say_as_fast_as_it_can() {
        let mut servo = servo(true);
        servo.power(0.0, true, &mut Vec::new());
        assert_eq!(servo.turned(0.0), Some(90.0));
        // 90° take 0.15 s.
        let now = pulses(&mut servo, 0.0, 2.4e-3, 5);
        assert!((servo.turned(now).unwrap() - 90.0 - 600.0 * (now - 2.4e-3)).abs() < 0.1);
        assert_eq!(servo.amps(now), TURNS);
        let now = pulses(&mut servo, now, 2.4e-3, 10);
        assert!((servo.turned(now).unwrap() - 180.0).abs() < 0.01);
        assert_eq!(servo.amps(now), RESTS);
    }

    #[test]
    fn a_plug_is_one_only_once_its_pulses_say_so() {
        let mut servo = servo(false);
        servo.power(0.0, true, &mut Vec::new());
        // A light that is dimmed gets quicker and longer ones.
        for k in 0..100 {
            let at = 1e-3 * f64::from(k);
            servo.edge(at, 0, true, &mut Vec::new());
            servo.edge(at + 5e-4, 0, false, &mut Vec::new());
        }
        assert_eq!((servo.turned(0.1), servo.amps(0.1)), (None, 0.0));
        let now = pulses(&mut servo, 1.0, 1.472e-3, 4);
        assert!((servo.turned(now).unwrap() - 90.0).abs() < 0.1);
    }
}
