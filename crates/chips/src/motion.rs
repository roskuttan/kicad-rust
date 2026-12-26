//! Sensors of motion: MPU-6050 and MPU-6500.

use crate::noise::Noise;
use crate::slave::{Pointer, Registers, Slave, on};
use crate::{Change, Drive, Feel, Model, PLAIN, Talks};
use std::collections::VecDeque;

pub const MODELS: &[Model] = &[
    Model {
        names: &["MPU6050", "MPU-6050", "GY-521", "GY521", "MPU6052"],
        pins: &["SDA", "SCL", "AD0|ADO", "INT"],
        numbers: PLACES,
        listens: &[1, 2],
        least: 2.375,
        make: |_| on(Motion::new(false)),
        ..PLAIN
    },
    Model {
        names: &["MPU6500", "MPU-6500"],
        pins: &["SDA|SDI|SDA/SDI", "SCL|SCLK|SCL/SCLK", "AD0|SDO|AD0/SDO", "INT"],
        numbers: PLACES,
        listens: &[1, 2],
        least: 1.71,
        lacks: "only its I²C is simulated, not its SPI",
        make: |_| on(Motion::new(true)),
        ..PLAIN
    },
];

/// The bare chip, and the small board with its eight pins in a row.
const PLACES: &[(usize, &[u32])] =
    &[(24, &[24, 23, 9, 12]), (25, &[24, 23, 9, 12]), (8, &[4, 3, 7, 8])];

const STRAP: usize = 2;
const ALARM: usize = 3;

/// Its own small errors, as each piece has them: g and degrees per second. The data sheet allows
/// 0.05 to 0.08 g and 20 °/s. A program has to measure and take them off.
const OFF: [f64; 6] = [0.018, -0.012, 0.031, -1.6, 0.9, -0.4];

/// How fast its filter lets through a change, in hertz: acceleration and turning.
const BANDS: [[f64; 2]; 8] = [
    [260.0, 256.0],
    [184.0, 188.0],
    [94.0, 98.0],
    [44.0, 42.0],
    [21.0, 20.0],
    [10.0, 10.0],
    [5.0, 5.0],
    [260.0, 256.0],
];

#[derive(Clone, Debug)]
struct Motion {
    is_newer: bool,
    /// Tilt sideways and forwards in degrees, weight in g, turning in degrees per second, warmth.
    world: [f64; 7],
    noise: Noise,
    strap: bool,
    regs: [u8; 128],
    pointer: Pointer,
    /// When it answers for the first time.
    ready: f64,
    /// When it measures next.
    next: f64,
    fifo: VecDeque<u8>,
    /// While a talk goes on, what it reads stays the same.
    read: [u8; 14],
    is_low: Drive,
    /// When a short pulse at its pin ends.
    pulse: f64,
    misses: Option<&'static str>,
    used: bool,
}

impl Motion {
    fn new(is_newer: bool) -> Motion {
        Motion {
            is_newer,
            world: [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 25.0],
            noise: Noise::new(6050),
            strap: false,
            regs: [0; 128],
            pointer: Pointer::default(),
            ready: 0.0,
            next: f64::INFINITY,
            fifo: VecDeque::new(),
            read: [0; 14],
            is_low: Drive::Off,
            pulse: f64::NEG_INFINITY,
            misses: None,
            used: true,
        }
    }

    fn reset(&mut self) {
        self.regs = [0; 128];
        self.regs[0x6B] = if self.is_newer { 0x01 } else { 0x40 };
        self.regs[0x75] = if self.is_newer { 0x70 } else { 0x68 };
        self.fifo.clear();
        (self.next, self.pulse) = (f64::INFINITY, f64::NEG_INFINITY);
    }

    fn sleeps(&self) -> bool {
        self.regs[0x6B] & 0x40 != 0
    }

    /// Seconds between two measurements.
    fn pace(&self) -> f64 {
        if self.regs[0x6B] & 0x20 != 0 {
            // It sleeps between them, and says so in a register of its own.
            return 1.0 / [1.25, 5.0, 20.0, 40.0][usize::from(self.regs[0x6C] >> 6)];
        }
        let own = if matches!(self.regs[0x1A] & 7, 0 | 7) { 8000.0 } else { 1000.0 };
        f64::from(u16::from(self.regs[0x19]) + 1) / own
    }

    fn measure(&mut self) {
        let [side, front, weight, turns @ .., warm] = self.world;
        let ((a, b), (c, d)) = (side.to_radians().sin_cos(), front.to_radians().sin_cos());
        let push = [-c * weight, d * a * weight, d * b * weight];
        let band = BANDS[usize::from(self.regs[0x1A] & 7)];
        // From the noise per root of a hertz in the data sheets. A filter of the first order lets
        // through 1.57 times its band.
        let [rough, spins] = if self.is_newer { [300e-6, 0.01] } else { [400e-6, 0.005] };
        let sizes = [rough * (band[0] * 1.57).sqrt(), spins * (band[1] * 1.57).sqrt()];
        let fulls = [
            16384.0 / f64::from(1 << (self.regs[0x1C] >> 3 & 3)),
            131.072 / f64::from(1 << (self.regs[0x1B] >> 3 & 3)),
        ];
        let still = self.regs[0x6C];
        let mut words = [0_i16; 7];
        for k in 0..6 {
            let kind = k / 3;
            let real = if kind == 0 { push[k] } else { turns[k - 3] };
            let felt = real + OFF[k] + sizes[kind] * self.noise.next();
            // Each axis can be switched off.
            let is_off = still >> (5 - k) & 1 != 0;
            words[k + kind] = if is_off { 0 } else { (felt * fulls[kind]).round() as i16 };
        }
        let felt = warm + 0.05 * self.noise.next();
        let raw = if self.is_newer { (felt - 21.0) * 333.87 } else { (felt - 36.53) * 340.0 };
        words[3] = raw.round() as i16;
        for (k, word) in words.iter().enumerate() {
            self.regs[0x3B + 2 * k..][..2].copy_from_slice(&word.to_be_bytes());
        }
        if self.regs[0x6A] & 0x40 != 0 {
            let wanted = self.regs[0x23];
            let parts = [(3, 0..6), (7, 6..8), (6, 8..10), (5, 10..12), (4, 12..14)];
            for (_, bytes) in parts.into_iter().filter(|(bit, _)| wanted >> bit & 1 != 0) {
                self.fifo.extend(&self.regs[0x3B + bytes.start..0x3B + bytes.end]);
            }
            let most = if self.is_newer { 512 } else { 1024 };
            if self.fifo.len() > most {
                self.fifo.drain(..self.fifo.len() - most);
                self.regs[0x3A] |= 0x10;
            }
        }
        self.regs[0x3A] |= 1;
    }

    fn catch_up(&mut self, now: f64) {
        if now < self.next {
            return;
        }
        let pace = self.pace();
        let count = ((now - self.next) / pace + 1e-9).floor() + 1.0;
        // Nobody sees more than the last ones of them.
        let shown = if self.regs[0x6A] & 0x40 != 0 { count.min(600.0) } else { 1.0 };
        (0..shown as u32).for_each(|_| self.measure());
        self.next += count * pace;
    }

    fn show(&mut self, now: f64, out: &mut Vec<Change>) {
        let set = self.regs[0x37];
        let asks = self.regs[0x38] & self.regs[0x3A] & 0x51 != 0;
        // It stays until somebody looks, or for 50 µs.
        let is_on = if set & 0x20 != 0 { asks } else { now < self.pulse };
        let to = match (is_on != (set & 0x80 != 0), set & 0x40 != 0) {
            (true, true) => Drive::Off,
            (is_high, _) => Drive::of(is_high),
        };
        if self.is_low != to {
            self.is_low = to;
            out.push(Change { pin: ALARM, to, after: 0.0 });
        }
    }

    fn has_alarm(&self) -> bool {
        self.used && self.regs[0x38] & 0x11 != 0
    }
}

impl Registers for Motion {
    fn read(&mut self, _now: f64, at: u8) -> u8 {
        let own = usize::from(at & 127);
        match own {
            0x3A => std::mem::take(&mut self.regs[0x3A]),
            0x3B..=0x48 => {
                if self.regs[0x37] & 0x10 != 0 {
                    self.regs[0x3A] = 0;
                }
                self.read[own - 0x3B]
            }
            0x72 | 0x73 => (self.fifo.len() as u16).to_be_bytes()[own - 0x72],
            0x74 => self.fifo.pop_front().unwrap_or(0),
            _ => self.regs[own],
        }
    }

    fn write(&mut self, now: f64, at: u8, value: u8) {
        self.catch_up(now);
        let own = usize::from(at & 127);
        match own {
            0x6B => {
                if value & 0x80 != 0 {
                    return self.reset();
                }
                let slept = self.next.is_infinite();
                self.regs[own] = value;
                if self.sleeps() {
                    self.next = f64::INFINITY;
                } else if slept {
                    // Its parts that turn need 30 ms, and those for the acceleration less.
                    self.next = now + 0.03;
                }
            }
            0x6A => {
                self.regs[own] = value & 0xF0;
                if value & 4 != 0 {
                    self.fifo.clear();
                }
                if value & 0x80 != 0 {
                    self.misses = Some("the processor for motion (DMP) inside the chip");
                } else if value & 0x20 != 0 {
                    self.misses = Some("chips behind this one on its own bus");
                }
            }
            0x38 => {
                self.regs[own] = value;
                if value & 0xE0 != 0 {
                    self.misses = Some("its alarm at a motion");
                }
            }
            0x1B | 0x1C => {
                self.regs[own] = value;
                if value & 0xE0 != 0 {
                    self.misses = Some("its test of itself");
                }
            }
            0x3A..=0x48 | 0x72 | 0x73 | 0x75 => {}
            0x74 => self.fifo.push_back(value),
            0x19 | 0x1A => {
                self.regs[own] = value;
                if self.next.is_finite() {
                    self.next = self.next.min(now + self.pace());
                }
            }
            _ => self.regs[own] = value,
        }
    }

    fn after(&self, at: u8) -> u8 {
        if at == 0x74 { at } else { at.wrapping_add(1) }
    }
}

impl Talks for Motion {
    fn answers(&self, now: f64, address: u8) -> bool {
        address == 0x68 | u8::from(self.strap) && now >= self.ready
    }

    fn begins(&mut self, now: f64, _address: u8, reads: bool) {
        self.catch_up(now);
        self.read.copy_from_slice(&self.regs[0x3B..0x49]);
        self.pointer.begins(reads);
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        let mut pointer = self.pointer;
        pointer.takes(now, byte, self);
        self.pointer = pointer;
        true
    }

    fn gives(&mut self, now: f64) -> u8 {
        let mut pointer = self.pointer;
        let byte = pointer.gives(now, self);
        self.pointer = pointer;
        byte
    }
}

impl Slave for Motion {
    fn power(&mut self, now: f64, is_on: bool) {
        self.reset();
        self.ready = now + 0.02;
        if is_on && !self.sleeps() {
            self.next = now + 0.05;
        }
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        if pin == STRAP {
            self.strap = is_high;
        }
    }

    fn wires(&mut self, used: &[bool]) {
        self.used = used[ALARM];
    }

    fn shows(&mut self, now: f64, out: &mut Vec<Change>) {
        self.show(now, out);
    }

    fn due(&self) -> f64 {
        let next = if self.has_alarm() { self.next } else { f64::INFINITY };
        let is_short = self.pulse.is_finite();
        if is_short { next.min(self.pulse) } else { next }
    }

    fn wake(&mut self, now: f64, out: &mut Vec<Change>) {
        if now >= self.next {
            self.catch_up(now);
            self.pulse = now + 50e-6;
        }
        if now >= self.pulse {
            self.pulse = f64::NEG_INFINITY;
        }
        self.show(now, out);
    }

    fn feels(&self) -> Vec<Feel> {
        let feel = |name, unit, most: f64, value| Feel { name, unit, least: -most, most, value };
        let [side, front, weight, x, y, z, warm] = self.world;
        vec![
            feel("Tilt sideways", "°", 180.0, side),
            feel("Tilt forwards", "°", 90.0, front),
            Feel { name: "Weight", unit: "g", least: 0.0, most: 8.0, value: weight },
            feel("Turning, x", "°/s", 2000.0, x),
            feel("Turning, y", "°/s", 2000.0, y),
            feel("Turning, z", "°/s", 2000.0, z),
            Feel { name: "Temperature", unit: "°C", least: -40.0, most: 85.0, value: warm },
        ]
    }

    fn feel(&mut self, which: usize, value: f64) {
        self.world[which] = value;
    }

    fn misses(&self) -> Option<&'static str> {
        self.misses
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slave::tests::Line;

    fn words(line: &mut Line) -> Vec<f64> {
        let bytes = line.read(0x68, &[0x3B], 14);
        bytes.chunks(2).map(|b| f64::from(i16::from_be_bytes([b[0], b[1]]))).collect()
    }

    #[test]
    fn feels_tilt_and_turns() {
        let mut line = Line::new("MPU-6050");
        assert_eq!(line.read(0x68, &[0x75], 1), [0x68]);
        assert_eq!(words(&mut line), [0.0; 7], "it sleeps at first");
        // Awake, 4 g, 500 °/s, 21 Hz.
        for pair in [[0x6B, 0], [0x1C, 8], [0x1B, 8], [0x1A, 4]] {
            assert_eq!(line.write(0x68, &pair), 3);
        }
        line.chip.feel(0, 30.0);
        line.chip.feel(5, 90.0);
        line.rests(0.1);
        let words = words(&mut line);
        let near = |a: f64, b: f64, by: f64| assert!((a - b).abs() < by, "{a} {b} {words:?}");
        near(words[1] / 8192.0, 0.5 + OFF[1], 0.012);
        near(words[2] / 8192.0, 0.866 + OFF[2], 0.012);
        near(words[3] / 340.0 + 36.53, 25.0, 0.3);
        near(words[6] / 65.536, 90.0 + OFF[5], 0.15);
    }

    #[test]
    fn tells_each_new_measurement() {
        let mut line = Line::new("MPU6050");
        // 1000 a second through 10, pulses.
        for pair in [[0x6B, 0], [0x1A, 1], [0x19, 9], [0x38, 1]] {
            line.write(0x68, &pair);
        }
        line.rests(0.1);
        let changes = line.count(ALARM, 0.1);
        assert!((19..=21).contains(&changes), "{changes}");
        // All six directions into its queue.
        line.write(0x68, &[0x23, 0x78]);
        line.write(0x68, &[0x6A, 0x44]);
        line.rests(0.1);
        let count = line.read(0x68, &[0x72], 2);
        assert!(matches!(count[..], [0, 108..=132]), "{count:?}");
        assert_eq!(line.read(0x68, &[0x74], 12).len(), 12);
        assert_eq!(line.read(0x68, &[0x72], 2)[1] % 12, 0);
    }
}
