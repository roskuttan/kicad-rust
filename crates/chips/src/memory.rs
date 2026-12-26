//! Memories that keep what they hold without power: EEPROMs on I²C and flash on SPI.

use crate::slave::{Slave, on};
use crate::{Act, Bus, Change, Drive, Model, PLAIN, Swaps, Talks, number_behind};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const MODELS: &[Model] = &[
    Model {
        names: &["24C##", "24LC", "24AA", "24FC", "24CS", "24CM", "24CW", "AT24C", "AT24M", "M24C", "M24512",
            "M24256", "M24128", "CAT24", "BR24", "24XX"],
        pins: &["SDA|SDA/SCL", "SCL", "A0|E0", "A1|E1", "A2|E2", "WP|WC"],
        numbers: &[(8, &[5, 6, 1, 2, 3, 7]), (5, &[3, 1, 0, 0, 0, 5])],
        listens: &[1, 2, 3, 4, 5],
        least: 1.7,
        ..with(|name| on(Eeprom::new(name)))
    },
    Model {
        names: &["W25Q", "W25X", "GD25Q", "MX25L", "MX25R", "AT25SF", "IS25L", "S25FL", "EN25", "ZD25", "XT25",
            "BY25Q", "P25Q", "MT25QL", "MT25QU", "N25Q", "SST26"],
        pins: &["CS|S|CE|SS", "CLK|SCK|C|SCLK", "DI|SI|IO0|DQ0|D|SDI", "DO|SO|IO1|DQ1|Q|SDO", "WP|IO2|DQ2|W",
            "HOLD|RESET|IO3|DQ3"],
        numbers: &[(8, &[1, 6, 5, 2, 3, 7]), (9, &[1, 6, 5, 2, 3, 7]), (16, &[7, 16, 15, 8, 9, 1])],
        listens: &[0, 1, 2, 4, 5],
        least: 1.65,
        ohms: 35.0,
        lacks: "commands with two or four lines at once are missing",
        ..with(|name| Box::new(Flash::new(name)))
    },
];

const fn with(make: fn(&str) -> Box<dyn Act>) -> Model {
    Model { make, ..PLAIN }
}

const PAGE: usize = 256;

/// Bytes that are all ones until somebody writes them. Copies share what is the same.
#[derive(Clone, Debug, Default)]
struct Cells(Arc<BTreeMap<u32, Arc<[u8; PAGE]>>>);

impl Cells {
    fn get(&self, at: u32) -> u8 {
        self.0.get(&(at / PAGE as u32)).map_or(0xFF, |p| p[at as usize % PAGE])
    }

    fn set(&mut self, at: u32, value: u8) {
        let pages = Arc::make_mut(&mut self.0);
        let page = pages.entry(at / PAGE as u32).or_insert_with(|| Arc::new([0xFF; PAGE]));
        Arc::make_mut(page)[at as usize % PAGE] = value;
    }

    fn erase(&mut self, from: u32, count: u32) {
        let pages = from / PAGE as u32..(from + count) / PAGE as u32;
        Arc::make_mut(&mut self.0).retain(|p, _| !pages.contains(p));
    }
}

/// How long an EEPROM is busy with a page, in seconds. Data sheets promise no more than this, so a
/// program that works here works with each of them.
const WRITES: f64 = 5e-3;

#[derive(Clone, Debug)]
struct Eeprom {
    cells: Cells,
    size: u32,
    page: u32,
    /// Bytes of an address, besides the bits in that of the chip.
    wide: u8,
    straps: u8,
    is_protected: bool,
    at: u32,
    told: u8,
    /// Written once the talk ends, by their places.
    new: Vec<(u32, u8)>,
    busy_until: f64,
}

impl Eeprom {
    fn new(name: &str) -> Eeprom {
        let upper = name.to_uppercase();
        let is_large = ["24CM", "AT24M"].iter().any(|n| upper.contains(n));
        let kilo = match number_behind(name, &["24"]) {
            Some(n @ (1 | 2)) if is_large => n * 1024,
            Some(25) => 2,
            Some(1025 | 1026) => 1024,
            Some(n @ (1 | 2 | 4 | 8 | 16 | 32 | 64 | 128 | 256 | 512 | 1024 | 2048)) => n,
            _ => 256,
        };
        let page = match kilo {
            ..=2 => 8,
            ..=16 => 16,
            ..=64 => 32,
            ..=256 => 64,
            512 => 128,
            _ => 256,
        };
        Eeprom {
            cells: Cells::default(),
            size: kilo * 128,
            page,
            wide: if kilo > 16 { 2 } else { 1 },
            straps: 0,
            is_protected: false,
            at: 0,
            told: 0,
            new: Vec::new(),
            busy_until: 0.0,
        }
    }

    /// The bits of the chip's address that belong to that of the byte.
    fn blocks(&self) -> u8 {
        (self.size >> (8 * self.wide)).max(1) as u8 - 1
    }
}

impl Talks for Eeprom {
    fn answers(&self, now: f64, address: u8) -> bool {
        let fixed = !self.blocks() & 7;
        address >> 3 == 0b1010 && address & fixed == self.straps & fixed && now >= self.busy_until
    }

    fn begins(&mut self, _now: f64, address: u8, reads: bool) {
        self.told = if reads { self.wide } else { 0 };
        let wide = 8 * u32::from(self.wide);
        self.at = self.at & ((1 << wide) - 1) | u32::from(address & self.blocks()) << wide;
        self.new.clear();
    }

    fn takes(&mut self, _now: f64, byte: u8) -> bool {
        if self.told < self.wide {
            let shift = 8 * u32::from(self.wide - 1 - self.told);
            self.at = (self.at & !(0xFF << shift) | u32::from(byte) << shift) % self.size;
            self.told += 1;
            return true;
        }
        self.new.push((self.at, byte));
        // Past the end of a page it goes on at its start.
        self.at = self.at / self.page * self.page + (self.at + 1) % self.page;
        true
    }

    fn gives(&mut self, _now: f64) -> u8 {
        let byte = self.cells.get(self.at);
        self.at = (self.at + 1) % self.size;
        byte
    }

    fn ends(&mut self, now: f64) {
        if self.new.is_empty() || self.is_protected {
            return self.new.clear();
        }
        for (at, byte) in std::mem::take(&mut self.new) {
            self.cells.set(at, byte);
        }
        self.busy_until = now + WRITES;
    }
}

impl Slave for Eeprom {
    fn power(&mut self, _now: f64, _is_on: bool) {
        // What was not yet written is lost.
        self.new.clear();
        (self.at, self.told, self.busy_until) = (0, 0, 0.0);
    }

    fn edge(&mut self, _now: f64, pin: usize, is_high: bool, _out: &mut Vec<Change>) {
        match pin {
            2..=4 => {
                let bit = 1 << (pin - 2);
                self.straps = self.straps & !bit | if is_high { bit } else { 0 };
            }
            5 => self.is_protected = is_high,
            _ => {}
        }
    }
}

// Flash.

const CS: usize = 0;
const CLOCK: usize = 1;
const IN: usize = 2;
const OUT: usize = 3;
const PROTECTS: usize = 4;
const HOLDS: usize = 5;

/// Typical times of a W25Q32JV: to write a page, to erase 4, 32 and 64 KB, 4 MB, and its status.
const PROGRAMS: f64 = 0.4e-3;
const ERASES: [(u32, f64); 3] = [(0x1000, 45e-3), (0x8000, 120e-3), (0x1_0000, 150e-3)];
const ERASES_MEGA: f64 = 2.5;
const SETS: f64 = 10e-3;

#[derive(Clone, Debug)]
struct Flash {
    own: Memory,
    bus: Bus,
    is_held: bool,
}

#[derive(Clone, Debug)]
struct Memory {
    cells: Cells,
    size: u32,
    maker: [u8; 2],
    /// The three bytes of its state.
    state: [u8; 3],
    can_write: bool,
    /// The write protection by its pin, high if it may be written.
    is_free: bool,
    sleeps: bool,
    busy_until: f64,
    /// What it hears now: the command, the bytes so far, and the address.
    command: Option<u8>,
    count: u32,
    at: u32,
    page: Vec<u8>,
    has_wide_addresses: bool,
    may_reset: bool,
    misses: Option<&'static str>,
}

impl Flash {
    fn new(name: &str) -> Flash {
        let upper = name.to_uppercase();
        let starts = ["25Q", "25X", "25L", "25R", "25SF", "25FL", "25"];
        let megabits = match number_behind(name, &starts) {
            // `MX25L3233`, `S25FL064`, `MT25QU512`.
            Some(n @ (80 | 81)) if !upper.contains("W25Q80") || n == 80 => 8,
            Some(n) => {
                let usual = [512, 256, 128, 64, 32, 16, 8, 4, 2, 1];
                let text = n.to_string();
                let fits = |u: &&u32| text.starts_with(&u.to_string());
                *usual.iter().find(fits).unwrap_or(&32)
            }
            None => 32,
        };
        let maker = match () {
            () if upper.contains("GD25") => [0xC8, 0x40],
            () if upper.contains("MX25R") => [0xC2, 0x28],
            () if upper.contains("MX25") => [0xC2, 0x20],
            () if upper.contains("MT25QL") || upper.contains("N25Q") => [0x20, 0xBA],
            () if upper.contains("MT25QU") => [0x20, 0xBB],
            () if upper.contains("IS25L") => [0x9D, 0x60],
            () if upper.contains("AT25SF") => [0x1F, 0x84],
            () if upper.contains("S25FL") => [0x01, 0x40],
            () if upper.contains("SST26") => [0xBF, 0x26],
            // The kind that works with 1.8 V.
            () if upper.contains("W25Q") && upper.contains("FW") || upper.contains("JW") => [0xEF, 0x60],
            () => [0xEF, 0x40],
        };
        let own = Memory {
            cells: Cells::default(),
            size: megabits * (1 << 17),
            maker,
            state: [0, 0, 0x60],
            can_write: false,
            is_free: true,
            sleeps: false,
            busy_until: 0.0,
            command: None,
            count: 0,
            at: 0,
            page: Vec::new(),
            has_wide_addresses: false,
            may_reset: false,
            misses: None,
        };
        Flash { own, bus: Bus::default(), is_held: false }
    }
}

impl Memory {
    fn is_busy(&self, now: f64) -> bool {
        now < self.busy_until
    }

    /// Whether a place is protected by the bits for that in its state. Only the usual forms: a part
    /// from the top or from the bottom, by blocks of 64 KB.
    fn is_protected(&self, at: u32) -> bool {
        let blocks = u32::from(self.state[0] >> 2 & 7);
        if blocks == 0 {
            return false;
        }
        let count = ((self.size >> 7) << blocks).min(self.size);
        let is_low = self.state[0] & 0x20 != 0;
        if is_low { at < count } else { at >= self.size - count }
    }

    fn wide(&self) -> u32 {
        if self.has_wide_addresses { 4 } else { 3 }
    }

    /// The byte that follows so many others that it has given for a command.
    fn reads(&self, now: f64, command: u8, k: u32) -> u8 {
        let size = self.size.trailing_zeros() as u8;
        match command {
            0x05 => self.state[0] & 0xFC | u8::from(self.can_write) << 1 | u8::from(self.is_busy(now)),
            0x35 => self.state[1],
            0x15 => self.state[2],
            0x9F => [self.maker[0], self.maker[1], size][k as usize % 3],
            0x90 => [self.maker[0], size - 1][(self.at + k) as usize % 2],
            0xAB => size - 1,
            // A number of its own.
            0x4B => [0xD1, 0x62, 0x3C, 0x5A, 0x17, 0x2E, 0x84, 0x39][k as usize % 8],
            _ => self.cells.get((self.at + k) % self.size),
        }
    }

    /// How many bytes come behind a command before it gives something. None if it never does.
    fn before(&self, command: u8) -> Option<u32> {
        Some(match command {
            0x05 | 0x35 | 0x15 | 0x9F => 0,
            0x90 | 0xAB => 3,
            0x4B => 4,
            0x03 => self.wide(),
            0x0B => self.wide() + 1,
            _ => return None,
        })
    }
}

impl Swaps for Memory {
    fn begins(&mut self, _now: f64) {
        (self.command, self.count, self.at) = (None, 0, 0);
        self.page.clear();
    }

    fn swaps(&mut self, now: f64, byte: u8) -> Option<u8> {
        let Some(command) = self.command else {
            // While it is busy it only tells its state, and asleep it only wakes up.
            let is_deaf = self.is_busy(now) && !matches!(byte, 0x05 | 0x35 | 0x15)
                || self.sleeps && byte != 0xAB;
            self.command = Some(if is_deaf { 0 } else { byte });
            if matches!(byte, 0x3B | 0xBB | 0x6B | 0xEB | 0x32 | 0x92 | 0x94 | 0x38) && !is_deaf {
                self.misses = Some("commands with two or four lines at once");
            }
            let first = self.before(byte) == Some(0) && !is_deaf;
            return first.then(|| self.reads(now, byte, 0));
        };
        if command == 0 {
            return None;
        }
        self.count += 1;
        let wide = self.wide();
        let has_address =
            matches!(command, 0x02 | 0x03 | 0x0B | 0x20 | 0x52 | 0xD8) && self.count <= wide
                || command == 0x90 && self.count <= 3;
        if has_address {
            self.at = self.at << 8 | u32::from(byte);
        } else if matches!(command, 0x02 | 0x01 | 0x31 | 0x11) {
            self.page.push(byte);
        }
        let before = self.before(command)?;
        (self.count >= before).then(|| self.reads(now, command, self.count - before))
    }

    fn ends(&mut self, now: f64, bits: u8) {
        let Some(command) = self.command.take() else { return };
        // Whatever changes something only counts if it ends with a whole byte.
        if bits != 0 {
            return;
        }
        let has_address = self.count >= self.wide();
        let at = self.at % self.size;
        let may_reset = std::mem::replace(&mut self.may_reset, command == 0x66);
        match command {
            0x06 | 0x50 => self.can_write = true,
            0x04 => self.can_write = false,
            0xB9 => self.sleeps = true,
            0xAB => self.sleeps = false,
            0xB7 => self.has_wide_addresses = self.size > 1 << 24,
            0xE9 => self.has_wide_addresses = false,
            0x99 if may_reset => {
                (self.can_write, self.has_wide_addresses) = (false, false);
                self.busy_until = now + 30e-6;
            }
            0x02 if self.can_write && has_address && !self.page.is_empty() => {
                self.can_write = false;
                if self.is_protected(at) {
                    return;
                }
                let page = at / PAGE as u32 * PAGE as u32;
                for (k, byte) in (0..).zip(std::mem::take(&mut self.page)) {
                    // Only ones can become zeros.
                    let at = page + (at + k) % PAGE as u32;
                    self.cells.set(at, self.cells.get(at) & byte);
                }
                self.busy_until = now + PROGRAMS;
            }
            0x20 | 0x52 | 0xD8 if self.can_write && has_address => {
                self.can_write = false;
                let (size, takes) = ERASES[match command {
                    0x20 => 0,
                    0x52 => 1,
                    _ => 2,
                }];
                if !self.is_protected(at) {
                    self.cells.erase(at / size * size, size);
                    self.busy_until = now + takes;
                }
            }
            0xC7 | 0x60 if self.can_write => {
                self.can_write = false;
                if self.state[0] & 0x1C == 0 {
                    self.cells = Cells::default();
                    self.busy_until = now + ERASES_MEGA * f64::from(self.size >> 20);
                }
            }
            0x01 | 0x31 | 0x11 if self.can_write => {
                self.can_write = false;
                // With the first bit of protection set, the pin decides.
                if self.state[0] & 0x80 != 0 && !self.is_free {
                    return;
                }
                let first = [0x01, 0x31, 0x11].iter().position(|c| *c == command).unwrap_or(0);
                for (own, new) in self.state[first..].iter_mut().zip(&self.page) {
                    *own = *new;
                }
                self.state[0] &= 0xFC;
                self.busy_until = now + SETS;
            }
            _ => {}
        }
    }
}

impl Act for Flash {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn power(&mut self, _now: f64, _is_on: bool, out: &mut Vec<Change>) {
        out.push(Change { pin: OUT, to: Drive::Off, after: 0.0 });
        self.bus = Bus::default();
        self.is_held = false;
        let own = &mut self.own;
        (own.can_write, own.sleeps, own.busy_until) = (false, false, 0.0);
        (own.command, own.has_wide_addresses, own.is_free) = (None, false, true);
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        match pin {
            CS => self.bus.select(now, !is_high, Some(OUT), &mut self.own, out),
            IN => self.bus.data(is_high),
            CLOCK if !self.is_held => self.bus.clock(now, is_high, Some(OUT), &mut self.own, out),
            PROTECTS => self.own.is_free = is_high,
            // With the bit for four lines set, this pin is one of them.
            HOLDS => self.is_held = !is_high && self.own.state[1] & 2 == 0 && self.bus.is_selected(),
            _ => {}
        }
    }

    fn misses(&self) -> Option<&'static str> {
        self.own.misses
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sends bytes, and gives what came back.
    fn swap(chip: &mut Flash, now: &mut f64, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut line = false;
        let mut back = Vec::new();
        chip.edge(*now, CS, false, &mut out);
        for byte in bytes {
            let mut got = 0;
            for k in (0..8).rev() {
                chip.edge(*now, IN, byte >> k & 1 != 0, &mut out);
                *now += 5e-8;
                out.drain(..).filter(|c| c.pin == OUT).for_each(|c| line = c.to == crate::Drive::High);
                chip.edge(*now, CLOCK, true, &mut out);
                got = got << 1 | u8::from(line);
                *now += 5e-8;
                chip.edge(*now, CLOCK, false, &mut out);
            }
            back.push(got);
        }
        chip.edge(*now, CS, true, &mut out);
        *now += 1e-7;
        back
    }

    #[test]
    fn flash_is_written_and_erased_as_a_real_one() {
        let mut chip = Flash::new("W25Q32JVSS");
        let mut now = 0.0;
        chip.power(0.0, true, &mut Vec::new());
        chip.edge(0.0, CS, true, &mut Vec::new());
        assert_eq!(swap(&mut chip, &mut now, &[0x9F, 0, 0, 0])[1..], [0xEF, 0x40, 0x16]);
        // Without leave to write, nothing happens.
        swap(&mut chip, &mut now, &[0x02, 0, 0, 0xFE, 1, 2, 3]);
        assert_eq!(swap(&mut chip, &mut now, &[0x03, 0, 0, 0xFE, 0])[4], 0xFF);
        swap(&mut chip, &mut now, &[0x06]);
        assert_eq!(swap(&mut chip, &mut now, &[0x05, 0])[1], 2);
        swap(&mut chip, &mut now, &[0x02, 0, 0, 0xFE, 1, 2, 3]);
        assert_eq!(swap(&mut chip, &mut now, &[0x05, 0, 0])[1..], [1, 1], "busy");
        now += 1e-3;
        // The third byte went to the start of the page.
        assert_eq!(swap(&mut chip, &mut now, &[0x0B, 0, 0, 0xFE, 0, 0, 0, 0])[5..], [1, 2, 0xFF]);
        assert_eq!(swap(&mut chip, &mut now, &[0x03, 0, 0, 0, 0])[4], 3);
        swap(&mut chip, &mut now, &[0x06]);
        swap(&mut chip, &mut now, &[0x20, 0, 0x0A, 0]);
        now += 0.05;
        assert_eq!(swap(&mut chip, &mut now, &[0x03, 0, 0, 0, 0])[4], 0xFF);
    }

    #[test]
    fn sizes_follow_from_names() {
        for (name, bytes) in [
            ("24C02", 256),
            ("24LC256-I/SN", 32 << 10),
            ("AT24C512", 64 << 10),
            ("AT24CM02-SSHD-B", 256 << 10),
            ("24AA025E48T-I", 256),
            ("AT24CS01_SOIC8", 128),
        ] {
            assert_eq!(Eeprom::new(name).size, bytes, "{name}");
        }
        for (name, megabytes) in [
            ("W25Q32JVSS", 4),
            ("W25Q80DV_USON", 1),
            ("W25Q128JVSIQ", 16),
            ("MT25QU512ABB8ESF", 64),
            ("S25FL064L", 8),
            ("MX25L3233F", 4),
            ("GD25Q16C", 2),
        ] {
            assert_eq!(Flash::new(name).own.size, megabytes << 20, "{name}");
        }
    }

    #[test]
    fn a_16_kbit_eeprom_has_part_of_its_address_in_that_of_the_chip() {
        let mut chip = Eeprom::new("24C16");
        assert!((0x50..0x58).all(|a| chip.answers(0.0, a)));
        chip.begins(0.0, 0x53, false);
        chip.takes(0.0, 0x1F);
        chip.takes(0.0, 7);
        chip.takes(0.0, 8);
        chip.ends(0.0);
        assert!(!chip.answers(1e-3, 0x50), "busy");
        assert_eq!((chip.cells.get(0x31F), chip.cells.get(0x310)), (7, 8));
    }
}
