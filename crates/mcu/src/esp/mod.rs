//! An ESP32-C6: its processor, its memory, and the parts around it. It begins like the real one, with the
//! program that Espressif has burnt in, which then loads the one from the flash.
//!
//! Like the [`Avr`](crate::Avr) it runs ahead of the circuit until one of its pins changes or it has to
//! know a voltage. A copy of it to go back to is small: see [`Esp::light`].

mod core;
mod memory;
mod ops;
mod parts;
mod space;

use self::core::{Code, Cpu};
use crate::{Pin, Stop};
use memory::Memory;
use parts::{HZ, Parts, QUARTZ, reset};
use space::{Map, Space};
use std::io::Read;
use std::sync::{Arc, OnceLock};

const C6: Map = Map {
    rom: 0x4000_0000,
    ram: (0x4080_0000, 0x4088_0000),
    low: (0x5000_0000, 0x5000_4000),
    flash: (0x4200_0000, 0x4300_0000),
    parts: (0x6000_0000, 0x600D_0000),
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
        let mut rom = Vec::new();
        // It is part of this program, so it can't be damaged.
        let _ = flate2::read::GzDecoder::new(packed).read_to_end(&mut rom);
        let row = |line: &str| {
            let (at, value) = line.split_once(' ')?;
            Some((u32::from_str_radix(at, 16).ok()?, u32::from_str_radix(value, 16).ok()?))
        };
        let resets = include_str!("../../data/esp32c6.registers").lines().filter_map(row).collect();
        Burnt { rom: rom.into(), resets }
    })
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

    /// Begins again, after it had no power or was held in reset.
    pub fn restart(&mut self) {
        self.reset(reset::POWER);
    }

    /// Ticks at a moment, by its own quartz.
    fn ticks(&self, seconds: f64) -> u64 {
        (seconds * self.speed() + 0.5).max(0.0) as u64
    }

    fn speed(&self) -> f64 {
        HZ as f64 * self.quartz / 40e6
    }

    pub fn now(&self) -> f64 {
        self.cpu.now as f64 / self.speed()
    }

    pub fn changed(&self) -> f64 {
        self.parts.changed as f64 / self.speed()
    }

    pub fn hz(&self) -> f64 {
        self.speed() / f64::from(self.cpu.step)
    }

    pub fn place(&self) -> u32 {
        self.cpu.pc
    }

    pub fn sleeps(&self) -> bool {
        self.cpu.sleeps
    }

    /// Runs until a moment, or until the world around it has to know something.
    pub fn run(&mut self, until: f64) -> Stop {
        let last = self.ticks(until);
        loop {
            if let Some(stop) = self.parts.stop.take() {
                return stop;
            }
            self.parts.is_urgent = false;
            if let Some(why) = self.parts.wants_reset.take() {
                self.reset(why);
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
        self.parts.hear(bytes, self.cpu.now);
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
