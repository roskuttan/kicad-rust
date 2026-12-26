//! Sixteen outputs that switch on and off in a rhythm, for servos and lamps: PCA9685.

use crate::slave::{Slave, on};
use crate::{Change, Drive, Model, PLAIN, Talks};

const PINS: &[&str] = &[
    "SDA", "SCL", "A0", "A1", "A2", "A3", "A4", "A5", "OE|~{OE}|OE#", "LED0|PWM0|CH0", "LED1|PWM1|CH1",
    "LED2|PWM2|CH2", "LED3|PWM3|CH3", "LED4|PWM4|CH4", "LED5|PWM5|CH5", "LED6|PWM6|CH6", "LED7|PWM7|CH7",
    "LED8|PWM8|CH8", "LED9|PWM9|CH9", "LED10|PWM10|CH10", "LED11|PWM11|CH11", "LED12|PWM12|CH12",
    "LED13|PWM13|CH13", "LED14|PWM14|CH14", "LED15|PWM15|CH15",
];
const FIRST: usize = 9;

pub const MODELS: &[Model] = &[Model {
    names: &["PCA9685"],
    pins: PINS,
    listens: &[1, 2, 3, 4, 5, 6, 7, 8],
    numbers: &[
        (28, &[27, 26, 1, 2, 3, 4, 5, 24, 23, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 17, 18, 19, 20, 21, 22]),
    ],
    least: 2.3,
    // 25 mA at 0.5 V and less.
    ohms: 15.0,
    make: |_| on(Waves::new()),
    ..PLAIN
}];

/// Its own clock.
const CLOCK: f64 = 25e6;
/// Steps of a round.
const ROUND: u16 = 4096;

const SLEEPS: u8 = 0x10;
const ALL_CALL: u8 = 1;

#[derive(Clone, Debug)]
struct Waves {
    has_power: bool,
    straps: u8,
    is_off: bool,
    modes: [u8; 2],
    others: [u8; 4],
    scale: u8,
    /// For each output the step at which it goes on and that at which it goes off, with a flag above
    /// for always.
    told: [[u16; 2]; 16],
    /// The same as it is used, from the end of a talk on.
    used: [[u16; 2]; 16],
    at: Option<u8>,
    next: u8,
    shown: [Drive; 16],
    /// When this round began.
    since: f64,
    /// The step of the round up to which all is shown.
    step: u16,
    /// When the next output changes.
    due: f64,
}

impl Waves {
    fn new() -> Waves {
        Waves {
            has_power: false,
            straps: 0,
            is_off: false,
            modes: [SLEEPS | ALL_CALL, 4],
            others: [0xE2, 0xE4, 0xE8, 0xE0],
            scale: 0x1E,
            told: [[0, 0x1000]; 16],
            used: [[0, 0x1000]; 16],
            at: None,
            next: 0,
            shown: [Drive::Off; 16],
            since: 0.0,
            step: 0,
            due: f64::INFINITY,
        }
    }

    /// Seconds for a step.
    fn every(&self) -> f64 {
        (f64::from(self.scale.max(3)) + 1.0) / CLOCK
    }

    fn is_high(&self, k: usize) -> bool {
        let [on, off] = self.used[k];
        if off & 0x1000 != 0 || self.modes[0] & SLEEPS != 0 {
            return false;
        }
        if on & 0x1000 != 0 {
            return true;
        }
        if on < off { (on..off).contains(&self.step) } else { on != off && !(off..on).contains(&self.step) }
    }

    fn read(&self, at: u8) -> u8 {
        match at {
            0 | 1 => self.modes[usize::from(at)],
            2..=5 => self.others[usize::from(at) - 2],
            6..=0x45 => {
                let at = usize::from(at) - 6;
                self.told[at / 4][at % 4 / 2].to_le_bytes()[at % 2]
            }
            0xFE => self.scale,
            _ => 0,
        }
    }

    fn write(&mut self, now: f64, at: u8, value: u8) {
        match at {
            0 => {
                let was_asleep = self.modes[0] & SLEEPS != 0;
                // The highest bit is a wish, and gone as it is fulfilled.
                self.modes[0] = value & 0x7F;
                if was_asleep && value & SLEEPS == 0 {
                    // Its clock needs half a millisecond.
                    (self.since, self.step) = (now + 5e-4, 0);
                }
            }
            1 => self.modes[1] = value & 0x1F,
            2..=5 => self.others[usize::from(at) - 2] = value & 0xFE,
            6..=0x45 | 0xFA..=0xFD => {
                let (all, part) = match at {
                    0xFA.. => (0..16, usize::from(at - 0xFA)),
                    _ => (usize::from(at - 6) / 4..usize::from(at - 6) / 4 + 1, usize::from(at - 6) % 4),
                };
                for word in &mut self.told[all] {
                    let mut bytes = word[part / 2].to_le_bytes();
                    bytes[part % 2] = value & if part % 2 == 1 { 0x1F } else { 0xFF };
                    word[part / 2] = u16::from_le_bytes(bytes);
                }
            }
            // Only while it sleeps.
            0xFE if self.modes[0] & SLEEPS != 0 => self.scale = value,
            _ => {}
        }
    }

    /// Looks for the next step at which anything changes.
    fn plan(&mut self) {
        let is_still = !self.has_power || self.modes[0] & SLEEPS != 0;
        let steps = self.used.iter().filter(|[on, off]| (on | off) & 0x1000 == 0 && on != off).flatten();
        let later = steps.clone().filter(|s| **s > self.step).min();
        let next = later.copied().or_else(|| steps.min().map(|s| s + ROUND));
        self.due = match next {
            Some(step) if !is_still => self.since + f64::from(step) * self.every(),
            _ => f64::INFINITY,
        };
    }
}

impl Talks for Waves {
    fn answers(&self, _now: f64, address: u8) -> bool {
        let is_other = |k: usize, bit: u8| self.modes[0] & bit != 0 && self.others[k] >> 1 == address;
        self.has_power
            && (address == 0x40 | self.straps
                || is_other(0, 8)
                || is_other(1, 4)
                || is_other(2, 2)
                || is_other(3, ALL_CALL))
    }

    fn begins(&mut self, _now: f64, _address: u8, reads: bool) {
        self.at = reads.then_some(self.next);
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        match self.at {
            None => self.at = Some(byte),
            Some(at) => {
                self.write(now, at, byte);
                self.at = Some(self.after(at));
                if self.modes[1] & 8 != 0 {
                    self.used = self.told;
                }
            }
        }
        self.next = self.at.unwrap_or(0);
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        let at = self.next;
        self.next = self.after(at);
        self.read(at)
    }

    fn ends(&mut self, _now: f64) {
        self.used = self.told;
    }
}

impl Waves {
    fn after(&self, at: u8) -> u8 {
        let goes_on = self.modes[0] & 0x20 != 0;
        if goes_on { if at == 0x45 { 0 } else { at.wrapping_add(1) } } else { at }
    }
}

impl Slave for Waves {
    fn power(&mut self, now: f64, is_on: bool) {
        *self = Waves { has_power: is_on, straps: self.straps, is_off: self.is_off, since: now, ..Waves::new() };
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        match pin {
            2..=7 => self.straps = self.straps & !(1 << (pin - 2)) | u8::from(is_high) << (pin - 2),
            8 => self.is_off = is_high,
            _ => {}
        }
    }

    fn shows(&mut self, _now: f64, out: &mut Vec<Change>) {
        let mode = self.modes[1];
        let (pushes, turns) = (mode & 4 != 0, mode & 0x10 != 0);
        for k in 0..16 {
            let to = match self.is_high(k) != turns {
                _ if !self.has_power => Drive::Off,
                // What it does while switched off as a whole can be chosen.
                _ if self.is_off && mode & 3 == 0 => Drive::Low,
                _ if self.is_off && (mode & 3 != 1 || !pushes) => Drive::Off,
                _ if self.is_off => Drive::High,
                false => Drive::Low,
                true if pushes => Drive::High,
                true => Drive::Off,
            };
            if self.shown[k] != to {
                self.shown[k] = to;
                out.push(Change { pin: FIRST + k, to, after: 0.0 });
            }
        }
        self.plan();
    }

    fn due(&self) -> f64 {
        self.due
    }

    fn wake(&mut self, now: f64, out: &mut Vec<Change>) {
        let steps = ((now - self.since) / self.every()).round().max(0.0);
        let rounds = (steps / f64::from(ROUND)).floor();
        self.since += rounds * f64::from(ROUND) * self.every();
        self.step = (steps - rounds * f64::from(ROUND)) as u16;
        self.shows(now, out);
    }

    fn misses(&self) -> Option<&'static str> {
        (self.modes[0] & 0x40 != 0).then_some("the clock from outside")
    }

    fn shared(&self) -> Option<u8> {
        Some(self.others[3] >> 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slave::tests::Line;

    #[test]
    fn moves_a_servo() {
        let mut line = Line::new("PCA9685PW");
        assert_eq!(line.chip.addresses(), [0x40]);
        assert_eq!(line.drive(FIRST), Drive::Low);
        // What Adafruit's library does for 50 pulses a second.
        line.write(0x40, &[0, 0x10]);
        line.write(0x40, &[0xFE, 121]);
        line.write(0x40, &[0, 0x21]);
        line.rests(5e-3);
        line.write(0x40, &[0, 0xA1]);
        assert_eq!(line.read(0x40, &[0xFE], 1), [121]);
        // 1.5 ms of 20.
        line.write(0x40, &[6 + 4 * 3, 0, 0, 307_u16 as u8, (307_u16 >> 8) as u8]);
        assert_eq!(line.read(0x40, &[6 + 4 * 3], 4), [0, 0, 0x33, 1]);
        line.rests(0.02);
        assert_eq!(line.count(FIRST + 3, 1.0), 100);
        while line.drive(FIRST + 3) != Drive::Low {
            line.rests(1e-5);
        }
        while line.drive(FIRST + 3) != Drive::High {
            line.rests(1e-6);
        }
        let from = line.now;
        while line.drive(FIRST + 3) == Drive::High {
            line.rests(1e-6);
        }
        assert!((line.now - from - 307.0 * 122.0 / 25e6).abs() < 3e-6);
        assert_eq!(line.count(FIRST, 0.1), 0);
        // Always on, then all off at once by the address that all of them have.
        line.write(0x40, &[6, 0, 0x10, 0, 0]);
        assert_eq!(line.drive(FIRST), Drive::High);
        line.write(0x70, &[0xFD, 0x10]);
        line.rests(1e-3);
        assert_eq!(line.count(FIRST + 3, 0.1), 0);
        assert_eq!((line.drive(FIRST), line.drive(FIRST + 3)), (Drive::Low, Drive::Low));
    }
}
