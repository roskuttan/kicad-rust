//! More pins for a processor: PCF8574, MCP23017, PCA9555 and their like.

use crate::slave::{Slave, on};
use crate::{Act, Bus, Change, Drive, Model, PLAIN, Swaps, Talks};

/// The straps for the address, the alarm, the reset, 16 pins and a second alarm.
const PINS: &[&str] = &[
    "SDA", "SCL|SCK", "A0|ADDR|AD0", "A1|AD1", "A2|AD2", "INT|INTA", "RESET|RST|NRST",
    "P0|P00|GP0|GPA0|IO0|IO0_0|IO00|P0_0", "P1|P01|GP1|GPA1|IO1|IO0_1|IO01|P0_1",
    "P2|P02|GP2|GPA2|IO2|IO0_2|IO02|P0_2", "P3|P03|GP3|GPA3|IO3|IO0_3|IO03|P0_3",
    "P4|P04|GP4|GPA4|IO4|IO0_4|IO04|P0_4", "P5|P05|GP5|GPA5|IO5|IO0_5|IO05|P0_5",
    "P6|P06|GP6|GPA6|IO6|IO0_6|IO06|P0_6", "P7|P07|GP7|GPA7|IO7|IO0_7|IO07|P0_7",
    "P10|GPB0|IO1_0|IO10|P1_0", "P11|GPB1|IO1_1|IO11|P1_1", "P12|GPB2|IO1_2|IO12|P1_2",
    "P13|GPB3|IO1_3|IO13|P1_3", "P14|GPB4|IO1_4|IO14|P1_4", "P15|GPB5|IO1_5|IO15|P1_5",
    "P16|GPB6|IO1_6|IO16|P1_6", "P17|GPB7|IO1_7|IO17|P1_7", "INTB",
];
/// The same with SPI, whose pins come first.
const SPI_PINS: &[&str] = &[
    "SI", "SCK", "SO", "CS", "A0", "A1", "A2", "INT|INTA", "RESET|RST|NRST", PINS[7], PINS[8], PINS[9],
    PINS[10], PINS[11], PINS[12], PINS[13], PINS[14], PINS[15], PINS[16], PINS[17], PINS[18], PINS[19],
    PINS[20], PINS[21], PINS[22], "INTB",
];
const STRAPS: &[usize] = &[1, 2, 3, 4, 6];
const PORTS: &[usize] = &[7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22];
const ALARM: usize = 5;
const RESET: usize = 6;
const FIRST: usize = 7;
const SECOND: usize = 23;

pub const MODELS: &[Model] = &[
    Model {
        names: &["PCF8574", "PCA8574", "PCF8575", "TCA8574"],
        pins: PINS,
        listens: STRAPS,
        weak: PORTS,
        numbers: &[
            (16, &[15, 14, 1, 2, 3, 13, 0, 4, 5, 6, 7, 9, 10, 11, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            (24, &[23, 22, 21, 2, 3, 1, 0, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 18, 19, 20, 0]),
        ],
        least: 2.3,
        ohms: 35.0,
        // It drives high only with about 100 µA.
        pull: 40_000.0,
        lacks: "the short strong push as a pin goes high is missing",
        make: |name| on(Expander::new(Kind::Half, name)),
        ..PLAIN
    },
    Model {
        names: &["PCA9554", "TCA9554", "PCA9534", "TCA9534", "PCA9538", "TCA9538", "PCA9555", "TCA9555", "PCA9535",
            "TCA9535", "PCA9539", "TCA9539", "XL9555", "CAT9555", "MAX7311"],
        pins: PINS,
        listens: STRAPS,
        weak: PORTS,
        numbers: &[
            (16, &[15, 14, 1, 2, 3, 13, 0, 4, 5, 6, 7, 9, 10, 11, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            (24, &[23, 22, 21, 2, 3, 1, 0, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 18, 19, 20, 0]),
        ],
        least: 1.65,
        ohms: 30.0,
        make: |name| on(Expander::new(Kind::Plain, name)),
        ..PLAIN
    },
    Model {
        names: &["TCA6408", "PCA6408", "PCAL6408", "TCA6416", "PCA6416", "PCAL6416", "TCAL6408", "TCAL6416"],
        pins: PINS,
        listens: STRAPS,
        weak: PORTS,
        numbers: &[
            (16, &[15, 14, 2, 0, 0, 13, 3, 4, 5, 6, 7, 9, 10, 11, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            (24, &[23, 22, 21, 0, 0, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 18, 19, 20, 0]),
        ],
        least: 1.65,
        ohms: 30.0,
        make: |name| on(Expander::new(Kind::Single, name)),
        ..PLAIN
    },
    Model {
        names: &["MCP23017", "MCP23018", "MCP23008", "MCP23009"],
        pins: PINS,
        listens: STRAPS,
        weak: PORTS,
        numbers: &[
            (28, &[13, 12, 15, 16, 17, 20, 18, 21, 22, 23, 24, 25, 26, 27, 28, 1, 2, 3, 4, 5, 6, 7, 8, 19]),
            (18, &[2, 1, 5, 4, 3, 8, 6, 10, 11, 12, 13, 14, 15, 16, 17, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        ],
        ohms: 50.0,
        make: |name| on(Mcp::new(name)),
        ..PLAIN
    },
    Model {
        names: &["MCP23S17", "MCP23S08"],
        pins: SPI_PINS,
        listens: &[0, 1, 3, 4, 5, 6, 8],
        weak: &[9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24],
        numbers: &[
            (28, &[13, 12, 14, 11, 15, 16, 17, 20, 18, 21, 22, 23, 24, 25, 26, 27, 28, 1, 2, 3, 4, 5, 6, 7, 8, 19]),
            (18, &[2, 1, 3, 7, 6, 5, 4, 8, 0, 10, 11, 12, 13, 14, 15, 16, 17, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        ],
        ohms: 50.0,
        make: |name| Box::new(OnBus { bus: Bus::default(), chip: Mcp::new(name) }),
        ..PLAIN
    },
];

/// What was last told to the pins.
#[derive(Clone, Debug)]
struct Shown([Drive; 24]);

impl Shown {
    fn set(&mut self, pin: usize, to: Drive, out: &mut Vec<Change>) {
        if self.0[pin] != to {
            self.0[pin] = to;
            // About what data sheets call the time to a valid output.
            out.push(Change { pin, to, after: 2e-7 });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// PCF8574: each pin is an input with a weak pull-up, or low.
    Half,
    /// PCA9555: each pin is told which it is.
    Plain,
    /// PCAL6408: the same with a single strap, and more to tell.
    Single,
}

#[derive(Clone, Debug)]
struct Expander {
    kind: Kind,
    /// 8 or 16 pins.
    count: u8,
    first: u8,
    /// Pull-ups that can't be switched off, and settings beyond the plain ones.
    has_pulls: bool,
    has_more: bool,
    straps: u8,
    is_on: bool,
    level: u16,
    /// As it was read last. A difference is an alarm.
    seen: u16,
    output: u16,
    flips: u16,
    is_input: u16,
    /// Of the newer ones: pulls on, up instead of down, and pins that give no alarm.
    pulls: u16,
    ups: u16,
    mute: u16,
    /// Strengths, inputs that are held and outputs that only pull down.
    others: [u8; 16],
    command: u8,
    told: u8,
    shown: Shown,
}

impl Expander {
    fn new(kind: Kind, name: &str) -> Expander {
        let name = name.to_uppercase();
        let has = |parts: &[&str]| parts.iter().any(|p| name.contains(p));
        let is_wide = has(&["8575", "9555", "9535", "9539", "6416", "7311"]);
        // The A behind the number moves the address of the small ones.
        let first = match kind {
            _ if has(&["8574A", "9554A", "9534A"]) => 0x38,
            _ if has(&["9538"]) => 0x70,
            _ if has(&["9539"]) => 0x74,
            _ => 0x20,
        };
        let mut new = Expander {
            kind,
            count: if is_wide { 16 } else { 8 },
            first,
            has_pulls: has(&["9554", "9555"]),
            has_more: has(&["CAL64"]),
            straps: 0,
            is_on: false,
            level: 0,
            seen: 0,
            output: 0,
            flips: 0,
            is_input: 0,
            pulls: 0,
            ups: 0,
            mute: 0,
            others: [0; 16],
            command: 0,
            told: 0,
            shown: Shown([Drive::Off; 24]),
        };
        new.reset();
        new
    }

    fn reset(&mut self) {
        (self.output, self.is_input, self.flips) = (0xFFFF, 0xFFFF, 0);
        (self.pulls, self.ups, self.mute) = (0, 0xFFFF, 0xFFFF);
        self.others = [0; 16];
        (self.command, self.seen) = (0, self.level);
    }

    /// The setting that a command names, and which half of it.
    fn place(&mut self) -> Option<(&mut u16, u32)> {
        let is_wide = self.count == 16;
        let c = self.command;
        let (what, half) = match (c, is_wide) {
            (0x40.., _) if !self.has_more => return None,
            (0x40.., true) => ((c - 0x40) / 2 + 0x40, c & 1),
            (0x40.., false) => (c, 0),
            (_, true) => (c / 2, c & 1),
            _ => (c, 0),
        };
        let own = match what {
            1 => &mut self.output,
            2 => &mut self.flips,
            3 => &mut self.is_input,
            // In the wide one, the strengths take twice the room.
            0x43 if !is_wide => &mut self.pulls,
            0x44 if !is_wide => &mut self.ups,
            0x45 if !is_wide => &mut self.mute,
            0x43 => &mut self.pulls,
            0x44 => &mut self.ups,
            0x45 => &mut self.mute,
            _ => return None,
        };
        Some((own, u32::from(half) * 8))
    }

    fn look(&mut self) {
        self.seen = self.level;
    }
}

impl Talks for Expander {
    fn answers(&self, _now: f64, address: u8) -> bool {
        let bits = match self.kind {
            Kind::Single => 1,
            _ if self.first >= 0x70 => 3,
            _ => 7,
        };
        self.is_on && address == self.first | self.straps & bits
    }

    fn begins(&mut self, _now: f64, _address: u8, reads: bool) {
        self.told = u8::from(reads);
        if self.kind == Kind::Half {
            (self.command, self.told) = (0, 1);
        }
    }

    fn takes(&mut self, _now: f64, byte: u8) -> bool {
        if self.kind == Kind::Half {
            let shift = if self.count == 16 { u32::from(self.command & 1) * 8 } else { 0 };
            self.output = self.output & !(0xFF << shift) | u16::from(byte) << shift;
            self.command ^= 1;
            self.look();
            return true;
        }
        if self.told == 0 {
            (self.command, self.told) = (byte, 1);
            return true;
        }
        let own = usize::from(self.command & 15);
        match self.place() {
            Some((own, shift)) => *own = *own & !(0xFF << shift) | u16::from(byte) << shift,
            None => self.others[own] = byte,
        }
        self.next();
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        let is_wide = self.count == 16;
        let shift = if is_wide { u32::from(self.command & 1) * 8 } else { 0 };
        let last = if is_wide { 1 } else { 0 };
        if self.kind == Kind::Half || self.command <= last {
            let flips = if self.kind == Kind::Half { 0 } else { self.flips };
            let byte = ((self.level ^ flips) >> shift) as u8;
            // Only what was read counts as seen.
            let part = 0xFF << shift;
            self.seen = self.seen & !part | self.level & part;
            self.next();
            return byte;
        }
        let command = self.command;
        let byte = match self.place() {
            Some((own, shift)) => (*own >> shift) as u8,
            None if command == if is_wide { 0x4C } else { 0x46 } => {
                ((self.level ^ self.seen) & self.is_input & !self.mute) as u8
            }
            None => self.others[usize::from(command & 15)],
        };
        self.next();
        byte
    }
}

impl Expander {
    /// The wide ones go to and fro between the two halves, the small ones stay.
    fn next(&mut self) {
        if self.count == 16 {
            self.command ^= 1;
        }
    }
}

impl Slave for Expander {
    fn power(&mut self, _now: f64, is_on: bool) {
        self.is_on = is_on;
        self.reset();
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        let set = |bits: u16, k: usize| bits & !(1 << k) | u16::from(is_high) << k;
        match pin {
            2..=4 => self.straps = set(self.straps.into(), pin - 2) as u8,
            RESET if !is_high => self.reset(),
            FIRST..SECOND => self.level = set(self.level, pin - FIRST),
            _ => {}
        }
    }

    fn shows(&mut self, _now: f64, out: &mut Vec<Change>) {
        for k in 0..usize::from(self.count) {
            let has = |bits: u16| bits >> k & 1 != 0;
            let is_high = has(self.output);
            let to = match self.kind {
                _ if !self.is_on => Drive::Off,
                Kind::Half if is_high => Drive::Weak,
                Kind::Half => Drive::Low,
                _ if !has(self.is_input) => Drive::of(is_high),
                _ if self.has_pulls || has(self.pulls) && has(self.ups) => Drive::Weak,
                _ => Drive::Off,
            };
            self.shown.set(FIRST + k, to, out);
        }
        let own = if self.count == 16 { 0xFFFF } else { 0xFF };
        let mute = if self.has_more { self.mute } else { 0 };
        let inputs = if self.kind == Kind::Half { own } else { self.is_input & own & !mute };
        let asks = self.is_on && (self.level ^ self.seen) & inputs != 0;
        self.shown.set(ALARM, if asks { Drive::Low } else { Drive::Off }, out);
    }

    fn misses(&self) -> Option<&'static str> {
        let is_down = self.pulls & !self.ups & self.is_input != 0;
        is_down.then_some("pulls down at its pins")
    }
}

// MCP23017 and its like.

const INPUT: usize = 0;
const FLIPS: usize = 1;
const ASKS: usize = 2;
const EXPECTS: usize = 3;
const COMPARES: usize = 4;
const SET: usize = 5;
const PULLS: usize = 6;
const FLAGS: usize = 7;
const CAUGHT: usize = 8;
const PORT: usize = 9;
const OUTPUT: usize = 10;

#[derive(Clone, Debug)]
struct Mcp {
    /// One or two times 8 pins.
    halves: usize,
    straps: u8,
    is_on: bool,
    level: [u8; 2],
    before: [u8; 2],
    regs: [[u8; 11]; 2],
    at: u8,
    is_told: bool,
    shown: Shown,
    /// With SPI: whether this talk is for it, and whether it reads. None until the first byte.
    talk: Option<Option<bool>>,
}

impl Mcp {
    fn new(name: &str) -> Mcp {
        let is_small = name.contains("008") || name.contains("009") || name.to_uppercase().contains("S08");
        let mut new = Mcp {
            halves: if is_small { 1 } else { 2 },
            straps: 0,
            is_on: false,
            level: [0; 2],
            before: [0; 2],
            regs: [[0; 11]; 2],
            at: 0,
            is_told: false,
            shown: Shown([Drive::Off; 24]),
            talk: None,
        };
        new.reset();
        new
    }

    fn reset(&mut self) {
        self.regs = [[0; 11]; 2];
        self.regs.iter_mut().for_each(|half| half[INPUT] = 0xFF);
        (self.at, self.before) = (0, self.level);
    }

    fn set(&self) -> u8 {
        self.regs[0][SET]
    }

    /// Which half and which of its registers a number means.
    fn place(&self) -> Option<(usize, usize)> {
        let at = usize::from(self.at);
        let (half, own) = match () {
            () if self.halves == 1 => (0, at),
            () if self.set() & 0x80 != 0 => (at >> 4, at & 15),
            () => (at & 1, at >> 1),
        };
        (half < self.halves && own < 11).then_some((half, own))
    }

    fn next(&mut self) {
        let is_paired = self.halves == 2 && self.set() & 0x80 == 0;
        if self.set() & 0x20 == 0 {
            let count = if self.halves == 1 { 11 } else { 22 };
            let after = self.at + 1;
            self.at = if is_paired || self.halves == 1 {
                after % count
            } else {
                [after, 0x10, 0][usize::from(after == 0x0B) + 2 * usize::from(after == 0x1B)]
            };
        } else if is_paired {
            self.at ^= 1;
        }
    }

    fn write(&mut self, byte: u8) {
        if let Some((half, own)) = self.place() {
            match own {
                SET => self.regs.iter_mut().for_each(|r| r[SET] = byte & 0x7E | byte & 0x80),
                PORT => self.regs[half][OUTPUT] = byte,
                FLAGS | CAUGHT => {}
                _ => self.regs[half][own] = byte,
            }
        }
        self.next();
    }

    fn read(&mut self) -> u8 {
        let byte = self.place().map_or(0, |(half, own)| match own {
            PORT | CAUGHT => {
                let now = self.level[half] ^ self.regs[half][FLIPS];
                let byte = if own == PORT { now } else { self.regs[half][CAUGHT] };
                self.regs[half][FLAGS] = 0;
                self.before[half] = self.level[half];
                byte
            }
            _ => self.regs[half][own],
        });
        self.next();
        byte
    }

    fn edge(&mut self, pin: usize, is_high: bool) {
        match pin {
            2..=4 => {
                let bit = 1 << (pin - 2);
                self.straps = self.straps & !bit | if is_high { bit } else { 0 };
            }
            RESET if !is_high => self.reset(),
            FIRST..SECOND => {
                let (half, bit) = ((pin - FIRST) / 8, 1 << ((pin - FIRST) % 8));
                let own = &mut self.level[half];
                *own = *own & !bit | if is_high { bit } else { 0 };
            }
            _ => {}
        }
    }

    fn show(&mut self, out: &mut Vec<Change>) {
        for half in 0..self.halves {
            let level = self.level[half];
            let r = &mut self.regs[half];
            let against = r[EXPECTS] & r[COMPARES] | self.before[half] & !r[COMPARES];
            let new = (level ^ against) & r[ASKS] & r[INPUT];
            // It keeps the first until somebody reads.
            if new != 0 && r[FLAGS] == 0 && self.is_on {
                r[FLAGS] = new;
                r[CAUGHT] = level ^ r[FLIPS];
            }
            self.before[half] = level;
            for k in 0..8 {
                let has = |bits: u8| bits >> k & 1 != 0;
                let to = match () {
                    () if !self.is_on => Drive::Off,
                    () if !has(r[INPUT]) => Drive::of(has(r[OUTPUT])),
                    () if has(r[PULLS]) => Drive::Weak,
                    () => Drive::Off,
                };
                self.shown.set(FIRST + 8 * half + k, to, out);
            }
        }
        let set = self.set();
        let asks = [0, 1].map(|half| self.regs[half][FLAGS] != 0);
        let both = asks[0] || asks[1];
        for (half, pin) in [ALARM, SECOND].into_iter().enumerate().take(self.halves) {
            let is_on = if set & 0x40 != 0 { both } else { asks[half] };
            let to = match () {
                () if !self.is_on => Drive::Off,
                () if set & 4 != 0 => if is_on { Drive::Low } else { Drive::Off },
                () => Drive::of(is_on == (set & 2 != 0)),
            };
            self.shown.set(pin, to, out);
        }
    }

    fn power_up(&mut self, is_on: bool) {
        self.is_on = is_on;
        self.reset();
    }
}

impl Talks for Mcp {
    fn answers(&self, _now: f64, address: u8) -> bool {
        self.is_on && address == 0x20 | self.straps
    }

    fn begins(&mut self, _now: f64, _address: u8, reads: bool) {
        self.is_told = reads;
    }

    fn takes(&mut self, _now: f64, byte: u8) -> bool {
        match std::mem::replace(&mut self.is_told, true) {
            true => self.write(byte),
            false => self.at = byte,
        }
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        self.read()
    }
}

impl Slave for Mcp {
    fn power(&mut self, _now: f64, is_on: bool) {
        self.power_up(is_on);
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        Mcp::edge(self, pin, is_high);
    }

    fn shows(&mut self, _now: f64, out: &mut Vec<Change>) {
        self.show(out);
    }
}

impl Swaps for Mcp {
    fn begins(&mut self, _now: f64) {
        (self.talk, self.is_told) = (None, false);
    }

    fn swaps(&mut self, _now: f64, byte: u8) -> Option<u8> {
        let Some(talk) = self.talk else {
            // Its straps count only if it is told so.
            let straps = if self.set() & 8 != 0 { self.straps } else { 0 };
            let is_own = self.is_on && byte >> 1 == 0x20 | straps;
            self.talk = Some(is_own.then_some(byte & 1 != 0));
            return None;
        };
        let reads = talk?;
        match (std::mem::replace(&mut self.is_told, true), reads) {
            (false, _) => self.at = byte,
            (true, false) => self.write(byte),
            _ => {}
        }
        reads.then(|| self.read())
    }
}

/// The same with SPI.
#[derive(Clone, Debug)]
struct OnBus {
    bus: Bus,
    chip: Mcp,
}

impl Act for OnBus {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn power(&mut self, _now: f64, is_on: bool, out: &mut Vec<Change>) {
        out.push(Change { pin: 2, to: Drive::Off, after: 0.0 });
        self.bus = Bus::default();
        self.chip.power_up(is_on);
        self.show(out);
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        const GIVES: Option<usize> = Some(2);
        match pin {
            0 => self.bus.data(is_high),
            1 => self.bus.clock(now, is_high, GIVES, &mut self.chip, out),
            2 => {}
            3 => self.bus.select(now, !is_high, GIVES, &mut self.chip, out),
            _ => self.chip.edge(pin - 2, is_high),
        }
        self.show(out);
    }
}

impl OnBus {
    /// Behind its two lines come two more than with I²C.
    fn show(&mut self, out: &mut Vec<Change>) {
        let from = out.len();
        self.chip.show(out);
        out[from..].iter_mut().for_each(|c| c.pin += 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slave::tests::Line;

    #[test]
    fn half_pins_are_low_or_weak() {
        let mut line = Line::new("PCF8574T");
        assert_eq!(line.write(0x20, &[0xF0]), 2);
        assert_eq!(line.drive(FIRST), Drive::Low);
        assert_eq!(line.drive(FIRST + 7), Drive::Weak);
        (4..8).for_each(|k| line.edge(FIRST + k, true));
        assert_eq!(line.read(0x20, &[], 1), [0xF0]);
        assert_eq!(line.drive(ALARM), Drive::Off);
        // A button pulls one down.
        line.edge(FIRST + 5, false);
        line.rests(1e-5);
        assert_eq!(line.drive(ALARM), Drive::Low);
        assert_eq!(line.read(0x20, &[], 1), [0xD0]);
        assert_eq!(line.drive(ALARM), Drive::Off);
        assert_eq!(line.write(0x38, &[0]), 0);
        assert_eq!(Line::new("PCF8574AT").write(0x38, &[0]), 2);
    }

    #[test]
    fn wide_ones_go_to_and_fro() {
        let mut line = Line::new("PCA9555PW");
        line.edge(3, true);
        assert_eq!(line.write(0x22, &[2, 0x01, 0x80]), 4);
        assert_eq!(line.drive(FIRST), Drive::Weak, "an input with a pull-up");
        line.write(0x22, &[6, 0, 0]);
        assert_eq!(line.drive(FIRST), Drive::High);
        assert_eq!(line.drive(FIRST + 1), Drive::Low);
        assert_eq!(line.drive(FIRST + 15), Drive::High);
        assert_eq!(line.read(0x22, &[2], 4), [0x01, 0x80, 0x01, 0x80]);
    }

    #[test]
    fn newer_ones_pull_only_when_told() {
        let mut line = Line::new("PCAL6408ABS");
        assert_eq!(line.drive(FIRST + 2), Drive::Off);
        line.write(0x20, &[0x43, 0x04]);
        assert_eq!(line.drive(FIRST + 2), Drive::Weak);
        line.edge(FIRST + 2, true);
        line.rests(1e-5);
        assert_eq!(line.drive(ALARM), Drive::Off, "alarms are off at first");
        line.write(0x20, &[0x45, 0xFB]);
        assert_eq!(line.drive(ALARM), Drive::Low);
        assert_eq!(line.read(0x20, &[0], 1), [4]);
        assert_eq!(line.drive(ALARM), Drive::Off);
    }

    #[test]
    fn mcp_keeps_what_rang() {
        let mut line = Line::new("MCP23017-E/SO");
        assert_eq!(line.drive(ALARM), Drive::High);
        // Port A gives, port B has pull-ups and rings.
        line.write(0x20, &[0x00, 0x00, 0xFF]);
        line.write(0x20, &[0x12, 0xA5]);
        assert_eq!(line.drive(FIRST), Drive::High);
        assert_eq!(line.drive(FIRST + 1), Drive::Low);
        line.write(0x20, &[0x0D, 0xFF]);
        (8..16).for_each(|k| line.edge(FIRST + k, true));
        line.read(0x20, &[0x13], 1);
        line.write(0x20, &[0x05, 0xFF]);
        assert_eq!(line.drive(SECOND), Drive::High);
        line.edge(FIRST + 11, false);
        line.edge(FIRST + 11, true);
        line.rests(1e-5);
        assert_eq!(line.drive(SECOND), Drive::Low);
        assert_eq!(line.read(0x20, &[0x0F], 1), [0x08]);
        assert_eq!(line.read(0x20, &[0x11], 1), [0xF7]);
        assert_eq!(line.drive(SECOND), Drive::High);
    }
}
