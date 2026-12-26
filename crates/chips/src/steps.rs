//! Drivers that turn a stepper on by one step for each pulse, and hold the current in its coils:
//! A4988, DRV8825, TMC2209 and their like.
//!
//! Here is what their pins say. How they hold the current is up to the circuit around them.

use crate::{Act, Change, Drive, Feel};

/// The pins of [`Steps`], in the order that they are told in. The last ones aren't those of the
/// real chip: how much of the current each coil gets, what the current is, and its two bridges.
pub const PULSE: usize = 0;
const WAY: usize = 1;
const ON: usize = 2;
pub const RESET: usize = 3;
pub const SLEEP: usize = 4;
const MODE: usize = 5;
pub const INPUTS: usize = 8;
pub const COILS: [usize; 2] = [8, 9];
pub const LIMIT: usize = 10;
pub const BRIDGES: [usize; 4] = [11, 12, 13, 14];
pub const COUNT: usize = 15;
/// What [`LIMIT`] stands for when it is all the way up, in amperes.
pub const MOST: f64 = 4.0;
/// Small steps for a quarter of the way around, the finest that there are.
const QUARTER: i32 = 256;

/// What is at a pin.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Level {
    Low,
    High,
    Open,
}

/// A family of such drivers.
#[derive(Debug)]
pub struct Stepping {
    pub names: &'static [&'static str],
    /// What the pins are called, as the first ones of [`Steps`].
    pub pins: [&'static str; INPUTS],
    /// Which of them are low if they are open. Those for the size of the steps may be neither.
    lows: [bool; INPUTS],
    /// Whether it is on while its third pin is high.
    is_on_high: bool,
    /// Both ends of each coil.
    pub outputs: [&'static str; 4],
    pub supply: &'static str,
    pub reference: &'static str,
    pub senses: [&'static str; 2],
    /// The current is the voltage at the reference through this and through the resistors at its
    /// senses, with so many ohms of its own. If it measures inside, there are no others.
    pub divides: f64,
    pub inside: f64,
    pub has_senses: bool,
    /// The reference that it has if nothing is joined to its pin.
    pub usual: Option<f64>,
    /// What each of its transistors resists, in ohms.
    pub ohms: f64,
    /// The least supply, in volts, and the shortest pulse, in seconds.
    pub least: f64,
    shortest: f64,
    /// How many small steps it makes of one.
    parts: fn([Level; 3]) -> i32,
}

/// By the levels at the first, second and third pin, with an open one as low.
fn bits(all: [Level; 3]) -> usize {
    all.iter().zip([1, 2, 4]).filter(|(l, _)| **l == Level::High).map(|(_, b)| b).sum()
}

const ALLEGRO: Stepping = Stepping {
    names: &[],
    pins: ["STEP", "DIR", "ENABLE|EN", "RESET|RST", "SLEEP|SLP", "MS1", "MS2", "MS3"],
    // The small boards hold the sleep pin up.
    lows: [true, true, true, true, false, true, true, true],
    is_on_high: false,
    outputs: ["OUT1A|1A", "OUT1B|1B", "OUT2A|2A", "OUT2B|2B"],
    supply: "VBB|VBB1|VBB2|VMOT|VM",
    reference: "VREF|REF",
    senses: ["SENSE1", "SENSE2"],
    divides: 8.0,
    inside: 0.0,
    has_senses: true,
    usual: None,
    ohms: 0.32,
    least: 7.5,
    shortest: 1e-6,
    parts: |l| [1, 2, 4, 8, 1, 1, 1, 16][bits(l)],
};

const TI: Stepping = Stepping {
    pins: ["STEP", "DIR", "NENBL|EN|ENBL|NEN", "NRESET|RST|RESET", "NSLEEP|SLP|SLEEP", "MODE0|M0", "MODE1|M1", "MODE2|M2"],
    lows: [true; INPUTS],
    outputs: ["AOUT1|A1", "AOUT2|A2", "BOUT1|B1", "BOUT2|B2"],
    supply: "VMA|VMB|VM|VMOT",
    reference: "AVREF|VREF|BVREF",
    senses: ["ISENA|AISEN", "ISENB|BISEN"],
    divides: 5.0,
    ohms: 0.2,
    shortest: 1.9e-6,
    parts: |l| [1, 2, 4, 8, 16, 32, 32, 32][bits(l)],
    ..ALLEGRO
};

const TRINAMIC: Stepping = Stepping {
    pins: ["STEP", "DIR", "EN|ENN", "", "STDBY", "MS1|MS1/AD0|MS1AD0", "MS2|MS2/AD1|MS2AD1", ""],
    outputs: ["OA1", "OA2", "OB1", "OB2"],
    supply: "VS",
    reference: "VREF",
    senses: ["BRA", "BRB"],
    // 0.325 V is the most, at 2.5 V.
    divides: 2.5 / 0.325,
    inside: 0.02,
    usual: Some(2.5),
    ohms: 0.28,
    least: 4.75,
    shortest: 1e-7,
    parts: |l| [8, 2, 4, 16][bits(l) & 3],
    ..ALLEGRO
};

static ALL: [Stepping; 9] = [
    Stepping { names: &["A4988", "A4983"], ..ALLEGRO },
    Stepping { names: &["A4984", "A4985", "A3967"], parts: |l| [1, 2, 4, 8][bits(l) & 3], ..ALLEGRO },
    Stepping { names: &["A4982", "A3979"], parts: |l| [1, 2, 4, 16][bits(l) & 3], ..ALLEGRO },
    Stepping { names: &["DRV8825", "DRV8824"], ..TI },
    Stepping {
        names: &["DRV8811"],
        pins: ["STEP", "DIR", "ENABLEN|NENBL|ENABLE", "RESETN|RESET", "SLEEPN|SLEEP", "USM0", "USM1", ""],
        divides: 8.0,
        ohms: 0.5,
        parts: |l| [1, 2, 4, 8][bits(l) & 3],
        ..TI
    },
    Stepping {
        names: &["DRV8424", "DRV8434"],
        pins: ["STEP", "DIR", "ENABLE", "", "SLEEP|NSLEEP", "M0", "M1", ""],
        lows: [true, true, false, true, true, true, true, true],
        is_on_high: true,
        supply: "VM",
        reference: "VREF",
        divides: 1.32,
        inside: 1.0,
        has_senses: false,
        ohms: 0.165,
        least: 4.5,
        shortest: 9.7e-7,
        parts: |[a, b, _]| match (a, b) {
            (Level::Low, Level::Low) => 1,
            (_, Level::Low) => 2,
            (Level::Low, Level::High) => 4,
            (Level::High, Level::High) => 8,
            (Level::Open, Level::High) => 16,
            (Level::Low, Level::Open) => 32,
            (Level::Open, Level::Open) => 128,
            (Level::High, Level::Open) => 256,
        },
        ..TI
    },
    Stepping { names: &["TMC2208"], ..TRINAMIC },
    Stepping { names: &["TMC2209", "TMC2226"], ohms: 0.17, parts: |l| [8, 32, 64, 16][bits(l) & 3], ..TRINAMIC },
    Stepping { names: &["TMC2224", "TMC2225"], parts: |l| [4, 8, 16, 32][bits(l) & 3], ..TRINAMIC },
];

/// The driver that a name in capitals stands for.
pub fn stepping(names: &str) -> Option<&'static Stepping> {
    let words = || names.split(|c: char| !c.is_ascii_alphanumeric());
    ALL.iter().find(|s| s.names.iter().any(|n| words().any(|w| w.starts_with(n))))
}

impl Stepping {
    /// What it does. `used` tells which of its pins lead anywhere. Without a reference and resistors
    /// that tell its current, as on small boards, a person sets it. Those boards hold the pins for reset
    /// and sleep up, if these are joined to each other.
    pub fn act(&'static self, used: [bool; INPUTS], is_set: bool, is_joined: bool) -> Box<dyn Act> {
        let mut levels = [Level::Open; INPUTS];
        for (k, level) in levels.iter_mut().enumerate().take(MODE) {
            *level = if self.lows[k] { Level::Low } else { Level::High };
        }
        let is_up = is_joined && (!is_set || !self.lows[SLEEP]);
        if is_up {
            (levels[RESET], levels[SLEEP]) = (Level::High, Level::High);
        }
        Box::new(Steps {
            is_up,
            is: self,
            used,
            levels,
            limit: (!is_set).then_some(1.0),
            has_power: false,
            at: QUARTER / 2,
            rose: f64::NEG_INFINITY,
            is_short: false,
            has_news: false,
        })
    }
}

#[derive(Clone, Debug)]
struct Steps {
    is: &'static Stepping,
    used: [bool; INPUTS],
    /// Whether reset and sleep are held up without a wire from elsewhere.
    is_up: bool,
    levels: [Level; INPUTS],
    /// What a person has set, in amperes.
    limit: Option<f64>,
    has_power: bool,
    /// Where the field points to. It starts between both coils.
    at: i32,
    rose: f64,
    is_short: bool,
    has_news: bool,
}

fn share(part: f64) -> Drive {
    Drive::Share((65535.0 * part.clamp(0.0, 1.0)).round() as u16)
}

impl Steps {
    fn has(&self, pin: usize) -> bool {
        self.levels[pin] == Level::High
    }

    fn is_held(&self) -> bool {
        // Those of Trinamic have no such pin, and one that is high to sleep.
        let sleeps = self.has(SLEEP) == (self.is.pins[SLEEP] == "STDBY");
        !self.is.pins[RESET].is_empty() && !self.has(RESET) || sleeps
    }

    fn is_on(&self) -> bool {
        self.has_power && !self.is_held() && self.has(ON) == self.is.is_on_high
    }

    /// How much of its current each coil gets.
    fn point(&self, out: &mut Vec<Change>) {
        let angle = f64::from(self.at) / f64::from(QUARTER) * std::f64::consts::FRAC_PI_2;
        for (pin, part) in COILS.into_iter().zip([angle.cos(), angle.sin()]) {
            out.push(Change { pin, to: share(0.5 + 0.5 * part), after: 0.0 });
        }
    }

    fn tell(&self, out: &mut Vec<Change>) {
        self.point(out);
        let mut add = |pin, to| out.push(Change { pin, to, after: 0.0 });
        if let Some(amps) = self.limit {
            add(LIMIT, share(amps / MOST));
        }
        let bridges = if self.is_on() { Drive::High } else { Drive::Off };
        BRIDGES.into_iter().for_each(|b| add(b, bridges));
    }
}

impl Act for Steps {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn power(&mut self, _: f64, is_on: bool, out: &mut Vec<Change>) {
        (self.has_power, self.at) = (is_on, QUARTER / 2);
        self.tell(out);
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        if !self.used[pin] {
            return;
        }
        let was = std::mem::replace(&mut self.levels[pin], if is_high { Level::High } else { Level::Low });
        if !self.has_power {
            return;
        }
        match pin {
            PULSE if is_high && was != Level::High => {
                self.rose = now;
                if self.is_held() {
                    return;
                }
                let modes = [5, 6, 7].map(|k| self.levels[k]);
                let size = QUARTER / (self.is.parts)(modes);
                let way = if self.has(WAY) { size } else { -size };
                self.at = (self.at + way).rem_euclid(4 * QUARTER);
                return self.point(out);
            }
            PULSE => {
                self.is_short |= now - self.rose < 0.98 * self.is.shortest;
                return;
            }
            RESET if !is_high => self.at = QUARTER / 2,
            WAY | MODE.. => return,
            _ => {}
        }
        self.tell(out);
    }

    fn due(&self) -> f64 {
        if self.has_news { 0.0 } else { f64::INFINITY }
    }

    fn wake(&mut self, _: f64, out: &mut Vec<Change>) {
        self.has_news = false;
        self.tell(out);
    }

    fn feels(&self) -> Vec<Feel> {
        let of = |value| Feel { name: "current limit", unit: "A", least: 0.0, most: MOST, value };
        self.limit.map(of).into_iter().collect()
    }

    fn feel(&mut self, _: usize, value: f64) {
        (self.limit, self.has_news) = (Some(value), true);
    }

    fn warns(&self) -> Option<&'static str> {
        let is_open = |pin: usize| !self.is.pins[pin].is_empty() && !self.used[pin] && self.is.lows[pin] && !self.is_up;
        if self.has_power && is_open(RESET) {
            return Some("is held in reset, as nothing is joined to its pin for that. Join it to the one for sleep, or to its logic supply");
        }
        if self.has_power && is_open(SLEEP) && self.is.pins[SLEEP] != "STDBY" {
            return Some("sleeps, as nothing is joined to its pin for that. Join it to its logic supply");
        }
        self.is_short.then_some("gets pulses that are shorter than its data sheet allows, so it may miss steps")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shares(out: &[Change]) -> [f64; 2] {
        COILS.map(|pin| match out.iter().rev().find(|c| c.pin == pin).unwrap().to {
            Drive::Share(s) => f64::from(s) / 65535.0 * 2.0 - 1.0,
            other => panic!("{other:?}"),
        })
    }

    /// The table of currents in the data sheet of the A4988, in sixteenths: 70.71 % for both at the
    /// start, then 63.44 and 77.30 %.
    #[test]
    fn an_a4988_goes_through_its_table() {
        let mut out = Vec::new();
        let mut chip = stepping("A4988SETTR-T").unwrap().act([true; INPUTS], true, false);
        chip.power(0.0, true, &mut out);
        for (pin, is_high) in [(2, false), (3, true), (4, true), (5, true), (6, true), (7, true), (1, true)] {
            chip.edge(0.0, pin, is_high, &mut out);
        }
        assert!(shares(&out).iter().all(|s| (s - 0.7071).abs() < 1e-3));
        assert!(out.iter().rev().take(4).all(|c| c.to == Drive::High));
        let pulse = |chip: &mut Box<dyn Act>, out: &mut Vec<Change>| {
            chip.edge(0.0, 0, true, out);
            chip.edge(2e-6, 0, false, out);
        };
        pulse(&mut chip, &mut out);
        let [a, b] = shares(&out);
        assert!((a - 0.6344).abs() < 1e-3 && (b - 0.7730).abs() < 1e-3, "{a} {b}");
        // 64 of them go around once.
        (0..63).for_each(|_| pulse(&mut chip, &mut out));
        assert!(shares(&out).iter().all(|s| (s - 0.7071).abs() < 1e-3));
        assert_eq!(chip.warns(), None);
        // Switched off, it lets go of the motor.
        chip.edge(1.0, 2, true, &mut out);
        assert!(out.iter().rev().take(4).all(|c| c.to == Drive::Off));
    }

    #[test]
    fn an_open_reset_holds_it() {
        let mut used = [true; INPUTS];
        used[RESET] = false;
        let mut chip = stepping("POLOLU_BREAKOUT_A4988").unwrap().act(used, false, false);
        chip.power(0.0, true, &mut Vec::new());
        assert!(chip.warns().unwrap().contains("held in reset"));
        assert_eq!(chip.feels()[0].value, 1.0);
        // Joined to the pin for sleep, which the small board holds up, it runs.
        used[SLEEP] = false;
        let mut chip = stepping("POLOLU_BREAKOUT_A4988").unwrap().act(used, false, true);
        chip.power(0.0, true, &mut Vec::new());
        assert_eq!(chip.warns(), None);
        assert!(stepping("TMC2130-LA").is_none());
    }
}
