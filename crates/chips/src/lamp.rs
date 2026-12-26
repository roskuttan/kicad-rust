//! Lamps with a chip of their own: the WS2812 and its like, one after the other on a wire, and the
//! MAX7219, which lights eight times eight dots.

use crate::{Act, Change, Drive, Edge, Model, PLAIN, Screen};
use std::collections::VecDeque;

pub const MODELS: &[Model] = &[
    Model {
        names: &["WS2812", "WS2813", "WS2811", "SK6812", "SK6805", "NEOPIXEL", "XL-5050RGB", "XL-2020RGB",
            "XL-3528RGB", "APA106", "PL9823"],
        pins: &["DIN|DI|IN|DATA|DATAIN", "DOUT|DO|OUT|DATAOUT"],
        listens: &[0],
        least: 3.3,
        needs: 1,
        loads: true,
        make: |name| Box::new(Pixel::new(name)),
        ..PLAIN
    },
    Model {
        names: &["MAX7219", "MAX7221"],
        pins: &["DIN|DI", "CLK|SCK", "LOAD|CS|LOAD/CS|~{CS}|LOAD/~{CS}", "DOUT|DO"],
        numbers: &[(5, &[3, 5, 4, 0]), (24, &[1, 13, 12, 24])],
        listens: &[0, 1, 2],
        least: 4.0,
        needs: 3,
        loads: true,
        lacks: "what it lights is shown as eight times eight dots, and not at the lamps themselves",
        make: |name| Box::new(Dots::new(name)),
        ..PLAIN
    },
];

// WS2812.

/// Shorter highs are a 0, longer ones a 1. In between by the data sheet: 0.4 and 0.8 µs.
const MIDDLE: f64 = 6e-7;
/// How much later it passes on what isn't for it.
const LATE: f64 = 1.5e-7;
/// The most that a colour takes, in amperes.
const COLOUR: f64 = 0.012;
/// What its chip takes while all is dark.
const DARK: f64 = 0.0007;

#[derive(Clone, Debug)]
struct Pixel {
    has_power: bool,
    /// How many bits are for it: 32 with a white lamp of its own.
    size: u32,
    /// The order of the colours is red, green, blue, and not green, red, blue.
    is_plain: bool,
    /// A low this long ends a picture.
    pause: f64,
    rose: f64,
    count: u32,
    bits: u32,
    shown: [u8; 4],
    due: f64,
}

impl Pixel {
    fn new(name: &str) -> Pixel {
        let name = name.to_uppercase();
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        Pixel {
            has_power: false,
            size: if has(&["RGBW", "RGBNW", "RGBWW"]) { 32 } else { 24 },
            is_plain: has(&["WS2811", "PL9823", "APA106"]),
            pause: if has(&["SK68", "WS2811", "PL9823", "APA106"]) { 5e-5 } else { 2.8e-4 },
            rose: 0.0,
            count: 0,
            bits: 0,
            shown: [0; 4],
            due: f64::INFINITY,
        }
    }
}

impl Act for Pixel {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn power(&mut self, _now: f64, is_on: bool, out: &mut Vec<Change>) {
        (self.has_power, self.count, self.shown) = (is_on, 0, [0; 4]);
        self.due = f64::INFINITY;
        out.push(Change { pin: 1, to: if is_on { Drive::Low } else { Drive::Off }, after: 0.0 });
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        if pin != 0 || !self.has_power {
            return;
        }
        if self.count >= self.size {
            out.push(Change { pin: 1, to: Drive::of(is_high), after: LATE });
        }
        if is_high {
            (self.rose, self.due) = (now, f64::INFINITY);
            return;
        }
        if self.count < self.size {
            self.bits = self.bits << 1 | u32::from(now - self.rose > MIDDLE);
            self.count += 1;
        }
        self.due = now + self.pause;
    }

    fn due(&self) -> f64 {
        self.due
    }

    fn wake(&mut self, _now: f64, _out: &mut Vec<Change>) {
        self.due = f64::INFINITY;
        // What was cut off counts for nothing.
        if self.count == self.size {
            let [a, b, c, d] = (self.bits << (32 - self.size)).to_be_bytes();
            self.shown = if self.is_plain { [a, b, c, d] } else { [b, a, c, d] };
        }
        self.count = 0;
    }

    fn amps(&self, _now: f64) -> f64 {
        DARK + self.shown.iter().map(|c| f64::from(*c)).sum::<f64>() / 255.0 * COLOUR
    }

    fn light(&self) -> Option<[u8; 3]> {
        let [r, g, b, white] = self.shown;
        Some([r, g, b].map(|c| c.saturating_add(white)))
    }
}

// MAX7219.

/// How long after the clock falls its output changes, in seconds.
const SHIFTS: f64 = 2.5e-8;

#[derive(Clone, Copy, Debug)]
struct Eight {
    digits: [u8; 8],
    decodes: u8,
    bright: u8,
    most: u8,
    is_on: bool,
    is_test: bool,
}

/// One chip or several in a row, as on boards with four pieces of eight times eight.
#[derive(Clone, Debug)]
struct Dots {
    /// The first one gets the data.
    chips: Vec<Eight>,
    has_power: bool,
    clock: bool,
    data: bool,
    /// Bits on their way, the newest at the back.
    bits: VecDeque<bool>,
}

/// The segments of the letters of its code B, the point left out: DP A B C D E F G.
const CODE: [u8; 16] = [
    0x7E, 0x30, 0x6D, 0x79, 0x33, 0x5B, 0x5F, 0x70, 0x7F, 0x7B, 0x01, 0x4F, 0x37, 0x0E, 0x67, 0,
];

impl Eight {
    const START: Eight =
        Eight { digits: [0; 8], decodes: 0, bright: 0, most: 0, is_on: false, is_test: false };

    fn hear(&mut self, word: u16) {
        let value = word as u8;
        match word >> 8 & 15 {
            k @ 1..=8 => self.digits[usize::from(k) - 1] = value,
            9 => self.decodes = value,
            10 => self.bright = value & 15,
            11 => self.most = value & 7,
            12 => self.is_on = value & 1 != 0,
            15 => self.is_test = value & 1 != 0,
            _ => {}
        }
    }

    /// The segments that are lit of a digit.
    fn row(&self, k: usize) -> u8 {
        if self.is_test {
            return 0xFF;
        }
        if !self.is_on || k > usize::from(self.most) {
            return 0;
        }
        let own = self.digits[k];
        if self.decodes >> k & 1 != 0 { CODE[usize::from(own & 15)] | own & 0x80 } else { own }
    }

    /// The part of the time for which a segment is lit.
    fn part(&self) -> f64 {
        let own = if self.is_test { 31.0 } else { 2.0 * f64::from(self.bright) + 1.0 };
        own / 32.0
    }
}

impl Dots {
    fn new(name: &str) -> Dots {
        let name = name.to_uppercase();
        let is_long = ["4IN1", "4-IN-1", "4 IN 1", "32X8", "8X32", "FC-16"].iter().any(|n| name.contains(n));
        Dots {
            chips: vec![Eight::START; if is_long { 4 } else { 1 }],
            has_power: false,
            clock: false,
            data: false,
            bits: VecDeque::new(),
        }
    }
}

impl Act for Dots {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn power(&mut self, _now: f64, is_on: bool, out: &mut Vec<Change>) {
        self.has_power = is_on;
        self.chips.fill(Eight::START);
        self.bits = vec![false; 16 * self.chips.len()].into();
        out.push(Change { pin: 3, to: if is_on { Drive::Low } else { Drive::Off }, after: 0.0 });
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        match pin {
            0 => self.data = is_high,
            1 if self.clock != is_high => {
                self.clock = is_high;
                if !self.has_power {
                    return;
                }
                if is_high {
                    self.bits.pop_front();
                    self.bits.push_back(self.data);
                } else {
                    out.push(Change { pin: 3, to: Drive::of(self.bits[0]), after: SHIFTS });
                }
            }
            2 if is_high && self.has_power => {
                let count = self.chips.len();
                for (k, chip) in self.chips.iter_mut().enumerate() {
                    let from = (count - 1 - k) * 16;
                    let own = self.bits.range(from..from + 16);
                    chip.hear(own.fold(0, |word, bit| word << 1 | u16::from(*bit)));
                }
            }
            _ => {}
        }
    }

    fn amps(&self, _now: f64) -> f64 {
        // Each segment gets 40 mA for an eighth of the time.
        let of = |c: &Eight| {
            let lit: u32 = (0..8).map(|k| c.row(k).count_ones()).sum();
            let own = if c.is_on || c.is_test { 0.008 } else { 1.5e-4 };
            own + f64::from(lit) * 0.04 / 8.0 * c.part()
        };
        self.chips.iter().map(of).sum()
    }

    fn screen(&self, _now: f64) -> Option<Screen> {
        // The first chip is at the right.
        let width = 8 * self.chips.len();
        let mut dots = vec![[0; 3]; width * 8];
        for (i, chip) in self.chips.iter().rev().enumerate() {
            let light = 0.35 + 0.65 * chip.part().sqrt();
            for (at, dot) in (0..64).map(|n| (n / 8 * width + i * 8 + n % 8, n)) {
                if chip.row(dot / 8) >> (7 - dot % 8) & 1 != 0 {
                    dots[at] = [(255.0 * light) as u8, (45.0 * light) as u8, (30.0 * light) as u8];
                }
            }
        }
        Some(Screen { width, height: 8, top: Edge::Top, dots })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slave::tests::Line;

    #[test]
    fn a_pixel_takes_its_own_and_passes_on_the_rest() {
        let mut line = Line::new("WS2812B");
        let send = |line: &mut Line, byte: u8| {
            let before = line.now;
            let mut passed = 0;
            for k in (0..8).rev() {
                let high = if byte >> k & 1 != 0 { 8e-7 } else { 4e-7 };
                line.edge(0, true);
                passed += line.count(1, high);
                line.edge(0, false);
                passed += line.count(1, 1.25e-6 - high);
            }
            assert!(line.now > before);
            passed
        };
        for (byte, passed) in [(10, 0), (200, 0), (30, 0), (0xA5, 16)] {
            assert_eq!(send(&mut line, byte), passed);
        }
        assert_eq!(line.chip.light(), Some([0; 3]), "only after the pause");
        line.rests(3e-4);
        assert_eq!(line.chip.light(), Some([200, 10, 30]));
        assert!((line.chip.amps(0.0) - DARK - 240.0 / 255.0 * COLOUR).abs() < 1e-9);
    }

    #[test]
    fn eight_digits_with_and_without_the_code() {
        let mut line = Line::new("MAX7219");
        let mut send = |word: u16| {
            line.edge(2, false);
            for k in (0..16).rev() {
                line.edge(0, word >> k & 1 != 0);
                line.edge(1, true);
                line.edge(1, false);
            }
            line.edge(2, true);
            line.chip.screen(0.0).unwrap()
        };
        let lit = |s: &Screen, y: usize| (0..8).filter(|x| s.dots[y * 8 + x] != [0; 3]).count();
        assert_eq!(lit(&send(0x0103), 0), 0, "it sleeps at first");
        assert_eq!(lit(&send(0x0C01), 0), 2);
        assert_eq!(lit(&send(0x0901), 0), 5, "a 3 has five segments");
        send(0x04FF);
        assert_eq!(lit(&send(0x0B02), 3), 0);
        assert_eq!(lit(&send(0x0B07), 3), 8);
    }
}
