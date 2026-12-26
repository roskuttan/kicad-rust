//! Clocks that go on with a battery: DS3231, DS1307, PCF8563 and their like.

use crate::noise::Noise;
use crate::slave::{Pointer, Registers, Slave, on};
use crate::{Change, Drive, Feel, Model, PLAIN, Talks};

pub const MODELS: &[Model] = &[
    Model {
        names: &["DS3231", "DS3232", "ZS-042"],
        pins: &["SDA", "SCL", "INT/SQW|SQW|INT|SQW/INT|~{INT}/SQW", "32KHZ|32K", "VBAT|BAT", "RST"],
        numbers: &[(16, &[15, 16, 3, 1, 14, 4]), (8, &[7, 8, 3, 1, 6, 4]), (6, &[4, 3, 2, 1, 0, 0])],
        listens: &[1, 4],
        least: 2.3,
        make: |name| on(Watch::new(Kind::Exact { has_ram: name.contains("3232") })),
        ..PLAIN
    },
    Model {
        names: &["DS1307", "DS1338"],
        pins: &["SDA", "SCL", "SQW/OUT|SQW|OUT|SQWE|SOUT", "-", "VBAT|BAT", "-"],
        numbers: &[(8, &[5, 6, 7, 0, 3, 0])],
        listens: &[1, 4],
        least: 2.7,
        make: |_| on(Watch::new(Kind::Plain)),
        ..PLAIN
    },
    Model {
        names: &["PCF8563", "BM8563", "HYM8563"],
        pins: &["SDA", "SCL", "INT", "CLKOUT|CLKO", "-", "-"],
        numbers: &[(8, &[5, 6, 3, 7, 0, 0])],
        listens: &[1, 4],
        least: 1.0,
        make: |_| on(Watch::new(Kind::Timer)),
        ..PLAIN
    },
];

const ALARM: usize = 2;
const WAVE: usize = 3;
const BATTERY: usize = 4;
const RESET: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// DS3231. The DS3232 has memory too.
    Exact { has_ram: bool },
    /// DS1307.
    Plain,
    /// PCF8563.
    Timer,
}

fn from_coded(byte: u8) -> u8 {
    (byte >> 4) * 10 + (byte & 15)
}

fn coded(value: u8) -> u8 {
    value / 10 << 4 | value % 10
}

/// Date and time. Hours go from 0 to 23.
#[derive(Clone, Copy, Debug)]
struct Calendar {
    second: u8,
    minute: u8,
    hour: u8,
    weekday: u8,
    day: u8,
    month: u8,
    year: u8,
    /// Changes with each hundred years.
    century: bool,
}

impl Calendar {
    fn days(&self) -> u8 {
        match self.month {
            4 | 6 | 9 | 11 => 30,
            2 => 28 + u8::from(self.year.is_multiple_of(4)),
            _ => 31,
        }
    }

    /// A second later. Weekdays go from `first` on.
    fn step(&mut self, first: u8) {
        self.second += 1;
        if self.second < 60 {
            return;
        }
        (self.second, self.minute) = (0, self.minute + 1);
        if self.minute < 60 {
            return;
        }
        (self.minute, self.hour) = (0, self.hour + 1);
        if self.hour < 24 {
            return;
        }
        self.hour = 0;
        self.weekday = if self.weekday >= first + 6 { first } else { self.weekday + 1 };
        self.day += 1;
        if self.day <= self.days() {
            return;
        }
        (self.day, self.month) = (1, self.month + 1);
        if self.month <= 12 {
            return;
        }
        (self.month, self.year) = (1, self.year + 1);
        if self.year == 100 {
            (self.year, self.century) = (0, !self.century);
        }
    }
}

#[derive(Clone, Debug)]
struct Watch {
    kind: Kind,
    time: Calendar,
    /// As it was when a talk began.
    read: Calendar,
    /// When the second began that is now, and whether time goes on.
    begun: f64,
    goes: bool,
    shows_noon: bool,
    /// All other registers.
    regs: [u8; 256],
    pointer: Pointer,
    /// When its countdown is at the next step.
    counts: f64,
    left: u8,
    has_power: bool,
    has_battery: bool,
    /// Whether it lost all power before.
    is_empty: bool,
    resets_until: f64,
    /// The last moment at which it looked at its pins.
    woken: f64,
    warm: f64,
    felt: f64,
    noise: Noise,
    used: [bool; 6],
    shown: [Drive; 6],
}

impl Watch {
    fn new(kind: Kind) -> Watch {
        let start = Calendar {
            second: 0,
            minute: 0,
            hour: 0,
            weekday: 1,
            day: 1,
            month: 1,
            year: 0,
            century: false,
        };
        Watch {
            kind,
            time: start,
            read: start,
            begun: 0.0,
            goes: true,
            shows_noon: false,
            regs: [0; 256],
            pointer: Pointer::default(),
            counts: f64::INFINITY,
            left: 0,
            has_power: false,
            has_battery: false,
            is_empty: true,
            resets_until: 0.0,
            woken: 0.0,
            warm: 25.0,
            felt: 25.0,
            noise: Noise::new(3231),
            used: [true; 6],
            shown: [Drive::Off; 6],
        }
    }

    fn first_weekday(&self) -> u8 {
        u8::from(self.kind != Kind::Timer)
    }

    /// Everything as it is after the first power.
    fn forget(&mut self, now: f64) {
        let fresh = Watch::new(self.kind);
        *self = Watch {
            has_power: self.has_power,
            has_battery: self.has_battery,
            warm: self.warm,
            felt: self.warm,
            noise: self.noise,
            used: self.used,
            shown: self.shown,
            begun: now,
            ..fresh
        };
        match self.kind {
            Kind::Exact { .. } => (self.regs[0x0E], self.regs[0x0F]) = (0x1C, 0x88),
            Kind::Plain => (self.goes, self.regs[7]) = (false, 3),
            Kind::Timer => {
                (self.regs[2], self.regs[0x0D], self.time.weekday) = (0x80, 0x80, 6);
                self.regs[9..=0x0C].fill(0x80);
            }
        }
    }

    /// The registers of the time as they are read, from the seconds on.
    fn shown_time(&self, time: &Calendar) -> [u8; 7] {
        let hour = match self.shows_noon {
            true => {
                0x40 | u8::from(time.hour >= 12) << 5 | coded((time.hour + 11) % 12 + 1)
            }
            false => coded(time.hour),
        };
        let month = coded(time.month) | u8::from(time.century) << 7;
        let [day, year] = [time.day, time.year].map(coded);
        let (second, minute) = (coded(time.second), coded(time.minute));
        match self.kind {
            Kind::Exact { .. } => [second, minute, hour, time.weekday, day, month, year],
            Kind::Plain => {
                let halts = u8::from(!self.goes) << 7;
                [second | halts, minute, hour, time.weekday, day, month & 0x1F, year]
            }
            Kind::Timer => [second | self.regs[2] & 0x80, minute, hour, day, time.weekday, month, year],
        }
    }

    fn set_time(&mut self, now: f64, k: u8, byte: u8) {
        let k = match (self.kind, k) {
            (Kind::Timer, 3) => 4,
            (Kind::Timer, 4) => 3,
            _ => k,
        };
        let time = &mut self.time;
        match k {
            0 => {
                time.second = from_coded(byte & 0x7F) % 60;
                self.begun = now;
                match self.kind {
                    Kind::Plain => self.goes = byte & 0x80 == 0,
                    Kind::Timer => self.regs[2] = byte & 0x80,
                    Kind::Exact { .. } => {}
                }
            }
            1 => time.minute = from_coded(byte & 0x7F) % 60,
            2 => {
                self.shows_noon = byte & 0x40 != 0 && self.kind != Kind::Timer;
                time.hour = match self.shows_noon {
                    true => from_coded(byte & 0x1F) % 12 + if byte & 0x20 != 0 { 12 } else { 0 },
                    false => from_coded(byte & 0x3F) % 24,
                };
            }
            3 => time.weekday = byte & 7,
            4 => time.day = from_coded(byte & 0x3F).max(1),
            5 => {
                time.month = from_coded(byte & 0x1F).max(1);
                time.century = byte & 0x80 != 0 && self.kind != Kind::Plain;
            }
            _ => time.year = from_coded(byte) % 100,
        }
    }

    /// Whether what is told of an alarm is the time now.
    fn rings(&self) -> [bool; 2] {
        let time = self.shown_time(&self.time);
        let fits = |alarm: u8, own: u8| alarm & 0x80 != 0 || alarm & 0x7F == own & 0x7F;
        let regs = &self.regs;
        let day = |alarm: u8| {
            let own = if alarm & 0x40 != 0 { time[3] | 0x40 } else { time[4] };
            fits(alarm, own)
        };
        match self.kind {
            Kind::Exact { .. } => {
                let first = (0..3).all(|k| fits(regs[7 + k], time[k])) && day(regs[0x0A]);
                let second = time[0] == 0 && (0..2).all(|k| fits(regs[0x0B + k], time[1 + k]));
                [first, second && day(regs[0x0D])]
            }
            Kind::Plain => [false; 2],
            Kind::Timer => {
                let is_set = regs[9..=0x0C].iter().any(|a| a & 0x80 == 0);
                let all = (0..4).all(|k| fits(regs[9 + k], time[1 + k]));
                [is_set && all && time[0] == 0, false]
            }
        }
    }

    /// Lets the seconds pass that have gone by.
    fn catch_up(&mut self, now: f64) {
        while self.goes && !self.is_empty && now >= self.begun + 1.0 - 1e-9 {
            self.begun += 1.0;
            self.time.step(self.first_weekday());
            let [first, second] = self.rings();
            match self.kind {
                Kind::Exact { .. } => {
                    self.regs[0x0F] |= u8::from(first) | u8::from(second) << 1;
                    // It measures its own temperature every 64 seconds.
                    if self.time.second == 0 {
                        self.measure();
                    }
                }
                Kind::Timer => self.regs[1] |= u8::from(first) << 3,
                Kind::Plain => {}
            }
        }
        while now >= self.counts - 1e-9 {
            self.counts += self.pace();
            self.left = self.left.saturating_sub(1);
            if self.left == 0 {
                self.left = self.regs[0x0F];
                self.regs[1] |= 4;
            }
        }
    }

    fn measure(&mut self) {
        self.felt = self.warm + 0.1 * self.noise.next();
    }

    /// The seconds of a step of the countdown.
    fn pace(&self) -> f64 {
        [1.0 / 4096.0, 1.0 / 64.0, 1.0, 60.0][usize::from(self.regs[0x0E] & 3)]
    }

    /// The waves at the pin of the alarm and at the other one, in hertz.
    fn waves(&self) -> [Option<f64>; 2] {
        let regs = &self.regs;
        let of = |all: [f64; 4], k: u8| Some(all[usize::from(k & 3)]);
        let waves = match self.kind {
            Kind::Exact { .. } => {
                let own = of([1.0, 1024.0, 4096.0, 8192.0], regs[0x0E] >> 3);
                [own.filter(|_| regs[0x0E] & 4 == 0), Some(32768.0).filter(|_| regs[0x0F] & 8 != 0)]
            }
            Kind::Plain => {
                let own = of([1.0, 4096.0, 8192.0, 32768.0], regs[7]);
                [own.filter(|_| regs[7] & 0x10 != 0), None]
            }
            Kind::Timer => {
                let own = of([32768.0, 1024.0, 32.0, 1.0], regs[0x0D]);
                [None, own.filter(|_| regs[0x0D] & 0x80 != 0)]
            }
        };
        let works = self.goes && self.has_power;
        [0, 1].map(|k| waves[k].filter(|_| works && self.used[ALARM + k]))
    }

    /// Whether the alarm pulls its pin down.
    fn is_alarm(&self) -> bool {
        let regs = &self.regs;
        match self.kind {
            Kind::Exact { .. } => regs[0x0E] & 4 != 0 && regs[0x0E] & regs[0x0F] & 3 != 0,
            Kind::Plain => regs[7] & 0x80 == 0,
            Kind::Timer => regs[1] >> 2 & regs[1] & 3 != 0,
        }
    }

    fn show(&mut self, now: f64, out: &mut Vec<Change>) {
        // Low in the first half of a period, so that a second begins as the wave falls.
        let since = now - self.begun + 1e-9;
        let of_wave = |f: f64| (since * 2.0 * f) as u64 & 1 == 0;
        let waves = self.waves();
        let is_dead = self.is_empty;
        let low = [
            waves[0].map_or_else(|| self.is_alarm(), of_wave) && !is_dead,
            waves[1].is_some_and(of_wave) && !is_dead,
        ];
        let mut set = |pin: usize, to: Drive| {
            if self.shown[pin] != to {
                self.shown[pin] = to;
                out.push(Change { pin, to, after: 0.0 });
            }
        };
        let pulls = |is_low: bool| if is_low { Drive::Low } else { Drive::Off };
        set(ALARM, pulls(low[0]));
        // None of these pins drives high.
        set(WAVE, pulls(low[1]));
        if matches!(self.kind, Kind::Exact { .. }) {
            set(RESET, pulls(now < self.resets_until || !self.has_power && !is_dead));
        }
    }
}

impl Registers for Watch {
    fn read(&mut self, now: f64, at: u8) -> u8 {
        let first = if self.kind == Kind::Timer { 2 } else { 0 };
        if (first..first + 7).contains(&at) {
            return self.shown_time(&self.read)[usize::from(at - first)];
        }
        match (self.kind, at) {
            (Kind::Exact { .. }, 0x11 | 0x12) => {
                let quarters = (self.felt * 4.0).round() as i16;
                (quarters << 6).to_be_bytes()[usize::from(at - 0x11)]
            }
            (Kind::Timer, 0x0F) => {
                self.catch_up(now);
                self.left
            }
            _ => self.regs[usize::from(at)],
        }
    }

    fn write(&mut self, now: f64, at: u8, value: u8) {
        self.catch_up(now);
        let first = if self.kind == Kind::Timer { 2 } else { 0 };
        if (first..first + 7).contains(&at) {
            return self.set_time(now, at - first, value);
        }
        let own = usize::from(at);
        match (self.kind, at) {
            (Kind::Exact { .. }, 0x0E) => {
                if value & 0x20 != 0 {
                    self.measure();
                }
                self.regs[own] = value & !0x20;
            }
            (Kind::Exact { .. }, 0x0F) => {
                self.regs[own] = value & 8 | self.regs[own] & value & 0x83;
            }
            (Kind::Exact { .. }, 0x11..=0x13) => {}
            (Kind::Exact { has_ram: false }, 0x14..) => {}
            (Kind::Timer, 0) => {
                self.regs[0] = value;
                self.goes = value & 0x20 == 0;
                self.begun = now;
            }
            // Its flags can only be cleared.
            (Kind::Timer, 1) => self.regs[1] = value & 0x13 | self.regs[1] & value & 0x0C,
            (Kind::Timer, 0x0E | 0x0F) => {
                self.regs[own] = value;
                self.left = self.regs[0x0F];
                let runs = self.regs[0x0E] & 0x80 != 0 && self.left > 0;
                self.counts = if runs { now + self.pace() } else { f64::INFINITY };
            }
            (Kind::Timer, 0x10..) => {}
            _ => self.regs[own] = value,
        }
    }

    fn after(&self, at: u8) -> u8 {
        let last = match self.kind {
            Kind::Exact { has_ram: true } => 0xFF,
            Kind::Exact { has_ram: false } => 0x12,
            Kind::Plain => 0x3F,
            Kind::Timer => 0x0F,
        };
        if at >= last { 0 } else { at + 1 }
    }
}

impl Talks for Watch {
    fn answers(&self, _now: f64, address: u8) -> bool {
        self.has_power && address == if self.kind == Kind::Timer { 0x51 } else { 0x68 }
    }

    fn begins(&mut self, now: f64, _address: u8, reads: bool) {
        self.catch_up(now);
        self.read = self.time;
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

impl Slave for Watch {
    fn power(&mut self, now: f64, is_on: bool) {
        self.catch_up(now);
        self.has_power = is_on;
        if is_on {
            if self.is_empty {
                self.forget(now);
                self.is_empty = false;
            }
            self.resets_until = now + 0.25;
        } else {
            self.is_empty |= !self.has_battery;
        }
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        if pin == BATTERY {
            self.catch_up(now);
            self.has_battery = is_high;
            self.is_empty |= !is_high && !self.has_power;
        }
    }

    fn wires(&mut self, used: &[bool]) {
        self.used.copy_from_slice(used);
    }

    fn shows(&mut self, now: f64, out: &mut Vec<Change>) {
        self.catch_up(now);
        self.woken = now;
        self.show(now, out);
    }

    fn due(&self) -> f64 {
        if self.is_empty {
            return f64::INFINITY;
        }
        let rate = self.waves().into_iter().flatten().fold(0.0, f64::max);
        let asks = match self.kind {
            Kind::Exact { .. } => self.regs[0x0E] & 4 != 0 && self.regs[0x0E] & 3 != 0,
            Kind::Plain => false,
            Kind::Timer => self.regs[1] & 3 != 0,
        } && self.used[ALARM];
        let next = self.begun + 1.0;
        let is_held = self.has_power && self.shown[RESET] == Drive::Low;
        let reset = if is_held { self.resets_until } else { f64::INFINITY };
        let wave = if rate > 0.0 { self.next_edge(rate).min(next) } else { f64::INFINITY };
        let tick = if asks && self.goes { next.min(self.counts) } else { f64::INFINITY };
        wave.min(tick).min(reset)
    }

    fn wake(&mut self, now: f64, out: &mut Vec<Change>) {
        self.shows(now, out);
    }

    fn feels(&self) -> Vec<Feel> {
        match self.kind {
            Kind::Exact { .. } => vec![Feel {
                name: "Temperature",
                unit: "°C",
                least: -40.0,
                most: 85.0,
                value: self.warm,
            }],
            _ => Vec::new(),
        }
    }

    fn feel(&mut self, _which: usize, value: f64) {
        self.warm = value;
    }
}

impl Watch {
    /// When the fastest of its waves changes next.
    fn next_edge(&self, rate: f64) -> f64 {
        let since = (self.woken - self.begun).max(0.0) + 1e-9;
        self.begun + ((since * 2.0 * rate).floor() + 1.0) / (2.0 * rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slave::tests::Line;

    #[test]
    fn goes_over_the_end_of_a_leap_february() {
        let mut line = Line::new("DS3231");
        // 23:59:58 on Wednesday, 28 February 2024.
        line.write(0x68, &[0, 0x58, 0x59, 0x23, 3, 0x28, 0x02, 0x24]);
        line.rests(2.5);
        assert_eq!(line.read(0x68, &[0], 7), [0x00, 0x00, 0x00, 4, 0x29, 0x02, 0x24]);
        // At noon in the other way to write hours.
        line.write(0x68, &[0, 0x59, 0x59, 0x51]);
        line.rests(1.5);
        assert_eq!(line.read(0x68, &[2], 1), [0x72]);
    }

    #[test]
    fn rings_and_goes_on_with_its_battery() {
        let mut line = Line::new("DS3231");
        line.edge(BATTERY, true);
        line.write(0x68, &[0, 0, 0, 0]);
        // At second 3 of each minute.
        line.write(0x68, &[7, 0x03, 0x80, 0x80, 0x80]);
        line.write(0x68, &[0x0E, 0x05, 0x00]);
        line.rests(2.8);
        assert_eq!(line.drive(ALARM), Drive::Off);
        line.rests(0.3);
        assert_eq!(line.drive(ALARM), Drive::Low);
        line.write(0x68, &[0x0F, 0x00]);
        assert_eq!(line.drive(ALARM), Drive::Off);
        line.power(false);
        line.rests(10.0);
        line.power(true);
        assert_eq!(line.read(0x68, &[0], 2), [0x13, 0x00]);
    }

    #[test]
    fn beats_at_the_told_pace() {
        let mut line = Line::new("DS1307");
        // It stands still until it is told to go.
        line.rests(2.0);
        assert_eq!(line.read(0x68, &[0], 1), [0x80]);
        line.write(0x68, &[0, 0]);
        line.write(0x68, &[7, 0x11]);
        let changes = line.count(ALARM, 0.1);
        assert!((818..=820).contains(&changes), "{changes}");
        line.write(0x68, &[7, 0x10]);
        assert_eq!(line.count(ALARM, 3.0), 6);
    }

    #[test]
    fn counts_down() {
        let mut line = Line::new("PCF8563");
        line.write(0x51, &[1, 0x01]);
        line.write(0x51, &[0x0F, 32]);
        line.write(0x51, &[0x0E, 0x81]);
        line.rests(0.45);
        assert_eq!(line.drive(ALARM), Drive::Off);
        line.rests(0.1);
        assert_eq!(line.drive(ALARM), Drive::Low);
    }
}
