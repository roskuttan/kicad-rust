//! An ESP32-C6: its processor, its memory, and the parts around it. It begins like the real one, with the
//! program that Espressif has burnt in, which then loads the one from the flash.
//!
//! Like the [`Avr`](crate::Avr) it runs ahead of the circuit until one of its pins changes or it has to
//! know a voltage. A copy of it to go back to is small: see [`Esp::keep`].

mod core;
pub mod image;
mod legs;
mod memory;
mod ops;
mod parts;
mod space;

use self::core::{Code, Cpu};
use crate::{Firmware, Pin, Stop};
pub use legs::{Pad, numbered, pad_of};
use memory::Memory;
pub use parts::air::Frame;
use parts::sleep::Sleep;
use parts::{HZ, Parts, QUARTZ, reset};
use space::{Map, Space};
use std::sync::{Arc, OnceLock};

const C6: Map = Map {
    rom: 0x4000_0000,
    ram: (0x4080_0000, 0x4088_0000),
    low: (0x5000_0000, 0x5000_4000),
    flash: (0x4200_0000, 0x4300_0000),
};

/// A kind of chip, or a module with it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EspKind {
    pub name: &'static str,
    /// Bytes of its flash, if the name tells. Otherwise it is as large as the program needs.
    pub flash: Option<usize>,
}

impl EspKind {
    /// By what a part is called, in capitals: `ESP32-C6-WROOM-1-N8`.
    pub fn of(names: &str) -> Option<EspKind> {
        let word =
            names.split_whitespace().find(|w| w.contains("ESP32-C6") || w.contains("ESP32C6"))?;
        // The C61 is another one.
        let (_, rest) = word.split_once("C6")?;
        if rest.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let size = |w: &str| {
            let w = w.strip_prefix('F').unwrap_or(w);
            let digits: String =
                w.strip_prefix(['N', 'H'])?.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok().filter(|n| [2, 4, 8, 16, 32].contains(n))
        };
        let flash = rest.split(['-', '_']).find_map(size).map(|n: usize| n << 20);
        Some(EspKind { name: "ESP32-C6", flash })
    }
}

/// What the tools have to know of it.
const FILES: image::Kind = image::Kind {
    number: 13,
    ram: C6.ram,
    low: C6.low,
    flash: C6.flash,
    bootloader: include_bytes!("../../data/esp32c6.bootloader.gz"),
};

/// What Espressif has burnt in, and what the registers hold after a reset.
struct Burnt {
    rom: Arc<[u8]>,
    resets: Arc<[(u32, u32)]>,
}

fn burnt() -> &'static Burnt {
    static C6: OnceLock<Burnt> = OnceLock::new();
    C6.get_or_init(|| {
        let packed: &[u8] = include_bytes!("../../data/esp32c6.rom.gz");
        let rom = image::unpack(packed);
        let row = |line: &str| {
            let (at, value) = line.split_once(' ')?;
            Some((u32::from_str_radix(at, 16).ok()?, u32::from_str_radix(value, 16).ok()?))
        };
        let resets = include_str!("../../data/esp32c6.registers").lines().filter_map(row).collect();
        Burnt { rom: rom.into(), resets }
    })
}

/// What [`Esp::keep`] gives.
#[derive(Clone, Debug)]
pub struct EspKept {
    /// The moment, for each of the memories.
    at: [u64; 4],
    cpu: Cpu,
    parts: Parts,
    table: [u16; 256],
    page: u32,
}

/// A processor with its program and its parts.
#[derive(Clone, Debug)]
pub struct Esp {
    cpu: Cpu,
    code: Code,
    space: Space,
    parts: Parts,
    /// The frequency of its quartz. Everything runs faster or slower with it.
    quartz: f64,
}

impl Esp {
    /// `flash` is all that is in the flash, from its first byte on.
    pub fn new(flash: &[u8], size: usize, quartz: f64) -> Esp {
        let mut memory = Memory::new(size, 0xFF);
        memory.put(0, flash);
        let burnt = burnt();
        let mut esp = Esp {
            cpu: Cpu::new(C6.rom, 0, QUARTZ as u32),
            code: Code::default(),
            space: Space::new(C6, burnt.rom.clone(), memory),
            parts: Parts::new(burnt.resets.clone()),
            quartz,
        };
        esp.reset(reset::POWER);
        esp
    }

    /// Puts a program in, in any form in which the tools write it.
    pub fn start(firmware: &Firmware, kind: EspKind, quartz: f64) -> Result<Esp, String> {
        // What is there without a program is about as large as the smallest flash.
        let wants =
            firmware.beside.iter().chain(&firmware.pieces).map(|p| p.0 as usize + p.1.len());
        let wants = if firmware.machine.is_some() { 0 } else { wants.max().unwrap_or(0) };
        let size = kind.flash.unwrap_or_else(|| wants.next_power_of_two().clamp(4 << 20, 16 << 20));
        let flash = image::image(firmware, &FILES, size)?;
        Ok(Esp::new(&flash, size, quartz))
    }

    fn memories(&mut self) -> [&mut Memory; 4] {
        [&mut self.space.ram, &mut self.space.low, &mut self.space.flash, self.parts.memory()]
    }

    /// How it is now. The large memories go back by themselves.
    pub fn keep(&mut self) -> EspKept {
        EspKept {
            at: self.memories().map(Memory::keep),
            cpu: self.cpu.clone(),
            parts: self.parts.light(),
            table: self.space.table,
            page: self.space.page,
        }
    }

    pub fn go_back(&mut self, kept: &EspKept) {
        for (m, at) in self.memories().into_iter().zip(kept.at) {
            m.go_back(at);
        }
        self.parts.go_back(&kept.parts);
        self.cpu.clone_from(&kept.cpu);
        self.space.other_table |= self.space.table != kept.table || self.space.page != kept.page;
        self.space.table = kept.table;
        self.space.page = kept.page;
    }

    /// Nobody goes back to before this moment any more.
    pub fn forget(&mut self, before: &EspKept) {
        for (m, at) in self.memories().into_iter().zip(before.at) {
            m.forget(at);
        }
    }

    /// Begins again. The time goes on.
    fn reset(&mut self, why: u32) {
        let now = self.cpu.now;
        self.parts.reset(why, now);
        self.space.table = [0; 256];
        self.space.other_table = true;
        if why == reset::POWER {
            for m in [&mut self.space.ram, &mut self.space.low] {
                let size = m.len();
                m.fill(0, size, 0);
            }
        }
        self.cpu = Cpu::new(self.space.map.rom, now, self.parts.step);
    }

    /// Forgets all but what stays on, and begins anew when it wakes.
    fn reset_for_sleep(&mut self) {
        self.reset(reset::DEEP_SLEEP);
        self.parts.rest.sleep = Sleep::Deep;
        let size = self.space.ram.len();
        self.space.ram.fill(0, size, 0);
    }

    /// Begins again, after it had no power or was held in reset.
    pub fn restart(&mut self) {
        self.reset(reset::POWER);
        // The board has to hear about each pin again.
        self.parts.stop = Some(Stop::Pins);
        self.parts.changed = self.cpu.now;
    }

    /// Ticks of the processor at a moment, by its own quartz and without those that it slept.
    fn ticks(&self, seconds: f64) -> u64 {
        ((seconds * self.speed() + 0.5).max(0.0) as u64).saturating_sub(self.parts.rest.slept)
    }

    fn speed(&self) -> f64 {
        HZ as f64 * self.quartz / 40e6
    }

    pub fn now(&self) -> f64 {
        (self.cpu.now + self.parts.rest.slept) as f64 / self.speed()
    }

    pub fn changed(&self) -> f64 {
        (self.parts.changed + self.parts.rest.slept) as f64 / self.speed()
    }

    pub fn hz(&self) -> f64 {
        self.speed() / f64::from(self.cpu.step)
    }

    pub fn place(&self) -> u32 {
        self.cpu.pc
    }

    /// It waits for a new program over a cable, as GPIO9 was low when it started.
    pub fn waits(&self) -> bool {
        self.parts.is_for_download()
    }

    /// Runs until a moment, or until the world around it has to know something.
    pub fn run(&mut self, until: f64) -> Stop {
        loop {
            let last = self.ticks(until);
            if let Some(stop) = self.parts.stop.take() {
                return stop;
            }
            self.parts.is_urgent = false;
            if let Some(why) = self.parts.wants_reset.take() {
                self.reset(why);
                continue;
            }
            if self.parts.rest.sleep == Sleep::Soon {
                if self.parts.fall_asleep() {
                    self.reset_for_sleep();
                }
                continue;
            }
            if self.parts.is_asleep() {
                if self.parts.wakes_up() {
                    continue;
                }
                let left = self.ticks(until).saturating_sub(self.cpu.now);
                if left == 0 {
                    return Stop::Time;
                }
                self.parts.pass(left.min(self.parts.until_ring(self.cpu.now)), self.cpu.now);
                continue;
            }
            if self.cpu.now >= self.parts.next {
                // At its own moment, also if an instruction ran a little past it.
                self.parts.look(self.parts.next, &mut self.space);
                continue;
            }
            if self.cpu.now >= last {
                return Stop::Time;
            }
            self.cpu.set_step(self.parts.step);
            if self.cpu.sleeps && self.parts.wakes() {
                self.cpu.sleeps = false;
            }
            if self.cpu.takes_interrupts()
                && let Some(line) = self.parts.line()
            {
                self.cpu.sleeps = false;
                self.cpu.trap(1 << 31 | line, 0);
                continue;
            }
            let limit = self.parts.next.min(last);
            if self.cpu.sleeps {
                self.cpu.now = limit.max(self.cpu.now);
                continue;
            }
            self.cpu.piece(&mut self.code, &mut self.space, &mut self.parts, limit);
        }
    }

    /// Whether nearly all of it is off until something wakes it.
    pub fn is_asleep(&self) -> bool {
        self.parts.is_asleep()
    }

    pub fn watch(&mut self, pins: u128) {
        self.parts.watch(pins);
    }

    pub fn set_level(&mut self, pin: usize, level: bool) {
        self.parts.set_level(pin, level, self.cpu.now);
    }

    /// Answers [`Stop::Sample`]: the voltage as a part of what it is compared with.
    pub fn give(&mut self, part: f64) {
        self.parts.give(part, self.cpu.now, &mut self.space);
    }

    pub fn pin(&self, pin: usize) -> Pin {
        self.parts.pin(pin)
    }

    pub fn said(&mut self) -> Vec<u8> {
        self.parts.take_said()
    }

    pub fn hear(&mut self, bytes: &[u8]) {
        self.parts.stir(0);
        self.parts.hear(bytes, self.cpu.now);
    }

    /// The frames that it sent since the last time.
    pub fn sent(&mut self) -> Vec<Frame> {
        let mut all = self.parts.take_sent();
        for frame in &mut all {
            frame.at = frame.at * HZ as f64 / self.speed() + self.parts.rest.slept as f64 / self.speed();
        }
        all
    }

    /// A frame is on its way to it.
    pub fn catch(&mut self, mut frame: Frame) {
        frame.at = frame.at * self.speed() / HZ as f64 - self.parts.rest.slept as f64 / HZ as f64;
        self.parts.catch(frame, self.cpu.now);
    }

    /// Says who is near, as each one confirms the frames that are for it.
    pub fn meet(&mut self, near: Arc<[[u8; 6]]>) {
        self.parts.meet(near);
    }

    pub fn is_on_air(&self) -> bool {
        self.parts.is_on_air()
    }

    /// Which one of several on a board it is, so that each has an address of its own on the air.
    pub fn be_one_of(&mut self, number: u32) {
        self.parts.be_one_of(number);
    }

    /// Words in the memory of the chip that may be the password of a network with this name.
    pub fn passwords(&self, name: &[u8]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let is_shown = |b: &u8| (0x20..0x7F).contains(b);
        for memory in [&self.space.ram, &self.space.low] {
            let all = &memory.bytes;
            for at in places(all, name) {
                // Programs hand over 32 bytes with the name, then the password.
                let Some(rest) = all.get(at + 32..at + 96) else { continue };
                let len = rest.iter().position(|b| !is_shown(b)).unwrap_or(64);
                let is_whole = rest.get(len).is_none_or(|b| *b == 0);
                let is_alone = all[at + name.len()..at + 32].iter().all(|b| *b == 0);
                let word = String::from_utf8_lossy(&rest[..len]).into_owned();
                if (8..64).contains(&len) && is_whole && is_alone && !out.contains(&word) {
                    out.push(word);
                }
            }
        }
        out
    }

    /// What the program has turned on that isn't simulated.
    pub fn misses(&self) -> Vec<&'static str> {
        self.parts.misses()
    }

    /// The registers of the processor, to look for mistakes.
    pub fn state(&self) -> String {
        let c = &self.cpu;
        let x: Vec<String> = c.x.iter().map(|x| format!("{x:08x}")).collect();
        format!(
            "pc {:08x} cause {:x} value {:08x} back {:08x} status {:x}\n{}",
            c.pc,
            c.cause,
            c.value,
            c.back,
            c.status,
            x.chunks(8).map(|r| r.join(" ")).collect::<Vec<_>>().join("\n")
        )
    }
}

fn places<'a>(all: &'a [u8], word: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    let is_it = move |k: &usize| !word.is_empty() && all[*k..].starts_with(word);
    (0..all.len()).filter(is_it)
}
