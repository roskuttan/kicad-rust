//! Sensors at a single wire: the DS18B20 with its 1-Wire bus, and the DHT11 and DHT22 with their
//! own way to talk. The wire needs a resistor to the supply, as in reality.

use crate::air::{damp, warmth};
use crate::noise::Noise;
use crate::{Act, Change, Drive, Feel, Model, PLAIN};
use std::collections::VecDeque;

pub const MODELS: &[Model] = &[
    Model {
        names: &["DS18B20", "MAX31820"],
        pins: &["DQ|DATA|DAT|D|OUT|SIG|DQ/VDD"],
        numbers: &[(3, &[2])],
        listens: &[],
        least: 2.8,
        // It has fixed thresholds, 0.8 V and 2.2 V at most.
        sees: (0.42, 0.3),
        ohms: 60.0,
        needs: 1,
        make: |_| Box::new(Probe::new()),
        ..PLAIN
    },
    Model {
        names: &["DHT22", "AM2302", "AM2301", "RHT03", "DHT21", "DHT11"],
        pins: &["DATA|DAT|D|OUT|SDA|IO|DQ|SIG|S"],
        numbers: &[(4, &[2]), (3, &[2])],
        listens: &[],
        least: 2.8,
        needs: 1,
        make: |name| Box::new(Damp::new(name)),
        ..PLAIN
    },
];

const LINE: usize = 0;

// DS18B20. Times in seconds.

/// A low this long is a reset. The data sheet asks for 480 µs, and the chip is content with less.
const RESET: f64 = 4e-4;
/// It waits so long with its answer, and then says for this time that it is there.
const PRESENCE: (f64, f64) = (3e-5, 1.2e-4);
/// It looks at the line, or lets go of it, so long after a slot began. 15 to 60 µs by the data sheet.
const SAMPLE: f64 = 3e-5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    /// Between two slots.
    Rests,
    /// Until it says that it is there, and while it does.
    Waits,
    Tells,
    /// Until it looks at the line.
    Samples,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// Somebody else is meant, until the next reset.
    Out,
    /// Which chip is meant?
    Whom,
    Match,
    /// All say the next bit of their numbers and its opposite, then those go on that have the bit
    /// which comes.
    Search,
    /// What is it to do?
    What,
    Writes,
    Converts,
    Gives,
}

#[derive(Clone, Debug)]
struct Probe {
    has_power: bool,
    is_high: bool,
    fell: f64,
    due: f64,
    step: Step,
    mode: Mode,
    /// Its number, with the family at the start and a sum over it at the end.
    number: [u8; 8],
    heard: Vec<bool>,
    says: VecDeque<bool>,
    /// The result, the two alarms and how fine it measures.
    raw: i16,
    set: [u8; 3],
    kept: [u8; 3],
    ready: f64,
    warm: f64,
    noise: Noise,
}

/// The sum that Dallas uses, x⁸ + x⁵ + x⁴ + 1.
fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |sum, byte| {
        (0..8).fold(sum ^ byte, |s, _| if s & 1 != 0 { s >> 1 ^ 0x8C } else { s >> 1 })
    })
}

fn bits(bytes: &[u8]) -> impl Iterator<Item = bool> + '_ {
    bytes.iter().flat_map(|b| (0..8).map(move |k| b >> k & 1 != 0))
}

impl Probe {
    fn new() -> Probe {
        let mut new = Probe {
            has_power: false,
            is_high: false,
            fell: 0.0,
            due: f64::INFINITY,
            step: Step::Rests,
            mode: Mode::Out,
            number: [0; 8],
            heard: Vec::new(),
            says: VecDeque::new(),
            raw: 0,
            set: [0; 3],
            kept: [0x4B, 0x46, 0x7F],
            ready: 0.0,
            warm: 25.0,
            noise: Noise::new(18),
        };
        new.seat(0);
        new
    }

    /// The steps of the result, as bits that are missing, and the time that it takes.
    fn fine(&self) -> (u32, f64) {
        let missing = 3 - u32::from(self.set[2] >> 5 & 3);
        (missing, 0.75 / f64::from(1 << missing))
    }

    fn scratch(&self) -> [u8; 9] {
        let [low, high] = self.raw.to_le_bytes();
        let [a, b, c] = self.set;
        let mut all = [low, high, a, b, c, 0xFF, 0x0C, 0x10, 0];
        all[8] = sum(&all[..8]);
        all
    }

    /// The byte that was heard, once it is whole.
    fn byte(&mut self) -> Option<u8> {
        let all = <[bool; 8]>::try_from(&self.heard[..]).ok()?;
        self.heard.clear();
        Some((0..8).fold(0, |byte, k| byte | u8::from(all[k]) << k))
    }

    fn hear(&mut self, now: f64, bit: bool) {
        self.heard.push(bit);
        match self.mode {
            Mode::Match => {
                let at = self.heard.len() - 1;
                if bits(&self.number).nth(at) != Some(bit) {
                    self.mode = Mode::Out;
                } else if at == 63 {
                    (self.mode, self.heard) = (Mode::What, Vec::new());
                }
            }
            Mode::Search => {
                let at = self.heard.len() - 1;
                if bits(&self.number).nth(at) != Some(bit) {
                    self.mode = Mode::Out;
                } else if at == 63 {
                    (self.mode, self.heard) = (Mode::What, Vec::new());
                } else {
                    self.show_bit(at + 1);
                }
            }
            Mode::Whom => {
                let Some(byte) = self.byte() else { return };
                let high = (self.raw >> 4) as i8;
                let is_alarm = high >= self.set[0] as i8 || high <= self.set[1] as i8;
                self.mode = match byte {
                    0xCC => Mode::What,
                    0x55 => Mode::Match,
                    0x33 => {
                        self.says = bits(&self.number).collect();
                        Mode::What
                    }
                    0xF0 => Mode::Search,
                    0xEC if is_alarm => Mode::Search,
                    _ => Mode::Out,
                };
                if self.mode == Mode::Search {
                    self.show_bit(0);
                }
            }
            Mode::What => {
                let Some(byte) = self.byte() else { return };
                self.mode = match byte {
                    0x44 => {
                        let (missing, takes) = self.fine();
                        // Within half a degree by the data sheet, most are much better.
                        let value = self.warm + 0.02 * self.noise.next();
                        let raw = (value.clamp(-55.0, 125.0) * 16.0).round() as i16;
                        self.raw = raw >> missing << missing;
                        self.ready = now + takes;
                        Mode::Converts
                    }
                    0xBE => {
                        self.says = bits(&self.scratch()).collect();
                        Mode::Gives
                    }
                    0x4E => Mode::Writes,
                    0x48 => {
                        self.kept = self.set;
                        self.ready = now + 0.01;
                        Mode::Converts
                    }
                    0xB8 => {
                        self.set = self.kept;
                        self.ready = now;
                        Mode::Converts
                    }
                    // It has a supply of its own.
                    0xB4 => Mode::Gives,
                    _ => Mode::Out,
                };
            }
            Mode::Writes => {
                if self.heard.len() == 24 {
                    let all = std::mem::take(&mut self.heard);
                    for (k, own) in self.set.iter_mut().enumerate() {
                        *own = (0..8).fold(0, |byte, i| byte | u8::from(all[k * 8 + i]) << i);
                    }
                    self.set[2] = self.set[2] & 0x60 | 0x1F;
                    self.mode = Mode::Out;
                }
            }
            Mode::Out | Mode::Converts | Mode::Gives => self.heard.clear(),
        }
    }

    fn show_bit(&mut self, at: usize) {
        let bit = bits(&self.number).nth(at).unwrap_or(true);
        self.says.extend([bit, !bit]);
    }
}

impl Act for Probe {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn seat(&mut self, place: u32) {
        let [a, b, c, d] = (place.wrapping_mul(0x9E37_79B1) ^ 0x0416_5A2C).to_le_bytes();
        self.number = [0x28, a, b, c, d, 0x01, 0, 0];
        self.number[7] = sum(&self.number[..7]);
        self.noise = Noise::new(18 + 2 * u64::from(place));
    }

    fn power(&mut self, _now: f64, is_on: bool, out: &mut Vec<Change>) {
        let old = self.clone();
        *self = Probe {
            number: old.number,
            kept: old.kept,
            warm: old.warm,
            noise: old.noise,
            ..Probe::new()
        };
        (self.has_power, self.is_high) = (is_on, old.is_high);
        self.set = self.kept;
        // 85 °C until the first measurement, by which programs know that one is missing.
        self.raw = 85 * 16;
        out.push(Change { pin: LINE, to: Drive::Off, after: 0.0 });
    }

    fn edge(&mut self, now: f64, _pin: usize, is_high: bool, out: &mut Vec<Change>) {
        self.is_high = is_high;
        if is_high {
            // Its own low is never that long.
            if now - self.fell > RESET && self.has_power {
                (self.mode, self.step) = (Mode::Whom, Step::Waits);
                self.heard.clear();
                self.says.clear();
                self.due = now + PRESENCE.0;
            }
            return;
        }
        self.fell = now;
        if self.step != Step::Rests || !self.has_power {
            return;
        }
        // Each slot begins with a fall.
        let says = match self.mode {
            Mode::Out => return,
            Mode::Converts => Some(now >= self.ready),
            Mode::Gives => Some(self.says.pop_front().unwrap_or(true)),
            _ => self.says.pop_front(),
        };
        match says {
            Some(true) => {}
            Some(false) => {
                out.push(Change { pin: LINE, to: Drive::Low, after: 0.0 });
                out.push(Change { pin: LINE, to: Drive::Off, after: SAMPLE });
            }
            None => (self.step, self.due) = (Step::Samples, now + SAMPLE),
        }
    }

    fn due(&self) -> f64 {
        self.due
    }

    fn wake(&mut self, now: f64, out: &mut Vec<Change>) {
        self.due = f64::INFINITY;
        match self.step {
            Step::Waits => {
                out.push(Change { pin: LINE, to: Drive::Low, after: 0.0 });
                (self.step, self.due) = (Step::Tells, now + PRESENCE.1);
            }
            Step::Tells => {
                out.push(Change { pin: LINE, to: Drive::Off, after: 0.0 });
                self.step = Step::Rests;
            }
            Step::Samples => {
                self.step = Step::Rests;
                self.hear(now, self.is_high);
            }
            Step::Rests => {}
        }
    }

    fn feels(&self) -> Vec<Feel> {
        vec![warmth(self.warm, -55.0, 125.0)]
    }

    fn feel(&mut self, _which: usize, value: f64) {
        self.warm = value;
    }
}

// DHT11 and DHT22.

/// It measures no more often than this, and not at all for the first second.
const PAUSE: f64 = 2.0;

#[derive(Clone, Debug)]
struct Damp {
    /// The DHT11, with whole numbers only.
    is_plain: bool,
    has_power: bool,
    begun: f64,
    fell: f64,
    /// What it does with the line and for how long, one after the other.
    plan: VecDeque<(Drive, f64)>,
    due: f64,
    world: [f64; 2],
    last: Option<(f64, [u8; 5])>,
    noise: Noise,
}

/// Whether it is a DHT11, by which of the names comes first.
fn is_plain(name: &str) -> bool {
    let name = name.to_uppercase();
    let other = ["DHT2", "AM23", "RHT03"].iter().filter_map(|n| name.find(n)).min();
    name.find("DHT11").is_some_and(|at| other.is_none_or(|o| at < o))
}

impl Damp {
    fn new(name: &str) -> Damp {
        Damp {
            is_plain: is_plain(name),
            has_power: false,
            begun: 0.0,
            fell: f64::INFINITY,
            plan: VecDeque::new(),
            due: f64::INFINITY,
            world: [25.0, 45.0],
            last: None,
            noise: Noise::new(22),
        }
    }

    fn measure(&mut self, now: f64) -> [u8; 5] {
        if let Some((when, old)) = self.last
            && now - when < if self.is_plain { 1.0 } else { PAUSE }
        {
            return old;
        }
        let warm = self.world[0] + 0.05 * self.noise.next();
        let damp = (self.world[1] + 0.1 * self.noise.next()).clamp(0.0, 100.0);
        let mut all = [0; 5];
        if self.is_plain {
            let (warm, damp) = (warm.clamp(0.0, 50.0), damp.clamp(20.0, 90.0));
            (all[0], all[2]) = (damp.round() as u8, warm as u8);
            all[3] = (warm.fract() * 10.0) as u8;
        } else {
            let part = (warm.clamp(-40.0, 80.0) * 10.0).round();
            let warm = part.abs() as u16 | if part < 0.0 { 0x8000 } else { 0 };
            [all[0], all[1]] = ((damp * 10.0).round() as u16).to_be_bytes();
            [all[2], all[3]] = warm.to_be_bytes();
        }
        all[4] = all[..4].iter().fold(0, |sum: u8, b| sum.wrapping_add(*b));
        self.last = Some((now, all));
        all
    }
}

impl Act for Damp {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn seat(&mut self, place: u32) {
        self.noise = Noise::new(22 + 2 * u64::from(place));
    }

    fn power(&mut self, now: f64, is_on: bool, out: &mut Vec<Change>) {
        (self.has_power, self.begun, self.last) = (is_on, now, None);
        self.plan.clear();
        (self.due, self.fell) = (f64::INFINITY, f64::INFINITY);
        out.push(Change { pin: LINE, to: Drive::Off, after: 0.0 });
    }

    fn edge(&mut self, now: f64, _pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        if !self.has_power || self.due < f64::INFINITY {
            return;
        }
        if !is_high {
            self.fell = now;
            return;
        }
        // It has to be asked for long enough.
        let least = if self.is_plain { 0.015 } else { 8e-4 };
        if now - self.fell < least || now - self.begun < 1.0 {
            return;
        }
        let all = self.measure(now);
        self.plan.extend([(Drive::Low, 8e-5), (Drive::Off, 8e-5)]);
        for bit in all.iter().flat_map(|b| (0..8).rev().map(move |k| b >> k & 1 != 0)) {
            self.plan.extend([(Drive::Low, 5e-5), (Drive::Off, if bit { 7e-5 } else { 2.6e-5 })]);
        }
        self.plan.extend([(Drive::Low, 5e-5), (Drive::Off, 1e-5)]);
        self.due = now + 3e-5;
    }

    fn due(&self) -> f64 {
        self.due
    }

    fn wake(&mut self, now: f64, out: &mut Vec<Change>) {
        self.due = f64::INFINITY;
        if let Some((to, long)) = self.plan.pop_front() {
            out.push(Change { pin: LINE, to, after: 0.0 });
            self.due = now + long;
        }
    }

    fn feels(&self) -> Vec<Feel> {
        let (least, most) = if self.is_plain { (0.0, 50.0) } else { (-40.0, 80.0) };
        vec![warmth(self.world[0], least, most), damp(self.world[1])]
    }

    fn feel(&mut self, which: usize, value: f64) {
        self.world[which] = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slave::tests::Line;

    /// Pulls the wire for some time, and tells how it is so long after the start of that.
    fn slot(line: &mut Line, low: f64, looks: f64, long: f64) -> bool {
        line.pull(true);
        line.rests(low);
        line.pull(false);
        line.rests(looks - low);
        let is_high = line.drive(LINE) != Drive::Low;
        line.rests(long - looks);
        is_high
    }

    fn reset(line: &mut Line) {
        line.pull(true);
        line.rests(5e-4);
        line.pull(false);
        line.rests(7e-5);
        assert_eq!(line.drive(LINE), Drive::Low, "nobody is there");
        line.rests(4e-4);
        assert_eq!(line.drive(LINE), Drive::Off);
    }

    fn write(line: &mut Line, byte: u8) {
        for k in 0..8 {
            let low = if byte >> k & 1 != 0 { 6e-6 } else { 6e-5 };
            slot(line, low, 6.1e-5, 7e-5);
        }
    }

    fn read(line: &mut Line) -> u8 {
        (0..8).fold(0, |byte, k| byte | u8::from(slot(line, 3e-6, 1.3e-5, 7e-5)) << k)
    }

    #[test]
    fn the_sum_is_that_of_the_application_note() {
        // Maxim's note 27 has this number as an example.
        assert_eq!(sum(&[0x02, 0x1C, 0xB8, 0x01, 0, 0, 0]), 0xA2);
    }

    #[test]
    fn a_ds18b20_measures() {
        let mut line = Line::new("DS18B20");
        let ask = |line: &mut Line| -> f64 {
            reset(line);
            [0xCC, 0xBE].into_iter().for_each(|b| write(line, b));
            let all: Vec<u8> = (0..9).map(|_| read(line)).collect();
            assert_eq!(sum(&all[..8]), all[8]);
            f64::from(i16::from_le_bytes([all[0], all[1]])) / 16.0
        };
        assert_eq!(ask(&mut line), 85.0, "nothing was measured yet");
        line.chip.feel(0, -10.125);
        reset(&mut line);
        [0xCC, 0x44].into_iter().for_each(|b| write(&mut line, b));
        assert!(!slot(&mut line, 3e-6, 1.3e-5, 7e-5), "it can't be done already");
        line.rests(0.75);
        assert!(slot(&mut line, 3e-6, 1.3e-5, 7e-5));
        let warm = ask(&mut line);
        assert!((warm + 10.125).abs() <= 0.13, "{warm}");
    }

    #[test]
    fn a_ds18b20_is_found_by_its_number() {
        let mut line = Line::new("DS18B20");
        reset(&mut line);
        write(&mut line, 0xF0);
        let mut found = [0u8; 8];
        for k in 0..64 {
            let bit = slot(&mut line, 3e-6, 1.3e-5, 7e-5);
            assert_eq!(slot(&mut line, 3e-6, 1.3e-5, 7e-5), !bit);
            slot(&mut line, if bit { 6e-6 } else { 6e-5 }, 6.1e-5, 7e-5);
            found[k / 8] |= u8::from(bit) << (k % 8);
        }
        assert_eq!((found[0], sum(&found[..7])), (0x28, found[7]));
        reset(&mut line);
        write(&mut line, 0x55);
        found.into_iter().for_each(|b| write(&mut line, b));
        write(&mut line, 0xBE);
        assert_eq!([read(&mut line), read(&mut line)], [0x50, 0x05]);
    }

    #[test]
    fn a_dht22_says_what_it_feels() {
        let mut line = Line::new("DHT22");
        line.chip.feel(0, -7.3);
        line.chip.feel(1, 61.0);
        line.pull(true);
        line.rests(1.1e-3);
        line.pull(false);
        // How long each high takes.
        let (mut highs, mut last, mut since) = (Vec::new(), Drive::Off, line.now);
        for _ in 0..6000 {
            line.rests(1e-6);
            let new = line.drive(LINE);
            if new != last {
                if new == Drive::Low {
                    highs.push(line.now - since);
                }
                (last, since) = (new, line.now);
            }
        }
        assert_eq!(highs.len(), 42);
        let bits = highs[2..].iter().map(|h| u8::from(*h > 5e-5));
        let bits: Vec<u8> = bits.collect();
        let bytes: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0, |b, k| b << 1 | k)).collect();
        assert_eq!(bytes[4], bytes[..4].iter().fold(0, |s: u8, b| s.wrapping_add(*b)));
        let damp = f64::from(u16::from_be_bytes([bytes[0], bytes[1]])) / 10.0;
        let warm = f64::from(u16::from_be_bytes([bytes[2] & 0x7F, bytes[3]])) / 10.0;
        assert!((damp - 61.0).abs() < 0.5 && (warm - 7.3).abs() < 0.25 && bytes[2] & 0x80 != 0);
    }
}
