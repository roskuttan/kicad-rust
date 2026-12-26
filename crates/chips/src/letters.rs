//! Displays of dark letters on a lit ground, with an HD44780 or one like it: alone, or on a small
//! board that speaks I²C and moves its pins (a PCF8574).

use crate::glow::Glow;
use crate::slave::{Slave, on};
use crate::{Act, Change, Drive, Edge, Model, PLAIN, Screen, Talks};

const NAMES: &[&str] = &[
    "HD44780", "ST7066", "KS0066", "SPLC780", "AIP31066", "LCD1602", "LCD-1602", "1602A", "WC1602", "RC1602",
    "HY1602", "LCD2004", "LCD-2004", "2004A", "WC2004", "RC2004", "LCD0802", "RC0802", "WC0802", "LCD1601",
    "RC1601", "LCD-016", "NHD-0216", "NHD-0420", "NHD-0208", "LCM1602", "QAPASS", "LCD16X2", "LCD20X4",
];

/// The model for I²C comes first, as only it can do without the pins of the other.
pub const MODELS: &[Model] = &[
    Model {
        names: NAMES,
        pins: &["SDA", "SCL"],
        numbers: &[(4, &[3, 4])],
        least: 2.5,
        lacks: "Japanese letters are shown as boxes",
        loads: true,
        make: |name| on(Pack { own: Glass::new(name), port: 0xFF, address: address(name) }),
        ..PLAIN
    },
    Model {
        names: NAMES,
        pins: &["RS", "E|EN|ENABLE", "RW|R/W|R/~{W}|WR", "D0|DB0", "D1|DB1", "D2|DB2", "D3|DB3", "D4|DB4", "D5|DB5",
            "D6|DB6", "D7|DB7", "VO|V0|VEE|CONTRAST|CONTR", "LED+|A|BLA|BL|BL+|LEDA|LED-A|ANODE|LED(+)|A/VEE|BKL+",
            "LED-|K|BLK|BL-|LEDK|LED-K|LED(-)|BKL-"],
        numbers: &[
            (14, &[4, 6, 5, 7, 8, 9, 10, 11, 12, 13, 14, 3, 0, 0]),
            (16, &[4, 6, 5, 7, 8, 9, 10, 11, 12, 13, 14, 3, 15, 16]),
        ],
        listens: &[0, 1, 2, 11, 12, 13],
        least: 2.7,
        lacks: "Japanese letters are shown as boxes",
        ohms: 300.0,
        make: |name| Box::new(Bare::new(name)),
        ..PLAIN
    },
];

/// The letters from the space on, by columns from the left, with the upper row in the lowest bit.
const LETTERS: [[u8; 5]; 96] = [
    [0, 0, 0, 0, 0],
    [0, 0, 0x4F, 0, 0],
    [0, 7, 0, 7, 0],
    [0x14, 0x7F, 0x14, 0x7F, 0x14],
    [0x24, 0x2A, 0x7F, 0x2A, 0x12],
    [0x23, 0x13, 8, 0x64, 0x62],
    [0x36, 0x49, 0x55, 0x22, 0x50],
    [0, 5, 3, 0, 0],
    [0, 0x1C, 0x22, 0x41, 0],
    [0, 0x41, 0x22, 0x1C, 0],
    [0x14, 8, 0x3E, 8, 0x14],
    [8, 8, 0x3E, 8, 8],
    [0, 0x50, 0x30, 0, 0],
    [8, 8, 8, 8, 8],
    [0, 0x60, 0x60, 0, 0],
    [0x20, 0x10, 8, 4, 2],
    [0x3E, 0x51, 0x49, 0x45, 0x3E],
    [0, 0x42, 0x7F, 0x40, 0],
    [0x42, 0x61, 0x51, 0x49, 0x46],
    [0x21, 0x41, 0x45, 0x4B, 0x31],
    [0x18, 0x14, 0x12, 0x7F, 0x10],
    [0x27, 0x45, 0x45, 0x45, 0x39],
    [0x3C, 0x4A, 0x49, 0x49, 0x30],
    [1, 0x71, 9, 5, 3],
    [0x36, 0x49, 0x49, 0x49, 0x36],
    [6, 0x49, 0x49, 0x29, 0x1E],
    [0, 0x36, 0x36, 0, 0],
    [0, 0x56, 0x36, 0, 0],
    [8, 0x14, 0x22, 0x41, 0],
    [0x14, 0x14, 0x14, 0x14, 0x14],
    [0, 0x41, 0x22, 0x14, 8],
    [2, 1, 0x51, 9, 6],
    [0x32, 0x49, 0x79, 0x41, 0x3E],
    [0x7E, 0x11, 0x11, 0x11, 0x7E],
    [0x7F, 0x49, 0x49, 0x49, 0x36],
    [0x3E, 0x41, 0x41, 0x41, 0x22],
    [0x7F, 0x41, 0x41, 0x22, 0x1C],
    [0x7F, 0x49, 0x49, 0x49, 0x41],
    [0x7F, 9, 9, 9, 1],
    [0x3E, 0x41, 0x49, 0x49, 0x7A],
    [0x7F, 8, 8, 8, 0x7F],
    [0, 0x41, 0x7F, 0x41, 0],
    [0x20, 0x40, 0x41, 0x3F, 1],
    [0x7F, 8, 0x14, 0x22, 0x41],
    [0x7F, 0x40, 0x40, 0x40, 0x40],
    [0x7F, 2, 0x0C, 2, 0x7F],
    [0x7F, 4, 8, 0x10, 0x7F],
    [0x3E, 0x41, 0x41, 0x41, 0x3E],
    [0x7F, 9, 9, 9, 6],
    [0x3E, 0x41, 0x51, 0x21, 0x5E],
    [0x7F, 9, 0x19, 0x29, 0x46],
    [0x46, 0x49, 0x49, 0x49, 0x31],
    [1, 1, 0x7F, 1, 1],
    [0x3F, 0x40, 0x40, 0x40, 0x3F],
    [0x1F, 0x20, 0x40, 0x20, 0x1F],
    [0x3F, 0x40, 0x38, 0x40, 0x3F],
    [0x63, 0x14, 8, 0x14, 0x63],
    [7, 8, 0x70, 8, 7],
    [0x61, 0x51, 0x49, 0x45, 0x43],
    [0, 0x7F, 0x41, 0x41, 0],
    // A yen.
    [0x15, 0x16, 0x7C, 0x16, 0x15],
    [0, 0x41, 0x41, 0x7F, 0],
    [4, 2, 1, 2, 4],
    [0x40, 0x40, 0x40, 0x40, 0x40],
    [0, 1, 2, 4, 0],
    [0x20, 0x54, 0x54, 0x54, 0x78],
    [0x7F, 0x48, 0x44, 0x44, 0x38],
    [0x38, 0x44, 0x44, 0x44, 0x20],
    [0x38, 0x44, 0x44, 0x48, 0x7F],
    [0x38, 0x54, 0x54, 0x54, 0x18],
    [8, 0x7E, 9, 1, 2],
    [0x0C, 0x52, 0x52, 0x52, 0x3E],
    [0x7F, 8, 4, 4, 0x78],
    [0, 0x44, 0x7D, 0x40, 0],
    [0x20, 0x40, 0x44, 0x3D, 0],
    [0x7F, 0x10, 0x28, 0x44, 0],
    [0, 0x41, 0x7F, 0x40, 0],
    [0x7C, 4, 0x18, 4, 0x78],
    [0x7C, 8, 4, 4, 0x78],
    [0x38, 0x44, 0x44, 0x44, 0x38],
    [0x7C, 0x14, 0x14, 0x14, 8],
    [8, 0x14, 0x14, 0x18, 0x7C],
    [0x7C, 8, 4, 4, 8],
    [0x48, 0x54, 0x54, 0x54, 0x20],
    [4, 0x3F, 0x44, 0x40, 0x20],
    [0x3C, 0x40, 0x40, 0x20, 0x7C],
    [0x1C, 0x20, 0x40, 0x20, 0x1C],
    [0x3C, 0x40, 0x30, 0x40, 0x3C],
    [0x44, 0x28, 0x10, 0x28, 0x44],
    [0x0C, 0x50, 0x50, 0x50, 0x3C],
    [0x44, 0x64, 0x54, 0x4C, 0x44],
    [0, 8, 0x36, 0x41, 0],
    [0, 0, 0x7F, 0, 0],
    [0, 0x41, 0x36, 8, 0],
    // Arrows to the right and to the left.
    [8, 8, 0x2A, 0x1C, 8],
    [8, 0x1C, 0x2A, 8, 8],
];

/// Those of the upper half that people use. Some reach into the eighth row.
const OTHERS: &[(u8, [u8; 5])] = &[
    (0xA0, [0; 5]),
    (0xA5, [0, 0x18, 0x18, 0, 0]),
    (0xDF, [7, 5, 7, 0, 0]),
    (0xE0, [0x38, 0x44, 0x48, 0x30, 0x4C]),
    (0xE1, [0x20, 0x55, 0x54, 0x55, 0x78]),
    (0xE2, [0xF8, 0x54, 0x54, 0x54, 0x28]),
    (0xE4, [0xFC, 0x20, 0x20, 0x10, 0x3C]),
    (0xE8, [0x10, 0x30, 0x40, 0x3F, 1]),
    (0xEF, [0x38, 0x45, 0x44, 0x45, 0x38]),
    (0xF3, [0x14, 0x14, 0x14, 0x14, 0x14]),
    (0xF4, [0x5C, 0x62, 2, 0x62, 0x5C]),
    (0xF5, [0x3C, 0x41, 0x40, 0x21, 0x7C]),
    (0xF6, [0x63, 0x55, 0x49, 0x41, 0x41]),
    (0xF7, [0x44, 0x3C, 4, 0x7C, 0x44]),
    (0xFD, [8, 8, 0x2A, 8, 8]),
    (0xFE, [0; 5]),
    (0xFF, [0xFF; 5]),
];

/// The chip and the glass.
#[derive(Clone, Debug)]
struct Glass {
    columns: usize,
    rows: usize,
    is_blue: bool,
    has_power: bool,
    ready: f64,
    cells: [u8; 80],
    own: [u8; 64],
    at: u8,
    /// The address is one among its own letters.
    is_own: bool,
    grows: bool,
    follows: bool,
    is_on: bool,
    has_line: bool,
    blinks: bool,
    moved: usize,
    is_wide: bool,
    has_two: bool,
    /// The upper half of a byte that came first.
    half: Option<u8>,
    /// How bright the lamp behind it is.
    glow: f64,
    /// What the liquid gets, in volts.
    volts: f64,
    lost: bool,
}

impl Glass {
    fn new(name: &str) -> Glass {
        let name = name.to_uppercase();
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        let (columns, rows) = match () {
            () if has(&["2004", "20X4", "0420"]) => (20, 4),
            () if has(&["0802", "8X2", "0208"]) => (8, 2),
            () if has(&["1604", "16X4", "0416"]) => (16, 4),
            () if has(&["1601", "16X1"]) => (16, 1),
            () => (16, 2),
        };
        Glass {
            columns,
            rows,
            is_blue: has(&["BLUE", "BLAU"]),
            has_power: false,
            ready: 0.0,
            cells: [0x20; 80],
            own: std::array::from_fn(|k| (k as u32).wrapping_mul(0x9E37_79B1).to_le_bytes()[2] & 31),
            at: 0,
            is_own: false,
            grows: true,
            follows: false,
            is_on: false,
            has_line: false,
            blinks: false,
            moved: 0,
            is_wide: true,
            has_two: false,
            half: None,
            glow: 0.0,
            volts: 0.0,
            lost: false,
        }
    }

    fn power(&mut self, now: f64, is_on: bool) {
        let (columns, rows, is_blue) = (self.columns, self.rows, self.is_blue);
        let (glow, volts) = (self.glow, self.volts);
        *self = Glass { columns, rows, is_blue, glow, volts, ..Glass::new("") };
        self.has_power = is_on;
        // It clears itself, which takes 10 ms at first.
        self.ready = now + 0.01;
    }

    /// Where an address is among the cells. Between its two lines there is a gap.
    fn cell(&self, at: u8) -> usize {
        let at = usize::from(at & 0x7F);
        let place = if self.has_two && at >= 0x40 { at - 0x40 + 40 } else { at };
        place.min(79)
    }

    fn step(&mut self) {
        let next = if self.grows { self.at.wrapping_add(1) } else { self.at.wrapping_sub(1) };
        self.at = match (self.is_own, self.has_two, next) {
            (true, ..) => next & 63,
            (_, true, 0x28) => 0x40,
            (_, true, 0x68) => 0,
            (_, true, 0x3F) => 0x27,
            (_, true, 0xFF) => 0x67,
            (_, false, 0x50) => 0,
            (_, false, 0xFF) => 0x4F,
            _ => next,
        };
    }

    /// Takes what is at its pins when E falls. With four wires, two of them are a byte.
    fn latch(&mut self, now: f64, is_text: bool, pins: u8) {
        if !self.has_power {
            return;
        }
        let byte = if self.is_wide {
            pins
        } else if let Some(high) = self.half.take() {
            high | pins >> 4
        } else {
            self.half = Some(pins & 0xF0);
            return;
        };
        if now < self.ready {
            // What comes too soon is lost, and is a common mistake.
            self.lost = true;
            return;
        }
        self.ready = now + 3.7e-5;
        if is_text {
            match self.is_own {
                true => self.own[usize::from(self.at & 63)] = byte & 31,
                false => self.cells[self.cell(self.at)] = byte,
            }
            self.step();
            if self.follows && !self.is_own {
                self.shift(self.grows);
            }
            self.ready += 4e-6;
            return;
        }
        match byte {
            0x80.. => (self.at, self.is_own) = (byte & 0x7F, false),
            0x40.. => (self.at, self.is_own) = (byte & 63, true),
            0x20.. => {
                (self.is_wide, self.has_two) = (byte & 16 != 0, byte & 8 != 0);
                self.half = None;
            }
            0x10.. if byte & 8 != 0 => self.shift(byte & 4 == 0),
            0x10.. => {
                let was = std::mem::replace(&mut self.grows, byte & 4 != 0);
                self.step();
                self.grows = was;
            }
            0x08.. => {
                (self.is_on, self.has_line, self.blinks) =
                    (byte & 4 != 0, byte & 2 != 0, byte & 1 != 0);
            }
            0x04.. => (self.grows, self.follows) = (byte & 2 != 0, byte & 1 != 0),
            0x01.. => {
                if byte == 1 {
                    (self.cells, self.grows) = ([0x20; 80], true);
                }
                (self.at, self.is_own, self.moved) = (0, false, 0);
                self.ready = now + 1.52e-3;
            }
            0 => {}
        }
    }

    /// Moves all to the left or to the right.
    fn shift(&mut self, is_left: bool) {
        let round = if self.has_two { 40 } else { 80 };
        self.moved = (self.moved + if is_left { 1 } else { round - 1 }) % round;
    }

    /// What it answers: whether it is busy and where it is, or what is there.
    fn gives(&mut self, now: f64, is_text: bool) -> u8 {
        if !is_text {
            return u8::from(now < self.ready) << 7 | self.at & 0x7F;
        }
        match self.is_own {
            true => self.own[usize::from(self.at & 63)],
            false => self.cells[self.cell(self.at)],
        }
    }

    /// Whether a dot of a letter is dark. Rows of its own letters come from its memory.
    fn dot(&self, code: u8, x: usize, y: usize) -> bool {
        let columns = match code {
            0..16 => return self.own[usize::from(code & 7) * 8 + y] >> (4 - x) & 1 != 0,
            0x20..0x80 => LETTERS[usize::from(code) - 0x20],
            _ => match OTHERS.iter().find(|o| o.0 == code) {
                Some(own) => own.1,
                None if code >= 0xA0 => [0x7F, 0x41, 0x41, 0x41, 0x7F],
                None => [0; 5],
            },
        };
        columns[x] >> y & 1 != 0
    }

    fn screen(&self, now: f64) -> Screen {
        let (width, height) = (self.columns * 6 + 5, self.rows * 9 + 5);
        // How dark dots get that are on and off. Liquid of this kind turns within a small range, and
        // with more lines each gets its voltage for less of the time.
        let dark = |volts: f64| 1.0 / (1.0 + (-(volts - 5.04) / 0.22).exp());
        let share = if self.has_two { 1.29 } else { 1.5 };
        let [on, off] = match self.has_power {
            true => [dark(share * self.volts), dark(self.volts)],
            false => [0.0; 2],
        };
        // Without its lamp, and what that adds.
        let (back, ink) = match self.is_blue {
            false => ([[92.0, 104.0, 62.0], [168.0, 206.0, 48.0]], [[24.0, 32.0, 18.0], [28.0, 40.0, 16.0]]),
            true => ([[14.0, 20.0, 52.0], [24.0, 50.0, 220.0]], [[34.0, 42.0, 74.0], [225.0, 238.0, 255.0]]),
        };
        let [back, ink] = [back, ink].map(|[dark, lit]: [[f64; 3]; 2]| {
            std::array::from_fn::<f64, 3, _>(|k| dark[k] + (lit[k] - dark[k]) * self.glow)
        });
        let shade = |part: f64| -> [u8; 3] {
            std::array::from_fn(|k| (back[k] + (ink[k] - back[k]) * part) as u8)
        };
        let (on, off) = (shade(on), shade(off));
        let mut dots = vec![shade(0.0); width * height];
        let round = if self.has_two { 40 } else { 80 };
        let is_up = (now / 0.4) as u64 % 2 == 0;
        for row in 0..self.rows {
            // The third line goes on where the first one ends.
            let line = row % 2;
            // Without the second line, its dots get nothing.
            if line == 1 && !self.has_two {
                continue;
            }
            for column in 0..self.columns {
                let place = (row / 2 * self.columns + column + self.moved) % round;
                let code = self.cells[(line * 40 + place).min(79)];
                let is_here = !self.is_own && self.cell(self.at) == line * 40 + place;
                for (x, y) in (0..40).map(|n| (n % 5, n / 5)) {
                    let has_dot = self.dot(code, x, y)
                        || is_here && self.has_line && y == 7
                        || is_here && self.blinks && is_up;
                    let to = (3 + row * 9 + y) * width + 3 + column * 6 + x;
                    dots[to] = if self.is_on && has_dot { on } else { off };
                }
            }
        }
        Screen { width, height, top: Edge::Top, dots }
    }

    fn warns(&self) -> Option<&'static str> {
        if self.lost {
            return Some("gets letters or commands while it is still busy with the last one, and loses them");
        }
        // About as far as the letters can be told from the ground.
        match self.volts {
            _ if !self.has_power || !self.is_on => None,
            ..3.7 => Some("shows nothing, as the voltage at its pin for the contrast is too high"),
            4.95.. => Some("shows dark boxes, as the voltage at its pin for the contrast is too low"),
            _ => None,
        }
    }
}

// The bare one.

const DATA: usize = 3;
const GLASS: usize = 11;
const LAMP: usize = 12;
const LAMP_LOW: usize = 13;

#[derive(Clone, Debug)]
struct Bare {
    glass: Glass,
    is_text: bool,
    clock: bool,
    reads: bool,
    pins: u8,
    lamp: Glow,
    due: f64,
}

impl Bare {
    fn new(name: &str) -> Bare {
        Bare {
            glass: Glass::new(name),
            is_text: false,
            clock: false,
            reads: false,
            // The pins have weak resistors to the supply.
            pins: 0xFF,
            lamp: Glow::default(),
            due: f64::INFINITY,
        }
    }

    fn let_go(&self, out: &mut Vec<Change>) {
        out.extend((0..8).map(|k| Change { pin: DATA + k, to: Drive::Off, after: 2e-8 }));
    }
}

impl Act for Bare {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn power(&mut self, now: f64, is_on: bool, out: &mut Vec<Change>) {
        self.glass.power(now, is_on);
        self.due = if is_on { now } else { f64::INFINITY };
        self.let_go(out);
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        match pin {
            0 => self.is_text = is_high,
            1 if self.clock != is_high => {
                self.clock = is_high;
                match (self.reads, is_high) {
                    (false, true) => {}
                    (false, false) => self.glass.latch(now, self.is_text, self.pins),
                    (true, true) => {
                        let byte = self.glass.gives(now, self.is_text);
                        let byte = if self.glass.half.is_some() { byte << 4 } else { byte };
                        out.extend((0..8).map(|k| Change {
                            pin: DATA + k,
                            to: Drive::of(byte >> k & 1 != 0),
                            after: 1e-7,
                        }));
                    }
                    (true, false) => {
                        self.let_go(out);
                        if !self.glass.is_wide && self.glass.half.take().is_none() {
                            self.glass.half = Some(0);
                        } else if self.is_text {
                            self.glass.step();
                        }
                    }
                }
            }
            2 => self.reads = is_high,
            DATA..=10 => {
                let bit = 1 << (pin - DATA);
                self.pins = self.pins & !bit | if is_high { bit } else { 0 };
            }
            LAMP | LAMP_LOW => self.lamp.edge(now, pin - LAMP, is_high),
            _ => {}
        }
    }

    fn due(&self) -> f64 {
        self.due
    }

    fn asks(&self) -> bool {
        true
    }

    fn hears(&mut self, _now: f64, volts: &[f64]) {
        self.glass.volts = volts[volts.len() - 1] - volts[GLASS];
    }

    fn wake(&mut self, now: f64, _out: &mut Vec<Change>) {
        self.due = now + 0.05;
    }

    fn screen(&self, now: f64) -> Option<Screen> {
        let glass = Glass { glow: self.lamp.light(now), ..self.glass.clone() };
        Some(glass.screen(now))
    }

    fn warns(&self) -> Option<&'static str> {
        self.glass.warns()
    }
}

// The one with a small board.

/// 0x27 for a PCF8574 and 0x3F for a PCF8574A, with its three straps open.
fn address(name: &str) -> u8 {
    if name.to_uppercase().contains("3F") { 0x3F } else { 0x27 }
}

#[derive(Clone, Debug)]
struct Pack {
    own: Glass,
    port: u8,
    address: u8,
}

impl Talks for Pack {
    fn answers(&self, _now: f64, address: u8) -> bool {
        self.own.has_power && address == self.address
    }

    fn begins(&mut self, _now: f64, _address: u8, _reads: bool) {}

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        // RS, R/W, E, the lamp, and the four upper pins for data.
        let was = std::mem::replace(&mut self.port, byte);
        self.own.glow = f64::from(byte >> 3 & 1);
        if was & 4 != 0 && byte & 4 == 0 && was & 2 == 0 {
            self.own.latch(now, was & 1 != 0, was & 0xF0 | 0x0F);
        }
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        self.port
    }
}

impl Slave for Pack {
    fn power(&mut self, now: f64, is_on: bool) {
        self.own.power(now, is_on);
        // Its small knob is set well.
        (self.port, self.own.glow) = (0xFF, f64::from(u8::from(is_on)));
        self.own.volts = 4.4;
    }

    fn amps(&self, _now: f64) -> f64 {
        // The two chips, the knob for the contrast, and the lamp with its resistor.
        0.0012 + 0.02 * self.own.glow
    }

    fn screen(&self, now: f64) -> Option<Screen> {
        Some(self.own.screen(now))
    }

    fn warns(&self) -> Option<&'static str> {
        self.own.warns()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slave::tests::Line;

    /// The letters that a display shows, found by their dots.
    fn read(screen: &Screen) -> Vec<String> {
        let blank = Glass::new("");
        let (columns, rows) = ((screen.width - 5) / 6, (screen.height - 5) / 9);
        let is_dark = |x: usize, y: usize| screen.dots[y * screen.width + x][1] < 110;
        let letter = |row: usize, column: usize| {
            let same = |code: &u8| {
                (0..35).all(|n| {
                    let (x, y) = (n % 5, n / 5);
                    blank.dot(*code, x, y) == is_dark(3 + column * 6 + x, 3 + row * 9 + y)
                })
            };
            (0x20..0x80).find(same).map_or('?', char::from)
        };
        (0..rows).map(|r| (0..columns).map(|c| letter(r, c)).collect()).collect()
    }

    #[test]
    fn eight_wires() {
        let mut line = Line::new("LCD1602");
        assert_eq!(line.chip.addresses(), [0x27], "that for I²C comes first");
        let mut chip = Bare::new("LCD2004");
        let mut out = Vec::new();
        chip.power(0.0, true, &mut out);
        chip.edge(0.0, LAMP, true, &mut out);
        let mut now = 0.05;
        let mut volts = [0.0; 15];
        (volts[GLASS], volts[14]) = (0.6, 5.0);
        chip.hears(now, &volts);
        let mut send = |chip: &mut Bare, is_text: bool, byte: u8| {
            now += 2e-3;
            chip.edge(now, 0, is_text, &mut out);
            (0..8).for_each(|k| chip.edge(now, DATA + k, byte >> k & 1 != 0, &mut out));
            chip.edge(now, 1, true, &mut out);
            chip.edge(now + 1e-6, 1, false, &mut out);
        };
        for command in [0x38, 0x0C, 0x06, 0x01] {
            send(&mut chip, false, command);
        }
        b"Hello, board 42".iter().for_each(|b| send(&mut chip, true, *b));
        send(&mut chip, false, 0x80 | 0x54);
        b"fourth".iter().for_each(|b| send(&mut chip, true, *b));
        let shown = read(&chip.screen(1.0).unwrap());
        assert_eq!(shown[0].trim_end(), "Hello, board 42");
        assert_eq!((shown[1].trim_end(), shown[3].trim_end()), ("", "fourth"));
        // At 3.3 V there is too little for the liquid, and all looks empty.
        volts[14] = 3.3;
        chip.hears(1.0, &volts);
        assert_eq!(read(&chip.screen(1.0).unwrap())[0].trim_end(), "");
        assert_eq!(line.write(0x27, &[8]), 2);
    }

    #[test]
    fn four_wires_behind_a_small_board() {
        let mut line = Line::new("LCD1602 I2C");
        let half = |line: &mut Line, bits: u8| {
            line.write(0x27, &[bits | 0x0C, bits | 8]);
        };
        let send = |line: &mut Line, is_text: u8, byte: u8| {
            half(line, byte & 0xF0 | is_text);
            half(line, byte << 4 | is_text);
        };
        for (bits, pause) in [(0x30, 5e-3), (0x30, 2e-4), (0x30, 2e-4), (0x20, 2e-4)] {
            half(&mut line, bits);
            line.rests(pause);
        }
        for command in [0x28, 0x0C, 0x01, 0x06] {
            send(&mut line, 0, command);
            line.rests(2e-3);
        }
        b"25.5\xDFC".iter().for_each(|b| send(&mut line, 1, *b));
        send(&mut line, 0, 0xC0);
        b"gjpqy{|}".iter().for_each(|b| send(&mut line, 1, *b));
        let shown = read(&line.chip.screen(line.now).unwrap());
        assert_eq!((shown[0].trim_end(), shown[1].trim_end()), ("25.5?C", "gjpqy{|}"));
        assert_eq!(line.chip.warns(), None);
    }
}
