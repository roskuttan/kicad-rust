//! Sensors for the air and the light around the board: temperature, pressure, humidity, brightness.

use crate::noise::Noise;
use crate::slave::{Registers, all_addresses, SCL, SDA, Slave, on};
use crate::{Act, Bus, Change, Drive, Feel, Model, PLAIN, Swaps, Talks, Wire};

pub const MODELS: &[Model] = &[
    Model {
        names: &["BME280"],
        pins: &["SDA|SDI", "SCL|SCK", "SDO", "CSB|CS"],
        numbers: WEATHER,
        listens: &[1, 3],
        least: 1.71,
        make: |_| Box::new(Weather::new(true)),
        ..PLAIN
    },
    Model {
        names: &["BMP280"],
        pins: &["SDA|SDI", "SCL|SCK", "SDO", "CSB|CS"],
        numbers: WEATHER,
        listens: &[1, 3],
        least: 1.71,
        make: |_| Box::new(Weather::new(false)),
        ..PLAIN
    },
    Model {
        names: &["LM75", "TMP75", "TMP175", "DS1775", "TCN75", "TMP102", "TMP1075", "CT75", "STLM75", "PCT2075"],
        pins: &["SDA", "SCL", "A0|ADD0", "A1", "A2", "OS|ALERT|O.S.|OS/INT|INT/CMPTR"],
        numbers: &[(8, &[1, 2, 7, 6, 5, 3]), (6, &[6, 1, 4, 0, 0, 3])],
        listens: &[1, 2, 3, 4],
        least: 1.4,
        make: |name| on(Warmth::new(name)),
        ..PLAIN
    },
    Model {
        names: &["MCP9808"],
        pins: &["SDA", "SCL", "A0", "A1", "A2", "ALERT"],
        numbers: &[(8, &[1, 2, 7, 6, 5, 3])],
        listens: &[1, 2, 3, 4],
        least: 2.7,
        lacks: "its alarm doesn't move its pin",
        make: |_| on(Exact { pointer: 0, told: 0, regs: [0; 9], straps: 0, warm: 25.0, noise: Noise::new(98) }),
        ..PLAIN
    },
    Model {
        names: &["SHT30", "SHT31", "SHT35", "SHT3X", "SHT85"],
        pins: &["SDA", "SCL", "ADDR", "ALERT", "RESET"],
        numbers: &[(8, &[1, 4, 2, 3, 6]), (9, &[1, 4, 2, 3, 6])],
        listens: &[1, 2, 4],
        least: 2.15,
        lacks: "its alarm doesn't move its pin",
        make: |_| on(Damp::new()),
        ..PLAIN
    },
    Model {
        names: &["SI7021", "HTU21", "SHT21", "SI7020", "SHT20", "GY-21"],
        pins: &["SDA", "SCL"],
        numbers: &[(6, &[1, 6]), (7, &[1, 6])],
        least: 1.9,
        make: |name| on(Second::new(name)),
        ..PLAIN
    },
    Model {
        names: &["AHT20", "AHT21", "AHT10", "AHT25"],
        pins: &["SDA", "SCL"],
        numbers: &[(6, &[3, 4]), (4, &[4, 3])],
        least: 2.0,
        make: |name| on(Third::new(name)),
        ..PLAIN
    },
    Model {
        names: &["DHT20", "AM2301B"],
        pins: &["SDA", "SCL"],
        numbers: &[(4, &[2, 4])],
        least: 2.0,
        make: |name| on(Third::new(name)),
        ..PLAIN
    },
    Model {
        names: &["BH1750"],
        pins: &["SDA", "SCL", "ADDR|ADD", "DVI"],
        numbers: &[(6, &[4, 6, 2, 5]), (5, &[4, 3, 5, 0])],
        listens: &[1, 2, 3],
        least: 2.4,
        make: |_| on(Bright::new()),
        ..PLAIN
    },
];

/// The bare chip, and small boards with a row of pins: supply, ground, clock, data, select, SDO.
const WEATHER: &[(usize, &[u32])] = &[(8, &[3, 4, 5, 2]), (6, &[4, 3, 6, 5]), (4, &[4, 3, 0, 0])];

pub const fn warmth(value: f64, least: f64, most: f64) -> Feel {
    Feel { name: "Temperature", unit: "°C", least, most, value }
}

pub const fn damp(value: f64) -> Feel {
    Feel { name: "Humidity", unit: "%", least: 0.0, most: 100.0, value }
}

// BMP280 and BME280.

/// What the maker measured on the piece of the data sheet, which other pieces have in a like way.
const T: [f64; 3] = [27504.0, 26435.0, -1000.0];
const P: [f64; 9] = [36477.0, -10685.0, 3024.0, 2855.0, 140.0, -7.0, 15500.0, -14600.0, 6000.0];
const H: [f64; 6] = [75.0, 370.0, 0.0, 313.0, 50.0, 30.0];
/// The noise of the pressure in pascal when it measures 1, 2, 4, 8 or 16 times.
const HISS: [f64; 5] = [3.3, 2.6, 2.1, 1.6, 1.3];
/// Pauses between two measurements, in milliseconds, without the two that differ.
const PAUSES: [f64; 8] = [0.5, 62.5, 125.0, 250.0, 500.0, 1000.0, 10.0, 20.0];
const NOTHING: f64 = 524_288.0;
const NO_DAMP: f64 = 32_768.0;

/// The warmth in its own fine unit from the number of its converter, as in the data sheet.
fn fine(raw: f64) -> f64 {
    let first = (raw / 16384.0 - T[0] / 1024.0) * T[1];
    let second = raw / 131_072.0 - T[0] / 8192.0;
    first + second * second * T[2]
}

fn pascals(raw: f64, fine: f64) -> f64 {
    let a = fine / 2.0 - 64000.0;
    let b = a * a * P[5] / 32768.0 + a * P[4] * 2.0;
    let b = b / 4.0 + P[3] * 65536.0;
    let a = (P[2] * a * a / 524_288.0 + P[1] * a) / 524_288.0;
    let a = (1.0 + a / 32768.0) * P[0];
    let p = (1_048_576.0 - raw - b / 4096.0) * 6250.0 / a;
    let (x, y) = (P[8] * p * p / 2_147_483_648.0, p * P[7] / 32768.0);
    p + (x + y + P[6]) / 16.0
}

fn dampness(raw: f64, fine: f64) -> f64 {
    let h = fine - 76800.0;
    let h = (raw - (H[3] * 64.0 + H[4] / 16384.0 * h))
        * (H[1] / 65536.0 * (1.0 + H[5] / 67_108_864.0 * h * (1.0 + H[2] / 67_108_864.0 * h)));
    (h * (1.0 - H[0] * h / 524_288.0)).clamp(0.0, 100.0)
}

/// The number of a converter with so many steps that comes out as a value.
fn raw_of(steps: f64, wanted: f64, value: impl Fn(f64) -> f64) -> f64 {
    let rises = value(steps * 0.75) > value(steps * 0.25);
    let (mut low, mut high) = (0.0, steps - 1.0);
    for _ in 0..40 {
        let middle = 0.5 * (low + high);
        if (value(middle) < wanted) == rises { low = middle } else { high = middle }
    }
    low.round()
}

#[derive(Clone, Debug)]
struct Weather {
    own: Meter,
    wire: Wire,
    bus: Bus,
    /// Once it was selected, it stays with SPI until it loses power.
    is_bus: bool,
}

#[derive(Clone, Debug)]
struct Meter {
    has_damp: bool,
    /// Temperature, pressure in hectopascal, humidity.
    world: [f64; 3],
    noise: Noise,
    strap: bool,
    /// Registers `F2` to `F5`, and what counts of the first of them.
    set: [u8; 4],
    damp: u8,
    /// Pressure, temperature and humidity as they can be read, and while a talk goes on.
    raw: [f64; 3],
    read: [f64; 3],
    /// What its filter remembers.
    old: Option<[f64; 2]>,
    /// When the measurement that is under way began. None if it sleeps.
    begun: Option<f64>,
    is_up: bool,
    at: u8,
    is_told: bool,
    reads: bool,
}

impl Meter {
    fn reset(&mut self) {
        (self.set, self.damp) = ([0; 4], 0);
        self.raw = [NOTHING, NOTHING, NO_DAMP];
        (self.read, self.old, self.begun) = (self.raw, None, None);
    }

    /// How often it measures temperature, pressure and humidity. None if not at all.
    fn times(&self) -> [Option<u32>; 3] {
        let own = [self.set[2] >> 5, self.set[2] >> 2 & 7, self.damp & 7];
        let mut out = own.map(|k| (k > 0).then(|| u32::from(k.min(5)) - 1));
        if !self.has_damp {
            out[2] = None;
        }
        out
    }

    /// How long it measures, as is typical.
    fn spends(&self) -> f64 {
        let [t, p, h] = self.times().map(|k| k.map(|k| 2.0 * f64::from(1 << k)));
        1e-3 * (1.0 + t.unwrap_or(0.0) + p.map_or(0.0, |p| p + 0.5) + h.map_or(0.0, |h| h + 0.5))
    }

    fn rests(&self) -> f64 {
        let k = usize::from(self.set[3] >> 5);
        let other = if self.has_damp { PAUSES[k] } else { [2000.0, 4000.0][k & 1] };
        1e-3 * if k < 6 { PAUSES[k] } else { other }
    }

    fn measure(&mut self) {
        let [t, p, h] = self.times();
        let mut noise = || self.noise.next();
        let warm = self.world[0] + 0.005 * noise();
        let raw = raw_of(1_048_576.0, warm * 5120.0, fine);
        let hiss = p.map_or(0.0, |k| HISS[k as usize] * noise());
        let press = raw_of(1_048_576.0, self.world[1] * 100.0 + hiss, |r| pascals(r, fine(raw)));
        let damp = self.world[2] + 0.03 * noise();
        let damp = raw_of(65536.0, damp.clamp(0.0, 100.0), |r| dampness(r, fine(raw)));
        // Without its filter, more measurements give finer steps.
        let filter = self.set[3] >> 2 & 7;
        let rough = |raw: f64, k: Option<u32>| match k {
            None => NOTHING,
            Some(_) if filter > 0 => raw,
            Some(k) => {
                let step = f64::from(16 >> k);
                (raw / step).floor() * step
            }
        };
        let new = [rough(press, p), rough(raw, t)];
        let strength = f64::from(1 << filter.min(4));
        let mixed = match self.old {
            Some(old) if filter > 0 => {
                [0, 1].map(|i| ((old[i] * (strength - 1.0) + new[i]) / strength).round())
            }
            _ => new,
        };
        self.old = Some(mixed);
        self.raw = [mixed[0], mixed[1], if h.is_some() { damp } else { NO_DAMP }];
    }

    /// Does the measurements that have ended by now.
    fn catch_up(&mut self, now: f64) {
        let Some(begun) = self.begun else { return };
        let takes = self.spends();
        if self.set[2] & 3 != 3 {
            if now >= begun + takes {
                self.measure();
                self.begun = None;
                self.set[2] &= 0xFC;
            }
            return;
        }
        let round = takes + self.rests();
        let ended = ((now - begun - takes) / round + 1.0).floor();
        if ended >= 1.0 {
            // Its filter forgets what is long ago.
            (0..(ended as u64).min(100)).for_each(|_| self.measure());
            self.begun = Some(begun + ended * round);
        }
    }
}

impl Registers for Meter {
    fn read(&mut self, now: f64, at: u8) -> u8 {
        let word = |v: f64| (v as i32 as u16).to_le_bytes();
        let part = |v: f64, k: u8| ((v as u32) << 4 >> (16 - 8 * k)) as u8;
        let (h4, h5) = (H[3] as u16, H[4] as u16);
        let k = usize::from(at);
        match at {
            0x88..=0x8D => word(T[(k - 0x88) / 2])[k % 2],
            0x8E..=0x9F => word(P[(k - 0x8E) / 2])[k % 2],
            0xD0 => if self.has_damp { 0x60 } else { 0x58 },
            0xA1 if self.has_damp => H[0] as u8,
            0xE1 | 0xE2 if self.has_damp => word(H[1])[k - 0xE1],
            0xE3 if self.has_damp => H[2] as u8,
            0xE4 if self.has_damp => (h4 >> 4) as u8,
            0xE5 if self.has_damp => (h4 & 15 | (h5 & 15) << 4) as u8,
            0xE6 if self.has_damp => (h5 >> 4) as u8,
            0xE7 if self.has_damp => H[5] as u8,
            0xF2 if !self.has_damp => 0,
            0xF3 => {
                self.catch_up(now);
                u8::from(self.begun.is_some_and(|b| now >= b)) << 3
            }
            0xF2..=0xF5 => {
                self.catch_up(now);
                self.set[k - 0xF2]
            }
            0xF7..=0xF9 => part(self.read[0], at - 0xF7),
            0xFA..=0xFC => part(self.read[1], at - 0xFA),
            0xFD | 0xFE if self.has_damp => (self.read[2] as u16).to_be_bytes()[k - 0xFD],
            _ => 0,
        }
    }

    fn write(&mut self, now: f64, at: u8, value: u8) {
        self.catch_up(now);
        match at {
            0xE0 if value == 0xB6 => self.reset(),
            0xF2 if self.has_damp => self.set[0] = value & 7,
            0xF4 => {
                self.set[2] = value;
                self.damp = self.set[0];
                self.begun = (value & 3 != 0).then_some(now);
            }
            0xF5 => self.set[3] = value & 0xFD,
            _ => {}
        }
    }
}

impl Talks for Meter {
    fn answers(&self, _now: f64, address: u8) -> bool {
        self.is_up && address == 0x76 | u8::from(self.strap)
    }

    fn begins(&mut self, now: f64, _address: u8, reads: bool) {
        // What is read in one go belongs together.
        self.catch_up(now);
        self.read = self.raw;
        (self.reads, self.is_told) = (reads, false);
    }

    /// Registers and their new values come in turn.
    fn takes(&mut self, now: f64, byte: u8) -> bool {
        self.is_told = !self.is_told;
        if self.is_told {
            self.at = byte;
        } else {
            self.write(now, self.at, byte);
        }
        true
    }

    fn gives(&mut self, now: f64) -> u8 {
        let byte = self.read(now, self.at);
        self.at = self.at.wrapping_add(1);
        byte
    }
}

impl Swaps for Meter {
    fn begins(&mut self, now: f64) {
        Talks::begins(self, now, 0, false);
    }

    fn swaps(&mut self, now: f64, byte: u8) -> Option<u8> {
        if self.reads {
            return Some(self.gives(now));
        }
        if !self.is_told && byte & 0x80 != 0 {
            (self.reads, self.at) = (true, byte);
            return Some(self.gives(now));
        }
        // The highest bit of a register says that it is written.
        self.takes(now, if self.is_told { byte } else { byte | 0x80 });
        None
    }
}

impl Weather {
    fn new(has_damp: bool) -> Weather {
        let mut own = Meter {
            has_damp,
            world: [25.0, 1013.25, 45.0],
            noise: Noise::new(280),
            strap: false,
            set: [0; 4],
            damp: 0,
            raw: [0.0; 3],
            read: [0.0; 3],
            old: None,
            begun: None,
            is_up: false,
            at: 0,
            is_told: false,
            reads: false,
        };
        own.reset();
        Weather { own, wire: Wire::default(), bus: Bus::default(), is_bus: false }
    }
}

impl Act for Weather {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn power(&mut self, _now: f64, is_on: bool, out: &mut Vec<Change>) {
        out.extend([SDA, 2].map(|pin| Change { pin, to: Drive::Off, after: 0.0 }));
        self.own.reset();
        self.own.is_up = is_on;
        (self.bus, self.is_bus) = (Bus::default(), false);
        self.wire.reset();
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        const GIVES: Option<usize> = Some(2);
        if pin == 3 {
            self.is_bus |= !is_high && self.own.is_up;
            self.bus.select(now, !is_high, GIVES, &mut self.own, out);
        }
        match pin {
            SDA if self.is_bus => self.bus.data(is_high),
            SCL if self.is_bus => self.bus.clock(now, is_high, GIVES, &mut self.own, out),
            SDA => {
                self.bus.data(is_high);
                self.wire.data(now, is_high, SDA, &mut self.own, out);
            }
            SCL => self.wire.clock(now, is_high, SDA, &mut self.own, out),
            2 if !self.is_bus => self.own.strap = is_high,
            _ => {}
        }
    }

    fn addresses(&self) -> Vec<u8> {
        if self.is_bus { Vec::new() } else { all_addresses(&self.own) }
    }

    fn feels(&self) -> Vec<Feel> {
        let [t, p, h] = self.own.world;
        let press = Feel { name: "Pressure", unit: "hPa", least: 300.0, most: 1100.0, value: p };
        let mut all = vec![warmth(t, -40.0, 85.0), press];
        all.extend(self.own.has_damp.then(|| damp(h)));
        all
    }

    fn feel(&mut self, which: usize, value: f64) {
        self.own.world[which] = value;
    }
}

// LM75 and its like.

#[derive(Clone, Debug)]
struct Warmth {
    /// The steps of its converter, in parts of a degree, and the time that it takes.
    steps: f64,
    takes: f64,
    /// A TMP102 has two bytes to set it, and a lower step.
    is_tmp102: bool,
    has_choice: bool,
    straps: u8,
    warm: f64,
    noise: Noise,
    pointer: u8,
    told: u8,
    set: [u8; 2],
    /// The limits, in 256ths of a degree: the lower one and the upper one.
    limits: [i16; 2],
    now: i16,
    next: f64,
    is_alarm: bool,
    beyond: u8,
    shown: bool,
}

impl Warmth {
    fn new(name: &str) -> Warmth {
        let is = |names: &[&str]| names.iter().any(|n| name.to_uppercase().contains(n));
        let is_tmp102 = is(&["TMP102"]);
        // Those of 11 bits, those of 12, those that can choose, and the first ones with 9.
        let steps = match () {
            () if is(&["LM75A", "LM75B", "PCT2075", "CT75"]) => 8.0,
            () if is_tmp102 || is(&["TMP1075"]) => 16.0,
            () => 2.0,
        };
        let mut new = Warmth {
            steps,
            takes: if is_tmp102 { 0.25 } else { 0.1 },
            is_tmp102,
            has_choice: is(&["TMP75", "TMP175", "DS1775", "TCN75A", "STLM75"]),
            straps: 0,
            warm: 25.0,
            noise: Noise::new(75),
            pointer: 0,
            told: 0,
            set: [0; 2],
            limits: [75 << 8, 80 << 8],
            now: 0,
            next: f64::INFINITY,
            is_alarm: false,
            beyond: 0,
            shown: false,
        };
        new.forget();
        new
    }

    fn forget(&mut self) {
        self.set = if self.is_tmp102 { [0x60, 0xA0] } else { [0, 0] };
        (self.limits, self.now, self.pointer) = ([75 << 8, 80 << 8], 0, 0);
        (self.is_alarm, self.beyond, self.next) = (false, 0, f64::INFINITY);
    }

    fn steps(&self) -> f64 {
        match self.has_choice {
            true => f64::from(2 << (self.set[0] >> 5 & 3)),
            false => self.steps,
        }
    }

    fn measure(&mut self) {
        let steps = self.steps();
        let felt = self.warm.clamp(-55.0, 127.9) + 0.03 * self.noise.next();
        self.now = ((felt * steps).floor() * (256.0 / steps)) as i16;
        let is_beyond = if self.is_alarm { self.now < self.limits[0] } else { self.now >= self.limits[1] };
        let wanted = [1, 2, 4, 6][usize::from(self.set[0] >> 3 & 3)];
        self.beyond = if is_beyond { self.beyond + 1 } else { 0 };
        if self.beyond >= wanted {
            (self.is_alarm, self.beyond) = (!self.is_alarm, 0);
        }
    }

    fn show(&mut self, out: &mut Vec<Change>) {
        // Low is the alarm, unless it is told otherwise. It only pulls down.
        let is_low = self.is_alarm != (self.set[0] & 4 != 0) && self.next.is_finite();
        if self.shown != is_low {
            self.shown = is_low;
            let to = if is_low { Drive::Low } else { Drive::Off };
            out.push(Change { pin: 5, to, after: 0.0 });
        }
    }
}

impl Talks for Warmth {
    fn answers(&self, _now: f64, address: u8) -> bool {
        address == 0x48 | self.straps
    }

    fn begins(&mut self, _now: f64, _address: u8, reads: bool) {
        self.told = u8::from(reads);
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        let told = self.told;
        self.told = told.saturating_add(1);
        let part = |old: i16, high: bool| {
            let [a, b] = old.to_be_bytes();
            i16::from_be_bytes(if high { [byte, b] } else { [a, byte & 0xF0] })
        };
        match (told, self.pointer) {
            (0, _) => self.pointer = byte & 3,
            (1, 1) => {
                let was_asleep = self.set[0] & 1 != 0;
                self.set[0] = if self.is_tmp102 { byte & 0x9F | 0x60 } else { byte };
                let is_asleep = byte & 1 != 0;
                if is_asleep {
                    // It may be asked for a single measurement.
                    self.next = if byte & 0x80 != 0 { now + 0.026 } else { f64::INFINITY };
                } else if was_asleep {
                    self.next = now + self.takes;
                }
            }
            (2, 1) if self.is_tmp102 => {
                self.set[1] = byte & 0xD0 | 0x20;
                self.takes = [4.0, 1.0, 0.25, 0.125][usize::from(byte >> 6)];
            }
            (1 | 2, 2 | 3) => {
                let own = &mut self.limits[usize::from(self.pointer - 2)];
                *own = part(*own, told == 1);
            }
            _ => {}
        }
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        let k = usize::from(self.told + 1) % 2;
        self.told ^= 1;
        match self.pointer {
            0 => self.now.to_be_bytes()[k],
            1 if self.is_tmp102 => self.set[k],
            1 => self.set[0],
            p => self.limits[usize::from(p - 2)].to_be_bytes()[k],
        }
    }
}

impl Slave for Warmth {
    fn power(&mut self, now: f64, is_on: bool) {
        self.forget();
        if is_on {
            self.next = now + if self.is_tmp102 { 0.026 } else { self.takes };
        }
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        if (2..=4).contains(&pin) {
            let bit = 1 << (pin - 2);
            self.straps = self.straps & !bit | if is_high { bit } else { 0 };
        }
    }

    fn shows(&mut self, _now: f64, out: &mut Vec<Change>) {
        self.show(out);
    }

    fn due(&self) -> f64 {
        self.next
    }

    fn wake(&mut self, now: f64, out: &mut Vec<Change>) {
        self.measure();
        self.next = if self.set[0] & 1 != 0 { f64::INFINITY } else { now + self.takes };
        self.show(out);
    }

    fn feels(&self) -> Vec<Feel> {
        vec![warmth(self.warm, -55.0, 125.0)]
    }

    fn feel(&mut self, _which: usize, value: f64) {
        self.warm = value;
    }
}

// MCP9808.

#[derive(Clone, Debug)]
struct Exact {
    pointer: u8,
    told: u8,
    regs: [u16; 9],
    straps: u8,
    warm: f64,
    noise: Noise,
}

impl Talks for Exact {
    fn answers(&self, _now: f64, address: u8) -> bool {
        address == 0x18 | self.straps
    }

    fn begins(&mut self, _now: f64, _address: u8, reads: bool) {
        self.told = u8::from(reads);
    }

    fn takes(&mut self, _now: f64, byte: u8) -> bool {
        let told = self.told;
        self.told = told.saturating_add(1);
        let own = usize::from(self.pointer);
        match (told, own) {
            (0, _) => self.pointer = byte & 15,
            (1, 1..=4) => self.regs[own] = self.regs[own] & 0xFF | u16::from(byte) << 8,
            (2, 1..=4) => self.regs[own] = self.regs[own] & 0xFF00 | u16::from(byte),
            (1, 8) => self.regs[8] = u16::from(byte & 3),
            _ => {}
        }
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        let k = usize::from(self.told + 1) % 2;
        self.told ^= 1;
        if self.pointer == 5 && k == 0 && self.regs[1] & 0x100 == 0 {
            let steps = f64::from(2 << self.regs[8]);
            let sixteenths =
                ((self.warm + 0.02 * self.noise.next()) * steps).round() * (16.0 / steps);
            let word = (sixteenths as i32 & 0x1FFF) as u16;
            let limit = |r: u16| f64::from((r << 3) as i16) / 8.0;
            let is_over = [
                sixteenths < limit(self.regs[3]),
                sixteenths > limit(self.regs[2]),
                sixteenths >= limit(self.regs[4]),
            ];
            let flags = (0..3).map(|i| u16::from(is_over[i]) << (13 + i)).sum::<u16>();
            self.regs[5] = word | flags;
        }
        match self.pointer {
            6 => 0x0054_u16.to_be_bytes()[k],
            7 => 0x0400_u16.to_be_bytes()[k],
            8 => self.regs[8] as u8,
            p if p < 8 => self.regs[usize::from(p)].to_be_bytes()[k],
            _ => 0,
        }
    }
}

impl Slave for Exact {
    fn power(&mut self, _now: f64, _is_on: bool) {
        (self.regs, self.pointer) = ([0; 9], 0);
        self.regs[8] = 3;
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        if (2..=4).contains(&pin) {
            let bit = 1 << (pin - 2);
            self.straps = self.straps & !bit | if is_high { bit } else { 0 };
        }
    }

    fn feels(&self) -> Vec<Feel> {
        vec![warmth(self.warm, -40.0, 125.0)]
    }

    fn feel(&mut self, _which: usize, value: f64) {
        self.warm = value;
    }
}

// Those of Sensirion and their like, which send a check behind each word.

fn check(bytes: &[u8], start: u8) -> u8 {
    bytes.iter().fold(start, |sum, b| {
        (0..8).fold(sum ^ b, |c, _| if c & 0x80 != 0 { c << 1 ^ 0x31 } else { c << 1 })
    })
}

/// Temperature and humidity, and what is to be sent.
#[derive(Clone, Debug)]
struct Climate {
    warm: f64,
    damp: f64,
    noise: Noise,
    ready: f64,
    out: Vec<u8>,
    sent: usize,
}

impl Climate {
    fn new(seed: u64) -> Climate {
        let noise = Noise::new(seed);
        Climate { warm: 25.0, damp: 45.0, noise, ready: 0.0, out: Vec::new(), sent: 0 }
    }

    /// As parts of a whole, with the noise of a good measurement.
    fn parts(&mut self, from: f64, over: f64) -> [f64; 2] {
        let warm = self.warm + 0.02 * self.noise.next();
        let damp = self.damp + 0.05 * self.noise.next();
        [((warm - from) / over).clamp(0.0, 1.0), (damp / 100.0).clamp(0.0, 1.0)]
    }

    fn feels(&self) -> Vec<Feel> {
        vec![warmth(self.warm, -40.0, 125.0), damp(self.damp)]
    }

    fn feel(&mut self, which: usize, value: f64) {
        *[&mut self.warm, &mut self.damp][which] = value;
    }

    fn next(&mut self) -> u8 {
        self.sent += 1;
        self.out.get(self.sent - 1).copied().unwrap_or(0xFF)
    }
}

#[derive(Clone, Debug)]
struct Damp {
    air: Climate,
    strap: bool,
    heats: bool,
    was_reset: bool,
    command: u16,
    told: u8,
    /// How often a second it measures by itself, and since when.
    each: Option<(f64, f64)>,
    /// It was told to hold the clock until it is ready. Here it is ready at once then.
    holds: bool,
}

impl Damp {
    fn new() -> Damp {
        Damp {
            air: Climate::new(31),
            strap: false,
            heats: false,
            was_reset: true,
            command: 0,
            told: 0,
            each: None,
            holds: false,
        }
    }

    fn measure(&mut self) {
        // Its heater adds a few degrees.
        let old = self.air.warm;
        self.air.warm += if self.heats { 3.0 } else { 0.0 };
        let [t, h] = self.air.parts(-45.0, 175.0).map(|p| ((p * 65535.0).round() as u16).to_be_bytes());
        self.air.warm = old;
        self.air.out = [t[0], t[1], check(&t, 0xFF), h[0], h[1], check(&h, 0xFF)].to_vec();
        self.air.sent = 0;
    }

    fn obey(&mut self, now: f64) {
        let c = self.command;
        // Fine, middle and rough, as is typical.
        let takes = |k: u16| [12.5e-3, 4.5e-3, 2.5e-3][usize::from(k)];
        let one = match c {
            0x2400 | 0x2C06 => Some(0),
            0x240B | 0x2C0D => Some(1),
            0x2416 | 0x2C10 => Some(2),
            _ => None,
        };
        if let Some(k) = one {
            self.measure();
            self.air.ready = now + takes(k);
            self.holds = c >> 8 == 0x2C;
        }
        match c {
            0x30A2 => {
                (self.heats, self.each, self.was_reset) = (false, None, true);
                self.air.ready = now + 1e-3;
            }
            0x306D => self.heats = true,
            0x3066 => self.heats = false,
            0x3041 => self.was_reset = false,
            0x3093 => self.each = None,
            0xF32D => {
                let word = (u16::from(self.heats) << 13 | u16::from(self.was_reset) << 4).to_be_bytes();
                self.air.out = vec![word[0], word[1], check(&word, 0xFF)];
                self.air.sent = 0;
            }
            _ => {
                let rate = match c >> 8 {
                    0x20 => 0.5,
                    0x21 => 1.0,
                    0x22 => 2.0,
                    0x23 => 4.0,
                    0x27 => 10.0,
                    _ => return,
                };
                self.each = Some((rate, now + 12.5e-3));
            }
        }
    }
}

impl Talks for Damp {
    fn answers(&self, now: f64, address: u8) -> bool {
        address == 0x44 | u8::from(self.strap) && (now >= self.air.ready || self.holds)
    }

    fn begins(&mut self, now: f64, _address: u8, reads: bool) {
        self.told = 0;
        if reads && self.command == 0xE000
            && let Some((rate, next)) = &mut self.each
            && now >= *next
        {
            *next += (((now - *next) * *rate).floor() + 1.0) / *rate;
            self.measure();
            self.air.ready = now;
        }
        self.air.sent = 0;
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        self.command = self.command << 8 | u16::from(byte);
        self.told += 1;
        if self.told == 2 {
            self.air.out.clear();
            self.obey(now);
        }
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        self.air.next()
    }
}

impl Slave for Damp {
    fn power(&mut self, now: f64, _is_on: bool) {
        let (warm, damp, strap) = (self.air.warm, self.air.damp, self.strap);
        *self = Damp::new();
        (self.air.warm, self.air.damp, self.strap) = (warm, damp, strap);
        self.air.ready = now + 0.5e-3;
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        if pin == 2 {
            self.strap = is_high;
        }
    }

    fn feels(&self) -> Vec<Feel> {
        self.air.feels()
    }

    fn feel(&mut self, which: usize, value: f64) {
        self.air.feel(which, value);
    }
}

#[derive(Clone, Debug)]
struct Second {
    air: Climate,
    is_si: bool,
    set: u8,
    command: u8,
}

impl Second {
    fn new(name: &str) -> Second {
        Second { air: Climate::new(21), is_si: name.to_uppercase().contains("SI70"), set: 0x3A, command: 0 }
    }
}

impl Talks for Second {
    fn answers(&self, now: f64, address: u8) -> bool {
        // It doesn't answer while it measures.
        address == 0x40 && now >= self.air.ready
    }

    fn begins(&mut self, _now: f64, _address: u8, reads: bool) {
        self.air.sent = 0;
        if !reads {
            self.command = 0;
        }
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        if self.command == 0xE6 {
            self.set = self.set & 0x38 | byte & 0xC5;
            return true;
        }
        self.command = byte;
        let [t, _] = self.air.parts(-46.85, 175.72);
        let h = (self.air.damp + 0.05 * self.air.noise.next() + 6.0) / 125.0;
        let word = |part: f64| ((part.clamp(0.0, 1.0) * 65536.0).min(65535.0) as u16 & !3).to_be_bytes();
        let (word, takes) = match byte {
            0xE3 | 0xF3 => (word(t), if self.is_si { 7e-3 } else { 44e-3 }),
            0xE5 | 0xF5 => {
                let [a, b] = word(h);
                ([a, b | if self.is_si { 0 } else { 2 }], if self.is_si { 17e-3 } else { 14e-3 })
            }
            0xE0 => (word(t), 0.0),
            0xE7 => {
                self.air.out = vec![self.set];
                return true;
            }
            0xFE => {
                self.set = 0x3A;
                self.air.ready = now + 5e-3;
                return true;
            }
            _ => return byte == 0xE6,
        };
        self.air.out = vec![word[0], word[1], check(&word, 0)];
        self.air.ready = now + takes;
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        self.air.next()
    }
}

impl Slave for Second {
    fn power(&mut self, now: f64, _is_on: bool) {
        (self.set, self.air.ready, self.command) = (0x3A, now + 15e-3, 0);
        self.air.out.clear();
    }

    fn feels(&self) -> Vec<Feel> {
        self.air.feels()
    }

    fn feel(&mut self, which: usize, value: f64) {
        self.air.feel(which, value);
    }
}

#[derive(Clone, Debug)]
struct Third {
    air: Climate,
    /// The older one has to be told to use what its maker measured.
    is_old: bool,
    is_ready: bool,
    heard: Vec<u8>,
}

impl Third {
    fn new(name: &str) -> Third {
        let is_old = name.to_uppercase().contains("AHT10");
        Third { air: Climate::new(20), is_old, is_ready: !is_old, heard: Vec::new() }
    }

    fn state(&self, now: f64) -> u8 {
        u8::from(now < self.air.ready) << 7 | u8::from(self.is_ready) << 3 | 0x10
    }
}

impl Talks for Third {
    fn answers(&self, _now: f64, address: u8) -> bool {
        address == 0x38
    }

    fn begins(&mut self, now: f64, _address: u8, reads: bool) {
        self.heard.clear();
        self.air.sent = 0;
        if !reads {
            return;
        }
        let state = self.state(now);
        match self.air.out.first_mut() {
            Some(first) => *first = state,
            None => self.air.out = vec![state],
        }
        if self.air.out.len() == 7 {
            self.air.out[6] = check(&self.air.out[..6], 0xFF);
        }
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        self.heard.push(byte);
        match self.heard[..] {
            [0xBE | 0xE1, 0x08, 0x00] => self.is_ready = true,
            [0xBA] => (self.is_ready, self.air.out) = (!self.is_old, Vec::new()),
            [0xAC, 0x33, _] => {
                let [t, h] = self.air.parts(-50.0, 200.0).map(|p| (p * 1_048_576.0).min(1_048_575.0) as u64);
                let all = (h << 20 | t).to_be_bytes();
                self.air.out = [&[0], &all[3..], &[0]].concat();
                self.air.ready = now + 75e-3;
            }
            _ => {}
        }
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        self.air.next()
    }
}

impl Slave for Third {
    fn power(&mut self, _now: f64, _is_on: bool) {
        (self.is_ready, self.air.ready) = (!self.is_old, 0.0);
        self.air.out.clear();
    }

    fn feels(&self) -> Vec<Feel> {
        self.air.feels()
    }

    fn feel(&mut self, which: usize, value: f64) {
        self.air.feel(which, value);
    }
}

// BH1750.

#[derive(Clone, Debug)]
struct Bright {
    lux: f64,
    noise: Noise,
    strap: bool,
    is_awake: bool,
    /// How long it looks, as a number of which 69 is usual.
    looks: u8,
    mode: u8,
    begun: f64,
    word: u16,
    sent: u8,
}

impl Bright {
    fn new() -> Bright {
        let noise = Noise::new(1750);
        Bright { lux: 300.0, noise, strap: false, is_awake: false, looks: 69, mode: 0, begun: 0.0, word: 0, sent: 0 }
    }

    fn catch_up(&mut self, now: f64) {
        let is_rough = self.mode & 3 == 3;
        let takes = if is_rough { 16e-3 } else { 120e-3 } * f64::from(self.looks) / 69.0;
        if self.mode == 0 || now < self.begun + takes {
            return;
        }
        let fine = if self.mode & 3 == 1 { 2.0 } else { 1.0 };
        let count = self.lux * 1.2 * fine * f64::from(self.looks) / 69.0;
        let count = count + 0.3 * self.noise.next();
        // The rough one leaves out the last two bits.
        self.word = count.round().clamp(0.0, 65535.0) as u16 & if is_rough { !3 } else { !0 };
        self.begun += ((now - self.begun) / takes).floor() * takes;
        if self.mode & 0x20 != 0 {
            (self.mode, self.is_awake) = (0, false);
        }
    }
}

impl Talks for Bright {
    fn answers(&self, _now: f64, address: u8) -> bool {
        address == if self.strap { 0x5C } else { 0x23 }
    }

    fn begins(&mut self, now: f64, _address: u8, _reads: bool) {
        self.catch_up(now);
        self.sent = 0;
    }

    fn takes(&mut self, now: f64, byte: u8) -> bool {
        match byte {
            0x00 => (self.is_awake, self.mode) = (false, 0),
            0x01 => self.is_awake = true,
            0x07 if self.is_awake => self.word = 0,
            0x10 | 0x11 | 0x13 | 0x20 | 0x21 | 0x23 => {
                (self.is_awake, self.mode, self.begun) = (true, byte, now);
            }
            0x40..=0x47 => self.looks = self.looks & 0x1F | byte << 5,
            0x60..=0x7F => self.looks = (self.looks & 0xE0 | byte & 0x1F).clamp(31, 254),
            _ => {}
        }
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        self.sent ^= 1;
        self.word.to_be_bytes()[usize::from(self.sent ^ 1)]
    }
}

impl Slave for Bright {
    fn power(&mut self, _now: f64, _is_on: bool) {
        (self.is_awake, self.looks, self.mode, self.word) = (false, 69, 0, 0);
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        match pin {
            2 => self.strap = is_high,
            3 if !is_high => self.power(now, true),
            _ => {}
        }
    }

    fn feels(&self) -> Vec<Feel> {
        vec![Feel { name: "Light", unit: "lx", least: 0.0, most: 50_000.0, value: self.lux }]
    }

    fn feel(&mut self, _which: usize, value: f64) {
        self.lux = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slave::tests::Line;

    fn near(a: f64, b: f64, by: f64) {
        assert!((a - b).abs() < by, "{a} instead of {b}");
    }

    /// As the maker's own program calculates, in whole numbers (data sheet, 4.2.3).
    fn weather(line: &mut Line) -> [f64; 3] {
        let trims = line.read(0x76, &[0x88], 24);
        let word = |k: usize| i64::from(i16::from_le_bytes([trims[2 * k], trims[2 * k + 1]]));
        let plain = |k: usize| word(k) & 0xFFFF;
        let raw: Vec<i64> = line.read(0x76, &[0xF7], 8).into_iter().map(i64::from).collect();
        let press = raw[0] << 12 | raw[1] << 4 | raw[2] >> 4;
        let warm = raw[3] << 12 | raw[4] << 4 | raw[5] >> 4;
        let a = (((warm >> 3) - (plain(0) << 1)) * word(1)) >> 11;
        let b = (warm >> 4) - plain(0);
        let fine = a + ((((b * b) >> 12) * word(2)) >> 14);
        let mut x = fine - 128_000;
        let mut y = x * x * word(8);
        y += (x * word(7)) << 17;
        y += word(6) << 35;
        x = ((x * x * word(5)) >> 8) + ((x * word(4)) << 12);
        x = (((1 << 47) + x) * plain(3)) >> 33;
        let mut p = 1_048_576 - press;
        p = (((p << 31) - y) * 3125) / x;
        x = (word(11) * (p >> 13) * (p >> 13)) >> 25;
        y = (word(10) * p) >> 19;
        p = ((p + x + y) >> 8) + (word(9) << 4);
        let t = |k: u8, line: &mut Line| i64::from(line.read(0x76, &[k], 1)[0]);
        let more: Vec<i64> = [0xA1, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7].map(|k| t(k, line)).into();
        let (h4, h5) = (more[4] << 4 | more[5] & 15, more[6] << 4 | more[5] >> 4);
        let v = fine - 76_800;
        let damp = raw[6] << 8 | raw[7];
        let mut h = (((damp << 14) - (h4 << 20) - h5 * v) + 16384) >> 15;
        h *= (((((((v * more[7]) >> 10) * (((v * more[3]) >> 11) + 32768)) >> 10) + 2_097_152)
            * (more[1] | more[2] << 8))
            + 8192)
            >> 14;
        h -= ((((h >> 15) * (h >> 15)) >> 7) * more[0]) >> 4;
        let warm = ((fine * 5 + 128) >> 8) as f64 / 100.0;
        [warm, p as f64 / 25600.0, h as f64 / 4_194_304.0]
    }

    #[test]
    fn weather_comes_back_through_the_makers_formulas() {
        let mut line = Line::new("BME280");
        assert_eq!(line.read(0x76, &[0xD0], 1), [0x60]);
        // Everything 16 times, without pause.
        line.write(0x76, &[0xF2, 5, 0xF5, 0, 0xF4, 0xB7]);
        for wanted in [[22.0, 1013.25, 45.0], [-20.0, 750.0, 10.0], [60.0, 1080.0, 90.0]] {
            (0..3).for_each(|k| line.chip.feel(k, wanted[k]));
            line.rests(0.3);
            let [warm, press, damp] = weather(&mut line);
            near(warm, wanted[0], 0.05);
            near(press, wanted[1], 0.1);
            near(damp, wanted[2], 0.3);
        }
        // Asleep, it keeps the last ones.
        line.write(0x76, &[0xF4, 0xB4]);
        line.chip.feel(0, 0.0);
        line.rests(0.3);
        near(weather(&mut line)[0], 60.0, 0.05);
    }

    #[test]
    fn weather_is_busy_as_long_as_the_data_sheet_says() {
        let mut line = Line::new("BME280");
        // Once each: 8 ms as is typical.
        line.write(0x76, &[0xF2, 1, 0xF4, 0x25]);
        let begun = line.now;
        while line.read(0x76, &[0xF3], 1)[0] & 8 != 0 {}
        near(line.now - begun, 8e-3, 0.7e-3);
        assert_eq!(line.read(0x76, &[0xF4], 1), [0x24], "it sleeps again");
    }

    #[test]
    fn warmth_in_its_steps_and_its_alarm() {
        let mut line = Line::new("LM75BD");
        line.edge(2, true);
        line.chip.feel(0, 30.3);
        line.rests(0.3);
        let raw = line.read(0x49, &[0], 2);
        let felt = f64::from(i16::from_be_bytes([raw[0], raw[1]])) / 256.0;
        near(felt, 30.3, 0.25);
        assert_eq!(line.drive(5), Drive::Off);
        line.chip.feel(0, 81.0);
        line.rests(0.3);
        assert_eq!(line.drive(5), Drive::Low);
        line.chip.feel(0, 77.0);
        line.rests(0.3);
        assert_eq!(line.drive(5), Drive::Low, "not until it is below 75 °C");
        line.chip.feel(0, 74.0);
        line.rests(0.3);
        assert_eq!(line.drive(5), Drive::Off);
        let mut exact = Line::new("MCP9808");
        exact.chip.feel(0, -10.5);
        let raw = exact.read(0x18, &[5], 2);
        let word = i16::from_be_bytes([raw[0] << 3 | raw[1] >> 5, raw[1] << 3]);
        near(f64::from(word) / 128.0, -10.5, 0.15);
    }

    #[test]
    fn checks_are_right() {
        // The example of the data sheet.
        assert_eq!(check(&[0xBE, 0xEF], 0xFF), 0x92);
        let mut line = Line::new("SHT31-DIS");
        line.write(0x44, &[0x24, 0x00]);
        line.rests(0.02);
        let raw = line.read(0x44, &[], 6);
        assert_eq!(check(&raw[..2], 0xFF), raw[2]);
        let part = |k: usize| f64::from(u16::from_be_bytes([raw[k], raw[k + 1]])) / 65535.0;
        near(part(0) * 175.0 - 45.0, 25.0, 0.1);
        near(part(3) * 100.0, 45.0, 0.3);
    }

    #[test]
    fn others_give_theirs() {
        let mut line = Line::new("AHT20");
        line.write(0x38, &[0xAC, 0x33, 0]);
        assert_eq!(line.read(0x38, &[], 1)[0] & 0x80, 0x80);
        line.rests(0.08);
        let raw = line.read(0x38, &[], 7);
        let own = raw.iter().map(|b| u32::from(*b)).collect::<Vec<_>>();
        let damp = own[1] << 12 | own[2] << 4 | own[3] >> 4;
        let warm = (own[3] & 15) << 16 | own[4] << 8 | own[5];
        near(f64::from(damp) / 1_048_576.0 * 100.0, 45.0, 0.3);
        near(f64::from(warm) / 1_048_576.0 * 200.0 - 50.0, 25.0, 0.1);
        assert_eq!((raw[0], raw[6]), (0x18, check(&raw[..6], 0xFF)));

        let mut line = Line::new("BH1750FVI");
        line.write(0x23, &[0x10]);
        line.rests(0.2);
        let raw = line.read(0x23, &[], 2);
        near(f64::from(u16::from_be_bytes([raw[0], raw[1]])) / 1.2, 300.0, 1.5);

        let mut line = Line::new("Si7021-A20");
        line.write(0x40, &[0xF5]);
        line.rests(0.03);
        let raw = line.read(0x40, &[], 2);
        near(f64::from(u16::from_be_bytes([raw[0], raw[1]])) * 125.0 / 65536.0 - 6.0, 45.0, 0.3);
    }
}
