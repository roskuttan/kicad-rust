//! Between voltages and numbers: ADS1115 and ADS1015, INA219 and INA226, MCP3008 and its like, and
//! the other way the MCP4725.

use crate::noise::Noise;
use crate::slave::{Slave, on};
use crate::{Act, Change, Drive, Model, PLAIN, Talks};

const STRAPS: &[&str] = &["SDA", "SCL", "ADDR|ADD", "ALERT/RDY|ALERT|RDY|ALRT", "AIN0|A0", "AIN1|A1", "AIN2|A2", "AIN3|A3"];

pub const MODELS: &[Model] = &[
    Model {
        names: &["ADS1115", "ADS1015", "ADS1114", "ADS1014", "ADS1113", "ADS1013"],
        pins: STRAPS,
        numbers: &[(10, &[9, 10, 1, 2, 4, 5, 6, 7])],
        listens: &[1, 2, 4, 5, 6, 7],
        least: 2.0,
        make: |name| on(Fine::new(name)),
        ..PLAIN
    },
    Model {
        names: &["INA219", "INA220", "INA226", "INA230", "INA231"],
        pins: &["SDA", "SCL", "A0", "A1", "IN+|VIN+|INP|VINP", "IN-|VIN-|INN|VINN", "ALERT|ALRT", "VBUS|BUS"],
        numbers: &[(8, &[6, 5, 7, 8, 1, 2, 0, 0]), (10, &[4, 5, 2, 1, 10, 9, 3, 8])],
        listens: &[1, 2, 3, 4, 5, 6, 7],
        least: 2.7,
        lacks: "its alarm is missing",
        make: |name| on(Shunt::new(name)),
        ..PLAIN
    },
    Model {
        names: &["MCP3008", "MCP3004", "MCP3208", "MCP3204", "MCP3002", "MCP3202"],
        pins: &["CLK|SCLK", "CS|CS/SHDN|~{CS}/SHDN|~{CS}", "DIN|DI|SDI", "DOUT|DO|SDO", "VREF", "CH0", "CH1", "CH2",
            "CH3", "CH4", "CH5", "CH6", "CH7"],
        numbers: &[
            (8, &[7, 1, 5, 6, 0, 2, 3, 0, 0, 0, 0, 0, 0]),
            (14, &[11, 8, 9, 10, 13, 1, 2, 3, 4, 0, 0, 0, 0]),
            (16, &[13, 10, 11, 12, 15, 1, 2, 3, 4, 5, 6, 7, 8]),
        ],
        listens: &[0, 1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        least: 2.7,
        needs: 4,
        make: |name| Box::new(Quick::new(name)),
        ..PLAIN
    },
    Model {
        names: &["MCP4725"],
        pins: &["SDA", "SCL", "A0", "VOUT|OUT|VO"],
        numbers: &[(6, &[4, 5, 6, 1])],
        listens: &[1, 2],
        sets: &[3],
        least: 2.7,
        // It works at 1 Ω within its range.
        ohms: 1.0,
        make: |name| on(Output::new(name)),
        ..PLAIN
    },
];

/// To which of four an address pin is joined: ground, supply, or one of the two lines. A line is
/// known by its edges, which come at the same moment.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Strap {
    is_high: bool,
    /// 2 for data and 3 for the clock.
    line: Option<u8>,
    clock: f64,
}

impl Strap {
    fn edge(&mut self, now: f64, is_high: bool) {
        let is_first = now == 0.0 || self.is_high == is_high;
        self.is_high = is_high;
        if !is_first {
            // Both lines never move at once. The clock is told of before.
            self.line = Some(if now - self.clock < 1e-9 { 3 } else { 2 });
        }
    }

    fn place(&self) -> u8 {
        self.line.unwrap_or(u8::from(self.is_high))
    }
}

// ADS1115.

#[derive(Clone, Debug)]
struct Fine {
    /// 16 bits, or 12 for the ADS1015.
    is_fine: bool,
    has_power: bool,
    strap: Strap,
    at: u8,
    first: Option<u8>,
    says: bool,
    config: u16,
    result: i16,
    limits: [i16; 2],
    ready: f64,
    is_over: u8,
    alarm: bool,
    shown: Option<bool>,
    /// It is a bit off, as each one is: up to 0.15 % by the data sheet.
    gain: f64,
    noise: Noise,
}

impl Fine {
    fn new(name: &str) -> Fine {
        Fine {
            is_fine: name.to_uppercase().contains("ADS111"),
            has_power: false,
            strap: Strap::default(),
            at: 0,
            first: None,
            says: false,
            config: 0x8583,
            result: 0,
            limits: [i16::MIN, i16::MAX],
            ready: f64::INFINITY,
            is_over: 0,
            alarm: false,
            shown: None,
            gain: 1.0002,
            noise: Noise::new(1115),
        }
    }

    fn lasts(&self) -> f64 {
        let k = usize::from(self.config >> 5 & 7);
        let rate = match self.is_fine {
            true => [8.0, 16.0, 32.0, 64.0, 128.0, 250.0, 475.0, 860.0][k],
            false => [128.0, 250.0, 490.0, 920.0, 1600.0, 2400.0, 3300.0, 3300.0][k],
        };
        1.0 / rate
    }

    fn full(&self) -> f64 {
        [6.144, 4.096, 2.048, 1.024, 0.512, 0.256, 0.256, 0.256][usize::from(self.config >> 9 & 7)]
    }

    /// Whether the pin says when a result is there and not when a limit is passed.
    fn tells_ready(&self) -> bool {
        self.limits[0] >= 0 && self.limits[1] < 0
    }

    fn judge(&mut self) {
        let wanted = match self.config & 3 {
            3 => return self.alarm = false,
            k => 1 << k,
        };
        if self.tells_ready() {
            self.alarm = true;
            return;
        }
        let [low, high] = self.limits;
        let is_window = self.config & 16 != 0;
        if self.result > high || is_window && self.result < low {
            self.is_over = (self.is_over + 1).min(wanted);
            self.alarm |= self.is_over >= wanted;
        } else {
            self.is_over = 0;
            let holds = self.config & 4 != 0;
            self.alarm &= holds || !is_window && self.result >= low;
        }
    }
}

impl Talks for Fine {
    fn answers(&self, _now: f64, address: u8) -> bool {
        self.has_power && address == 0x48 | self.strap.place()
    }

    fn begins(&mut self, _now: f64, _address: u8, reads: bool) {
        (self.first, self.says) = (None, !reads);
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        if std::mem::replace(&mut self.says, false) {
            self.at = byte & 3;
            return true;
        }
        let Some(first) = self.first.take() else {
            self.first = Some(byte);
            return true;
        };
        let word = u16::from_be_bytes([first, byte]);
        match self.at {
            1 => {
                let is_single = word & 0x100 != 0;
                let begins = word & 0x8000 != 0 && (self.ready == f64::INFINITY || !is_single);
                self.config = word & 0x7FFF;
                if begins && is_single || !is_single {
                    self.ready = now + 2.5e-5 + self.lasts();
                }
            }
            2 => self.limits[0] = word as i16,
            3 => self.limits[1] = word as i16,
            _ => {}
        }
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        let word = match self.at {
            0 => self.result as u16,
            1 => {
                let is_busy = self.ready < f64::INFINITY && self.config & 0x100 != 0;
                self.config | u16::from(!is_busy) << 15
            }
            k => self.limits[usize::from(k) - 2] as u16,
        };
        if self.at == 0 && !self.tells_ready() && self.config & 4 != 0 {
            self.alarm = false;
        }
        let is_first = self.first.take().is_none();
        if is_first {
            self.first = Some(0);
        }
        word.to_be_bytes()[usize::from(!is_first)]
    }
}

impl Slave for Fine {
    fn power(&mut self, _now: f64, is_on: bool) {
        let old = self.clone();
        *self = Fine { is_fine: old.is_fine, strap: old.strap, noise: old.noise, gain: old.gain, ..Fine::new("") };
        self.has_power = is_on;
    }

    fn seat(&mut self, place: u32) {
        self.noise = Noise::new(1115 + 2 * u64::from(place));
        self.gain = 1.0 + 3e-4 * self.noise.next().clamp(-3.0, 3.0);
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        if pin == 2 {
            self.strap.edge(now, is_high);
        }
    }

    fn heard_clock(&mut self, now: f64) {
        self.strap.clock = now;
    }

    fn shows(&mut self, _now: f64, out: &mut Vec<Change>) {
        // Low is the alarm, unless it is told to be the other way.
        let is_low = self.has_power && self.alarm == (self.config & 8 == 0);
        if self.shown != Some(is_low) {
            self.shown = Some(is_low);
            let to = if is_low { Drive::Low } else { Drive::Off };
            out.push(Change { pin: 3, to, after: 0.0 });
        }
    }

    fn due(&self) -> f64 {
        self.ready
    }

    fn asks(&self) -> bool {
        true
    }

    fn hears(&mut self, _now: f64, volts: &[f64]) {
        let own = &volts[4..8];
        // No pin sees more than its supply.
        let at = |k: usize| own[k].clamp(-0.3, volts[volts.len() - 1] + 0.3);
        let volts = match self.config >> 12 & 7 {
            0 => at(0) - at(1),
            1 => at(0) - at(3),
            2 => at(1) - at(3),
            3 => at(2) - at(3),
            k => at(usize::from(k) - 4),
        };
        let part = volts * self.gain / self.full();
        self.result = if self.is_fine {
            (part * 32768.0 + 0.4 * self.noise.next()).round() as i16
        } else {
            ((part * 2048.0).round().clamp(-2048.0, 2047.0) as i16) << 4
        };
    }

    fn wake(&mut self, now: f64, out: &mut Vec<Change>) {
        self.judge();
        let is_single = self.config & 0x100 != 0;
        self.ready = if is_single { f64::INFINITY } else { now + self.lasts() };
        self.shows(now, out);
        if self.tells_ready() && !is_single {
            // A short pulse for each result.
            self.alarm = false;
            self.shown = Some(self.config & 8 != 0);
            let to = if self.config & 8 != 0 { Drive::Low } else { Drive::Off };
            out.push(Change { pin: 3, to, after: 8e-6 });
        } else if self.tells_ready() {
            self.shown = None;
        }
    }
}

// INA219 and INA226.

/// It measures no more often than this while nobody reads, as each time all voltages of the board are
/// worked out.
const LAZY: f64 = 0.01;

#[derive(Clone, Debug)]
struct Shunt {
    /// INA226: 16 bits, with other steps.
    is_fine: bool,
    has_power: bool,
    straps: [Strap; 2],
    at: u8,
    says: bool,
    first: Option<u8>,
    config: u16,
    scale: u16,
    raw: [i32; 2],
    is_new: bool,
    ready: f64,
    read: f64,
    noise: Noise,
}

impl Shunt {
    fn new(name: &str) -> Shunt {
        let is_fine = ["INA226", "INA23"].iter().any(|n| name.to_uppercase().contains(n));
        Shunt {
            is_fine,
            has_power: false,
            straps: [Strap::default(); 2],
            at: 0,
            says: false,
            first: None,
            config: if is_fine { 0x4127 } else { 0x399F },
            scale: 0,
            raw: [0; 2],
            is_new: false,
            ready: f64::INFINITY,
            read: 0.0,
            noise: Noise::new(219),
        }
    }

    /// How long it measures, both voltages if both are wanted.
    fn lasts(&self) -> f64 {
        let mode = self.config & 7;
        if self.is_fine {
            let long = |k: u16| {
                [1.4e-4, 2.04e-4, 3.32e-4, 5.88e-4, 1.1e-3, 2.116e-3, 4.156e-3, 8.244e-3][usize::from(k & 7)]
            };
            let count = [1.0, 4.0, 16.0, 64.0, 128.0, 256.0, 512.0, 1024.0][usize::from(self.config >> 9 & 7)];
            let shunt = if mode & 1 != 0 { long(self.config >> 3) } else { 0.0 };
            let bus = if mode & 2 != 0 { long(self.config >> 6) } else { 0.0 };
            return count * (shunt + bus);
        }
        let long = |k: u16| match k & 15 {
            k @ 0..8 => [8.4e-5, 1.48e-4, 2.76e-4, 5.32e-4][usize::from(k & 3)],
            k => 5.32e-4 * f64::from(1 << (k & 7)),
        };
        let shunt = if mode & 1 != 0 { long(self.config >> 3) } else { 0.0 };
        shunt + if mode & 2 != 0 { long(self.config >> 7) } else { 0.0 }
    }

    fn begin(&mut self, now: f64) {
        let is_off = matches!(self.config & 7, 0 | 4);
        self.ready = if is_off { f64::INFINITY } else { now + self.lasts().max(1e-5) };
    }

    fn word(&self, at: u8) -> u16 {
        let [shunt, bus] = self.raw;
        let scale = i64::from(self.scale & if self.is_fine { 0x7FFF } else { 0xFFFE });
        let current = i64::from(shunt) * scale / if self.is_fine { 2048 } else { 4096 };
        let most = i64::from(i16::MAX);
        let is_over = current.abs() > most;
        let current = current.clamp(-most, most);
        let power = current.abs() * i64::from(bus) / if self.is_fine { 20000 } else { 5000 };
        match (at, self.is_fine) {
            (0, _) => self.config,
            (1, _) => shunt as u16,
            (2, true) => bus as u16,
            (2, _) => (bus as u16) << 3 | u16::from(self.is_new) << 1 | u16::from(is_over),
            (3, _) => power.min(65535) as u16,
            (4, _) => current as u16,
            (5, _) => self.scale,
            (6, true) => u16::from(self.is_new) << 3 | u16::from(is_over) << 2,
            (0xFE, true) => 0x5449,
            (0xFF, true) => 0x2260,
            _ => 0,
        }
    }
}

impl Talks for Shunt {
    fn answers(&self, _now: f64, address: u8) -> bool {
        let [a, b] = self.straps.map(|s| s.place());
        self.has_power && address == 0x40 | b << 2 | a
    }

    fn begins(&mut self, _now: f64, _address: u8, reads: bool) {
        (self.first, self.says) = (None, !reads);
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        if std::mem::replace(&mut self.says, false) {
            self.at = byte;
            return true;
        }
        let Some(first) = self.first.take() else {
            self.first = Some(byte);
            return true;
        };
        let word = u16::from_be_bytes([first, byte]);
        match self.at {
            0 => {
                if word & 0x8000 != 0 {
                    (self.config, self.scale) = (if self.is_fine { 0x4127 } else { 0x399F }, 0);
                } else {
                    self.config = word;
                }
                self.is_new = false;
                self.begin(now);
            }
            5 => self.scale = word,
            _ => {}
        }
        true
    }

    fn gives(&mut self, now: f64) -> u8 {
        let [high, low] = self.word(self.at).to_be_bytes();
        self.read = now;
        if self.first.take().is_none() {
            self.first = Some(0);
            return high;
        }
        // The flag goes with the power that is read, or with that of the flags.
        self.is_new &= self.at != if self.is_fine { 6 } else { 3 };
        low
    }
}

impl Slave for Shunt {
    fn power(&mut self, now: f64, is_on: bool) {
        let old = self.clone();
        let name = if old.is_fine { "INA226" } else { "INA219" };
        *self = Shunt { straps: old.straps, noise: old.noise, has_power: is_on, read: now, ..Shunt::new(name) };
        if is_on {
            self.begin(now);
        }
    }

    fn seat(&mut self, place: u32) {
        self.noise = Noise::new(219 + 2 * u64::from(place));
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        if let 2 | 3 = pin {
            self.straps[pin - 2].edge(now, is_high);
        }
    }

    fn heard_clock(&mut self, now: f64) {
        self.straps.iter_mut().for_each(|s| s.clock = now);
    }

    fn due(&self) -> f64 {
        self.ready
    }

    fn asks(&self) -> bool {
        true
    }

    fn hears(&mut self, _now: f64, volts: &[f64]) {
        let (plus, minus) = (volts[4], volts[5]);
        let mode = self.config & 7;
        // The INA219 looks at its lower side for the voltage of the supply.
        let bus = if self.is_fine { volts[7] } else { minus };
        // Above 26 or 36 V the real one breaks.
        if mode & 1 != 0 {
            let (step, most) = match self.is_fine {
                true => (2.5e-6, 0.08192),
                false => (1e-5, 0.04 * f64::from(1 << (self.config >> 11 & 3))),
            };
            let off = 1e-5 * if self.is_fine { 0.25 } else { 1.0 };
            let seen = (plus - minus + off * self.noise.next()).clamp(-most, most);
            self.raw[0] = (seen / step).round() as i32;
        }
        if mode & 2 != 0 {
            let step = if self.is_fine { 1.25e-3 } else { 4e-3 };
            self.raw[1] = (bus.max(0.0) / step).round().min(32767.0) as i32;
        }
    }

    fn wake(&mut self, now: f64, _out: &mut Vec<Change>) {
        self.is_new = true;
        if self.config & 4 == 0 {
            self.ready = f64::INFINITY;
            return;
        }
        self.begin(now);
        if now - self.read > 5.0 * LAZY {
            self.ready = self.ready.max(now + LAZY);
        }
    }
}

// MCP3008.

#[derive(Clone, Debug)]
struct Quick {
    bits: u32,
    /// How many bits tell the channel after the one that says whether two are compared.
    names: u32,
    has_power: bool,
    is_selected: bool,
    clock: bool,
    data: bool,
    /// What was heard since the start bit.
    heard: Vec<bool>,
    has_begun: bool,
    /// It looks at the voltage now.
    looks: bool,
    /// Zero, the result, then the same from its other end.
    says: std::collections::VecDeque<bool>,
}

impl Quick {
    fn new(name: &str) -> Quick {
        let name = name.to_uppercase();
        let is_small = ["MCP3002", "MCP3202"].iter().any(|n| name.contains(n));
        Quick {
            bits: if name.contains("MCP32") { 12 } else { 10 },
            names: if is_small { 1 } else { 3 },
            has_power: false,
            is_selected: false,
            clock: false,
            data: false,
            heard: Vec::new(),
            has_begun: false,
            looks: false,
            says: std::collections::VecDeque::new(),
        }
    }

    fn rest(&mut self) {
        self.heard.clear();
        self.says.clear();
        (self.has_begun, self.looks) = (false, false);
    }
}

impl Act for Quick {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn power(&mut self, _now: f64, is_on: bool, out: &mut Vec<Change>) {
        self.has_power = is_on;
        self.rest();
        out.push(Change { pin: 3, to: Drive::Off, after: 0.0 });
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        match pin {
            0 if self.clock != is_high => {
                self.clock = is_high;
                if !self.is_selected || !self.has_power {
                    return;
                }
                // One more bit follows the channel on the small ones: which end comes first.
                let wanted = self.names as usize + if self.names == 1 { 2 } else { 1 };
                match is_high {
                    true if !self.has_begun => self.has_begun = self.data,
                    true if self.heard.len() < wanted => {
                        self.heard.push(self.data);
                        self.looks = self.heard.len() == wanted;
                    }
                    true => {}
                    false => {
                        if let Some(bit) = self.says.pop_front() {
                            out.push(Change { pin: 3, to: Drive::of(bit), after: 5e-8 });
                        }
                    }
                }
            }
            1 => {
                self.is_selected = !is_high;
                self.rest();
                out.push(Change { pin: 3, to: Drive::Off, after: 5e-8 });
            }
            2 => self.data = is_high,
            _ => {}
        }
    }

    fn due(&self) -> f64 {
        // Now, whenever that is.
        if self.looks { 0.0 } else { f64::INFINITY }
    }

    fn asks(&self) -> bool {
        true
    }

    fn hears(&mut self, _now: f64, volts: &[f64]) {
        let is_single = self.heard[0];
        let names = &self.heard[1..=self.names as usize];
        let which = names.iter().fold(0, |k, bit| k << 1 | usize::from(*bit));
        let seen = if is_single { volts[5 + which] } else { volts[5 + which] - volts[5 + (which ^ 1)] };
        // The two small ones measure against their supply.
        let full = if self.names == 1 { volts[volts.len() - 1] } else { volts[4] };
        let most = f64::from((1u32 << self.bits) - 1);
        let raw = (seen / full.max(0.1) * f64::from(1u32 << self.bits)).floor().clamp(0.0, most) as u32;
        let bits = (0..self.bits).rev().map(|k| raw >> k & 1 != 0);
        self.says = if self.names == 1 { [false].into() } else { [true, false].into() };
        self.says.extend(bits);
        if self.names == 3 || !self.heard[2] {
            self.says.extend((1..self.bits).map(|k| raw >> k & 1 != 0));
        }
        self.says.extend([false; 16]);
    }

    fn wake(&mut self, _now: f64, _out: &mut Vec<Change>) {
        self.looks = false;
    }
}

// MCP4725.

#[derive(Clone, Debug)]
struct Output {
    /// The part of the address that is fixed in the chip.
    group: u8,
    is_high: bool,
    has_power: bool,
    bytes: Vec<u8>,
    given: usize,
    code: u16,
    down: u8,
    /// What it begins with, and until when it writes that.
    kept: (u16, u8),
    busy: f64,
    shown: Option<Drive>,
}

impl Output {
    fn new(name: &str) -> Output {
        let name = name.to_uppercase();
        let group = ["A1T", "A2T", "A3T", "A1", "A2", "A3"].iter().find(|n| name.contains(**n));
        Output {
            // Most small boards have an A2 or A3, but the first ones and Adafruit's an A1.
            group: group.map_or(0, |n| n.as_bytes()[1] - b'0'),
            is_high: false,
            has_power: false,
            bytes: Vec::new(),
            given: 0,
            code: 0x800,
            down: 0,
            kept: (0x800, 0),
            busy: 0.0,
            shown: None,
        }
    }
}

impl Talks for Output {
    fn answers(&self, _now: f64, address: u8) -> bool {
        self.has_power && address == 0x60 | self.group << 1 | u8::from(self.is_high)
    }

    fn begins(&mut self, _now: f64, _address: u8, _reads: bool) {
        self.bytes.clear();
        self.given = 0;
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        self.bytes.push(byte);
        match self.bytes[..] {
            [a, b] if a >> 6 == 0 => {
                (self.down, self.code) = (a >> 4 & 3, u16::from(a & 15) << 8 | u16::from(b));
                self.bytes.clear();
            }
            [a, b, c] => {
                if matches!(a >> 5, 2 | 3) && now >= self.busy {
                    (self.down, self.code) = (a >> 1 & 3, u16::from(b) << 4 | u16::from(c >> 4));
                    if a >> 5 == 3 {
                        (self.kept, self.busy) = ((self.code, self.down), now + 0.025);
                    }
                }
                self.bytes.clear();
            }
            _ => {}
        }
        true
    }

    fn gives(&mut self, now: f64) -> u8 {
        let (code, down) = self.kept;
        let all = [
            u8::from(now >= self.busy) << 7 | 0x40 | self.down << 1,
            (self.code >> 4) as u8,
            (self.code << 4) as u8,
            down << 5 | (code >> 8) as u8,
            code as u8,
        ];
        let byte = all[self.given % 5];
        self.given += 1;
        byte
    }
}

impl Slave for Output {
    fn power(&mut self, _now: f64, is_on: bool) {
        self.has_power = is_on;
        (self.code, self.down) = self.kept;
        self.busy = 0.0;
        self.shown = None;
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        if pin == 2 {
            self.is_high = is_high;
        }
    }

    fn shows(&mut self, _now: f64, out: &mut Vec<Change>) {
        let share = (f64::from(self.code) / 4096.0 * 65535.0).round() as u16;
        let to = if self.has_power && self.down == 0 { Drive::Share(share) } else { Drive::Off };
        if self.shown != Some(to) {
            self.shown = Some(to);
            // 6 µs until it is there.
            out.push(Change { pin: 3, to, after: 0.0 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slave::tests::Line;

    #[test]
    fn an_ads1115_measures_one_voltage() {
        let mut line = Line::new("ADS1115");
        line.volts = vec![0.0, 0.0, 0.0, 0.0, 1.25, 0.5, 0.0, 9.0, 3.3];
        let mut one = |config: u16| {
            let [a, b] = config.to_be_bytes();
            assert_eq!(line.write(0x48, &[1, a, b]), 4);
            assert_eq!(line.read(0x48, &[1], 1)[0] & 0x80, 0, "it is still busy");
            line.rests(9e-3);
            assert_eq!(line.read(0x48, &[1], 1)[0] & 0x80, 0x80);
            let raw = line.read(0x48, &[0], 2);
            f64::from(i16::from_be_bytes([raw[0], raw[1]])) / 32768.0
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1.5e-3, "{a} instead of {b}");
        // One voltage at 4.096 V, the difference at 2.048 V, and one that is too high.
        near(one(0xC383) * 4.096, 1.25);
        near(one(0x8583) * 2.048, 0.75);
        near(one(0xF183) * 6.144, 3.6);
        near(one(0xC583), 1.25 / 2.048);
        near(one(0xCB83), 1.0);
    }

    #[test]
    fn an_ina219_measures_a_current() {
        let mut line = Line::new("INA219");
        // 0.5 A through 0.1 Ω at 5 V.
        line.volts = vec![0.0, 0.0, 0.0, 0.0, 5.05, 5.0, 0.0, 0.0, 3.3];
        // One step of the result is 0.1 mA.
        line.write(0x40, &[5, 0x10, 0]);
        line.rests(0.02);
        let mut word = |at: u8| {
            let raw = line.read(0x40, &[at], 2);
            i32::from(i16::from_be_bytes([raw[0], raw[1]]))
        };
        assert!((word(1) - 5000).abs() < 6);
        assert_eq!(word(2) >> 3, 1250);
        assert!((word(4) - 5000).abs() < 6);
        assert!((word(3) - 1250).abs() < 3);
    }

    #[test]
    fn an_mcp3008_by_its_bits() {
        let mut line = Line::new("MCP3008");
        line.volts = vec![0.0; 14];
        (line.volts[4], line.volts[8]) = (3.3, 1.0);
        line.edge(1, true);
        line.edge(1, false);
        let mut bits = 0u32;
        // Start, one voltage, channel 3, as three whole bytes.
        for k in (0..24).rev() {
            line.edge(2, 0x01B000_u32 >> k & 1 != 0);
            line.rests(1e-7);
            line.edge(0, true);
            bits = bits << 1 | u32::from(line.drive(3) == Drive::High);
            line.rests(1e-7);
            line.edge(0, false);
        }
        assert_eq!(bits & 0x3FF, (1.0_f64 / 3.3 * 1024.0) as u32);
    }

    #[test]
    fn an_mcp4725_gives_a_part_of_its_supply() {
        let mut line = Line::new("MCP4725A0T-E/CH");
        assert_eq!(line.drive(3), Drive::Share(32768));
        assert_eq!(line.write(0x60, &[0x0C, 0]), 3);
        assert_eq!(line.drive(3), Drive::Share(49151));
        line.write(0x60, &[0x40, 0x10, 0]);
        assert_eq!(line.drive(3), Drive::Share(4096));
        line.write(0x60, &[0x46, 0x10, 0]);
        assert_eq!(line.drive(3), Drive::Off);
    }
}
