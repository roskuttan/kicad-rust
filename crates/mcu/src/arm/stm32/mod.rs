//! What is around the processor in an STM32F1: clocks, pins, and all that works by itself.

mod bus;
mod mover;
mod sampler;
mod serial;
mod timer;
mod wire;

use crate::{Pin, Reference, Source, Stop};
use bus::Bus;
pub(super) use mover::Move;
use mover::Mover;
use sampler::Sampler;
use serial::Serial;
use timer::Timer;
use wire::Wire;

/// Ports A to E.
const PORTS: usize = 5;
/// Cycles of a quartz until it swings well, in seconds, and how long the PLL takes.
const SWINGS: f64 = 1e-3;
const LOCKS: f64 = 100e-6;
/// The clock that it makes itself, and the slow one for the watchdog.
pub(super) const INNER: f64 = 8e6;
const SLOW: f64 = 40e3;

/// What comes out at a pin that one of the parts drives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Signal {
    /// A channel of a timer, and whether it is the opposite one.
    Wave(u8, u8, bool),
    Send(u8),
    Clock(u8),
    Out(u8),
    WireClock(u8),
    WireLine(u8),
}

#[derive(Clone, Copy, Default, Debug)]
struct Port {
    /// Four bits for each pin.
    modes: u64,
    out: u16,
    locks: u32,
}

/// The clocks, and which parts are switched on.
#[derive(Clone, Copy, Debug)]
struct Clocks {
    control: u32,
    config: u32,
    listens: u32,
    fast: u32,
    slow: u32,
    memory: u32,
    backup: u32,
    status: u32,
    /// The quartz of the board, and when it and the PLL are ready.
    quartz: Option<f64>,
    quartz_ready: u64,
    lock_ready: u64,
}

#[derive(Clone, Debug)]
pub(super) struct Parts {
    clocks: Clocks,
    /// What the processor runs at.
    pub hz: f64,
    /// The clock changed, so what is counted in cycles has to be looked at again.
    pub is_other_clock: bool,
    ports: [Port; PORTS],
    /// The levels that others make, and those that it sees.
    around: [u16; PORTS],
    levels: [u16; PORTS],
    pins: [Pin; PORTS * 16],
    /// What drives a pin that is given to one of the parts.
    routes: [Option<Signal>; PORTS * 16],
    watched: u128,
    remap: u32,
    remap_more: u32,
    edges_from: [u32; 4],
    /// Edges at pins: listened to, for events, rising, falling, and those that came.
    edges: [u32; 5],
    timers: [Timer; 4],
    serials: [Serial; 3],
    samplers: [Sampler; 2],
    movers: Mover,
    /// Transfers that a timer asked for.
    moves: u8,
    buses: [Bus; 2],
    wires: [Wire; 2],
    flash_waits: u32,
    flash_control: u32,
    /// The watchdog: what is written, its cycles, and the moment it bites.
    guard: (u32, u32, u32),
    guard_at: Option<u64>,
    is_open: bool,
    sum: u32,
    backup: [u32; 11],
    power: u32,
    clock: [u32; 11],
    pub changed: u64,
    pub stop: Option<Stop>,
    pub wants_reset: bool,
    /// An event for a processor that waits for one.
    pub event: bool,
    pub typed: Vec<u8>,
}

fn number(at: u32) -> u32 {
    at & 0x3FF
}

impl Parts {
    pub fn new(quartz: Option<f64>) -> Parts {
        let clocks = Clocks {
            control: 0x83,
            config: 0,
            listens: 0,
            fast: 0,
            slow: 0,
            memory: 0x14,
            backup: 0,
            status: 0x0C00_0000,
            quartz,
            quartz_ready: u64::MAX,
            lock_ready: u64::MAX,
        };
        let port = Port { modes: 0x4444_4444_4444_4444, out: 0, locks: 0 };
        let mut parts = Parts {
            clocks,
            hz: INNER,
            is_other_clock: true,
            ports: [port; PORTS],
            around: [0; PORTS],
            levels: [0; PORTS],
            pins: [Pin::Free; PORTS * 16],
            routes: [None; PORTS * 16],
            watched: 0,
            remap: 0,
            remap_more: 0,
            edges_from: [0; 4],
            edges: [0; 5],
            timers: [Timer::new(true), Timer::new(false), Timer::new(false), Timer::new(false)],
            serials: Default::default(),
            samplers: Default::default(),
            movers: Mover::default(),
            moves: 0,
            buses: Default::default(),
            wires: Default::default(),
            flash_waits: 0x30,
            flash_control: 0x80,
            guard: (0, 0xFFF, 0),
            guard_at: None,
            is_open: false,
            sum: !0,
            backup: [0; 11],
            power: 0,
            clock: [0; 11],
            changed: 0,
            stop: None,
            wants_reset: false,
            event: false,
            typed: Vec::new(),
        };
        // The pins for a debugger are held by weak resistors.
        parts.ports[0].modes = 0x8884_4444_4444_4444;
        parts.ports[0].out = 0xA000;
        parts.ports[1].modes = 0x4444_4444_4448_4444;
        parts.ports[1].out = 0x0010;
        parts
    }

    /// Begins again, but keeps what is around it and what a battery would keep.
    pub fn reset(&mut self, now: u64, why: u32) {
        let mut new = Parts::new(self.clocks.quartz);
        new.clocks.status = self.clocks.status & 0xFC00_0000 | why;
        (new.around, new.watched, new.levels) = (self.around, self.watched, self.levels);
        (new.backup, new.pins) = (self.backup, self.pins);
        for (new, old) in new.serials.iter_mut().zip(&mut self.serials) {
            new.said = std::mem::take(&mut old.said);
        }
        new.typed = std::mem::take(&mut self.typed);
        *self = new;
        self.see_clocks(now);
        self.route();
        self.see_pins(now);
    }

    // Clocks.

    /// Parts with a clock that aren't simulated.
    pub fn misses(&self) -> Vec<&'static str> {
        let c = self.clocks;
        let all = [
            (c.slow >> 11 & 1, "the window watchdog"),
            (c.slow >> 23 & 1, "USB"),
            (c.slow >> 25 & 1, "CAN"),
            (c.backup >> 15 & 1, "the clock with a battery"),
        ];
        all.into_iter().filter(|m| m.0 != 0).map(|m| m.1).collect()
    }

    fn speeds(&self) -> [u32; 3] {
        let c = self.clocks.config;
        let whole = [2, 4, 8, 16, 64, 128, 256, 512];
        let hclk = if c & 0x80 == 0 { 1 } else { whole[(c >> 4 & 7) as usize] };
        let part = |bits: u32| if bits & 4 == 0 { 1 } else { 2 << (bits & 3) };
        [hclk, part(c >> 8 & 7), part(c >> 11 & 7)]
    }

    fn quartz_is_ready(&self, now: u64) -> bool {
        self.clocks.control & 1 << 16 != 0 && now >= self.clocks.quartz_ready
    }

    fn lock_is_ready(&self, now: u64) -> bool {
        self.clocks.control & 1 << 24 != 0 && now >= self.clocks.lock_ready
    }

    fn see_clocks(&mut self, now: u64) {
        let c = self.clocks;
        let quartz = c.quartz.unwrap_or(INNER);
        let from = match (c.config & 1 << 16 != 0, c.config & 1 << 17 != 0) {
            (false, _) => INNER / 2.0,
            (true, false) => quartz,
            (true, true) => quartz / 2.0,
        };
        let times = f64::from((c.config >> 18 & 15).min(14) + 2);
        let core = match self.source(now) {
            1 => quartz,
            2 => from * times,
            _ => INNER,
        };
        let [whole, one, two] = self.speeds();
        let hz = core / f64::from(whole);
        let slow = |by: u32| u64::from(if by == 1 { 1 } else { by / 2 });
        for (k, t) in self.timers.iter_mut().enumerate() {
            let new = slow(if k == 0 { two } else { one });
            if t.slow != new {
                t.catch_up(now);
                t.slow = new;
            }
        }
        for (k, s) in self.serials.iter_mut().enumerate() {
            s.slow = u64::from(if k == 0 { two } else { one });
        }
        for (k, s) in self.buses.iter_mut().enumerate() {
            s.slow = u64::from(if k == 0 { two } else { one });
        }
        for w in &mut self.wires {
            w.slow = one.into();
        }
        for s in &mut self.samplers {
            s.half = u64::from(two * ((c.config >> 14 & 3) + 1));
        }
        if hz != self.hz {
            if let Some(at) = &mut self.guard_at {
                *at = now + ((*at - now.min(*at)) as f64 * hz / self.hz) as u64;
            }
            for ready in [&mut self.clocks.quartz_ready, &mut self.clocks.lock_ready] {
                if *ready != u64::MAX && *ready > now {
                    *ready = now + ((*ready - now) as f64 * hz / self.hz) as u64;
                }
            }
            self.hz = hz;
            self.is_other_clock = true;
        }
    }

    /// What the processor runs from: 0 its own clock, 1 the quartz, 2 the PLL.
    fn source(&self, now: u64) -> u32 {
        match self.clocks.config & 3 {
            1 if self.quartz_is_ready(now) => 1,
            2 if self.lock_is_ready(now) => 2,
            _ => 0,
        }
    }

    fn read_clocks(&self, at: u32, now: u64) -> u32 {
        let c = &self.clocks;
        match at {
            0x00 => {
                let ready = u32::from(self.quartz_is_ready(now)) << 17
                    | u32::from(self.lock_is_ready(now)) << 25;
                c.control | (c.control & 1) << 1 | ready
            }
            0x04 => c.config & !12 | self.source(now) << 2,
            0x08 => c.listens,
            0x14 => c.memory,
            0x18 => c.fast,
            0x1C => c.slow,
            // The slow quartz is ready as soon as it is wanted.
            0x20 => c.backup | (c.backup & 1) << 1,
            0x24 => c.status | (c.status & 1) << 1,
            _ => 0,
        }
    }

    fn write_clocks(&mut self, at: u32, value: u32, now: u64) {
        let hz = self.hz;
        let c = &mut self.clocks;
        match at {
            0x00 => {
                let new = value & !c.control;
                if new & 1 << 16 != 0 {
                    c.quartz_ready = match c.quartz {
                        Some(_) => now + (SWINGS * hz) as u64,
                        None => u64::MAX,
                    };
                }
                if new & 1 << 24 != 0 {
                    c.lock_ready = now + (LOCKS * hz) as u64;
                }
                c.control = value & 0x010D_00F9 | c.control & 0xFF00;
            }
            0x04 => c.config = value & 0x077F_FFF3,
            0x08 => c.listens = value & 0x1F00,
            0x0C | 0x10 => return self.renew(at == 0x0C, value, now),
            0x14 => c.memory = value,
            0x18 => c.fast = value,
            0x1C => c.slow = value,
            0x20 => c.backup = value & 0x1_8305,
            0x24 => {
                c.status = c.status & 0xFC00_0000 | value & 1;
                if value & 1 << 24 != 0 {
                    c.status &= 1;
                }
            }
            _ => {}
        }
        self.see_clocks(now);
    }

    /// Puts parts back to how they begin.
    fn renew(&mut self, is_fast: bool, which: u32, now: u64) {
        let bit = |k: usize| which >> k & 1 != 0;
        if is_fast {
            for k in (0..2).filter(|k| bit(9 + k)) {
                self.samplers[k] = Sampler::default();
            }
            if bit(11) {
                self.timers[0] = Timer::new(true);
            }
            if bit(12) {
                self.buses[0] = Bus::default();
            }
        } else {
            for k in (0..3).filter(|k| bit(*k)) {
                self.timers[k + 1] = Timer::new(false);
            }
            if bit(14) {
                self.buses[1] = Bus::default();
            }
            for k in (0..2).filter(|k| bit(21 + k)) {
                let around = self.wires[k].around;
                self.wires[k] = Wire::default();
                self.wires[k].around = around;
            }
        }
        for t in &mut self.timers {
            t.catch_up(now);
        }
        self.see_clocks(now);
        self.see_parts(now);
    }

    /// Whether the part at an address has its clock. None if no part is there.
    fn is_clocked(&self, at: u32) -> Option<bool> {
        let (one, two) =
            (|k: u32| self.clocks.slow >> k & 1 != 0, |k| self.clocks.fast >> k & 1 != 0);
        Some(match (at - 0x4000_0000) >> 10 {
            k @ 0x00..=0x02 => one(k),
            0x0A => one(27) || self.clocks.backup & 1 << 15 != 0,
            0x0B => one(11),
            0x0C | 0x40..=0x47 | 0x60..=0x6F => true,
            0x0E => one(14),
            0x11 => one(17),
            0x12 => one(18),
            0x15 => one(21),
            0x16 => one(22),
            0x17 | 0x18 => one(23),
            0x19 => one(25),
            0x1B => one(27),
            0x1C => one(28),
            _ => return self.is_clocked_fast(at, two),
        })
    }

    fn is_clocked_fast(&self, at: u32, two: impl Fn(u32) -> bool) -> Option<bool> {
        Some(match at >> 10 & 0xFF {
            0x40 => two(0),
            0x41 => true,
            k @ 0x42..=0x46 => two(k - 0x40),
            0x49 => two(9),
            0x4A => two(10),
            0x4B => two(11),
            0x4C => two(12),
            0x4E => two(14),
            0x80 => self.clocks.memory & 1 != 0,
            0x84 | 0x88 => true,
            0x8C => self.clocks.memory & 1 << 6 != 0,
            _ => return None,
        })
    }

    // Registers.

    /// None if nothing is at this address.
    pub fn read(&mut self, at: u32, now: u64) -> Option<u32> {
        if !self.is_clocked(at)? {
            // A part without its clock is deaf.
            return Some(0);
        }
        let k = number(at);
        Some(match (at - 0x4000_0000) >> 10 {
            t @ 0x00..=0x02 => self.timers[t as usize + 1].read(k, now),
            0x4B => self.timers[0].read(k, now),
            0x0A => match k {
                // It is always ready.
                0x04 => self.clock[1] | 0x28,
                _ => self.clock.get(k as usize / 4).copied().unwrap_or(0),
            },
            0x0C => match k {
                0x04 => self.guard.0,
                0x08 => self.guard.1,
                _ => 0,
            },
            0x0E => self.buses[1].read(k),
            s @ (0x11 | 0x12) => self.serials[s as usize - 0x10].read(k),
            0x4E => self.serials[0].read(k),
            w @ (0x15 | 0x16) => self.wires[w as usize - 0x15].read(k, now),
            0x1B => self.backup.get(k as usize / 4).copied().unwrap_or(0),
            0x1C => {
                if k == 0 {
                    self.power
                } else {
                    0
                }
            }
            0x40 => match k {
                0x04 => self.remap,
                0x08..=0x14 => self.edges_from[(k as usize - 8) / 4],
                0x1C => self.remap_more,
                _ => 0,
            },
            0x41 => match k {
                0x00..=0x0C => self.edges[k as usize / 4],
                0x14 => self.edges[4],
                _ => 0,
            },
            p @ 0x42..=0x46 => {
                let p = p as usize - 0x42;
                let port = &self.ports[p];
                match k {
                    0x00 => port.modes as u32,
                    0x04 => (port.modes >> 32) as u32,
                    0x08 => self.levels[p].into(),
                    0x0C => port.out.into(),
                    0x18 => port.locks,
                    _ => 0,
                }
            }
            s @ (0x49 | 0x4A) => self.samplers[s as usize - 0x49].read(k),
            0x4C => self.buses[0].read(k),
            0x80 => self.movers.read(k),
            0x84 => self.read_clocks(k, now),
            0x88 => match k {
                0x00 => self.flash_waits | (self.flash_waits & 0x10) << 1,
                0x10 => self.flash_control,
                0x1C => 0x03FF_FFFC,
                0x20 => !0,
                _ => 0,
            },
            0x8C => {
                if k == 0 {
                    self.sum
                } else {
                    0
                }
            }
            _ => 0,
        })
    }

    /// Gives whether anything is at this address.
    pub fn write(&mut self, at: u32, value: u32, now: u64) -> bool {
        match self.is_clocked(at) {
            None => return false,
            Some(false) => return true,
            Some(true) => {}
        }
        let k = number(at);
        let place = (at - 0x4000_0000) >> 10;
        match place {
            0x00..=0x02 | 0x4B => {
                let t = if place == 0x4B { 0 } else { place as usize + 1 };
                self.timers[t].write(k, value, now);
                self.see_happened(now);
                self.see_parts(now);
            }
            0x0A => {
                if let Some(place) = self.clock.get_mut(k as usize / 4) {
                    *place = value & 0xFFFF;
                }
            }
            0x0C => self.write_guard(k, value, now),
            0x0E | 0x4C => {
                self.buses[usize::from(place == 0x0E)].write(k, value, now);
                self.see_parts(now);
            }
            0x11 | 0x12 | 0x4E => {
                let s = if place == 0x4E { 0 } else { place as usize - 0x10 };
                self.serials[s].write(k, value, now);
                self.see_parts(now);
            }
            0x15 | 0x16 => {
                self.wires[place as usize - 0x15].write(k, value, now);
                self.see_parts(now);
            }
            0x1B => {
                if let Some(place) = self.backup.get_mut(k as usize / 4) {
                    *place = value & 0xFFFF;
                }
            }
            0x1C if k == 0 => self.power = value & 0x1F3,
            0x40 => {
                match k {
                    0x04 => self.remap = value,
                    0x08..=0x14 => self.edges_from[(k as usize - 8) / 4] = value & 0xFFFF,
                    0x1C => self.remap_more = value,
                    _ => {}
                }
                self.route();
                self.see_pins(now);
            }
            0x41 => match k {
                0x00..=0x0C => self.edges[k as usize / 4] = value & 0xF_FFFF,
                0x10 => self.edge(value & self.edges[0], now),
                0x14 => self.edges[4] &= !value,
                _ => {}
            },
            0x42..=0x46 => self.write_port(place as usize - 0x42, k, value, now),
            0x49 | 0x4A => self.samplers[place as usize - 0x49].write(k, value, now),
            0x80 => self.movers.write(k, value),
            0x84 => self.write_clocks(k, value, now),
            0x88 => match k {
                0x00 => self.flash_waits = value & 0x1F,
                // Programs that write to their own flash aren't followed.
                0x10 => self.flash_control = value,
                _ => {}
            },
            0x8C => match k {
                0x00 => {
                    self.sum = (0..32).fold(self.sum ^ value, |s, _| {
                        if s >> 31 != 0 { s << 1 ^ 0x04C1_1DB7 } else { s << 1 }
                    });
                }
                0x08 if value & 1 != 0 => self.sum = !0,
                _ => {}
            },
            _ => {}
        }
        true
    }

    /// Whether nothing else follows from reading a register, or from writing it.
    pub fn is_quiet(at: u32, is_read: bool) -> bool {
        let place = (at - 0x4000_0000) >> 10;
        let is_port = (0x42..=0x46).contains(&place);
        let is_status = matches!((place, at & 0x3FF), (0x0E | 0x4C, 0x08) | (0x15 | 0x16, 0x14));
        let is_plain = matches!(place, 0x40 | 0x41 | 0x80 | 0x84 | 0x88) || at & 0x3FF == 0;
        is_port || is_read && (is_status || is_plain)
    }

    pub fn waits(&self) -> u64 {
        u64::from(self.flash_waits & 7)
    }

    fn write_guard(&mut self, at: u32, value: u32, now: u64) {
        match at {
            0x00 => {
                match value & 0xFFFF {
                    0x5555 => self.is_open = true,
                    0xAAAA => self.guard_at = self.guard_at.map(|_| now),
                    0xCCCC => self.guard_at = Some(now),
                    _ => {}
                }
                if self.guard_at == Some(now) {
                    let ticks =
                        f64::from(4u32 << self.guard.0.min(6)) * f64::from(self.guard.1 + 1);
                    self.guard_at = Some(now + (ticks / SLOW * self.hz) as u64);
                }
            }
            0x04 if self.is_open => self.guard.0 = value & 7,
            0x08 if self.is_open => self.guard.1 = value & 0xFFF,
            _ => {}
        }
    }

    // Pins.

    fn write_port(&mut self, p: usize, at: u32, value: u32, now: u64) {
        let port = &mut self.ports[p];
        let was = port.out;
        match at {
            0x00 | 0x04 => {
                let shift = at * 8;
                // Pins that are locked keep what they do.
                let locked = if port.locks & 1 << 16 != 0 { port.locks & 0xFFFF } else { 0 };
                let kept = (0..16).fold(0u64, |all, k| {
                    all | if locked >> k & 1 != 0 { 15 << (4 * k) } else { 0 }
                });
                let half = 0xFFFF_FFFFu64 << shift & !kept;
                port.modes = port.modes & !half | u64::from(value) << shift & half;
                self.route();
                self.see_pins(now);
                return;
            }
            0x0C => port.out = value as u16,
            0x10 => port.out = port.out & !((value >> 16) as u16) | value as u16,
            0x14 => port.out &= !(value as u16),
            0x18 => port.locks = value & 0x1_FFFF,
            _ => {}
        }
        let mut other = was ^ port.out;
        let mut is_other = false;
        while other != 0 {
            is_other |= self.see_pin(p * 16 + other.trailing_zeros() as usize, now);
            other &= other - 1;
        }
        if is_other {
            self.see_port(p, now);
        }
    }

    /// Finds which part drives each pin that is given to one.
    fn route(&mut self) {
        for pin in 0..PORTS * 16 {
            let mode = self.ports[pin / 16].modes >> (4 * (pin % 16)) & 15;
            self.routes[pin] = if mode & 3 != 0 && mode & 8 != 0 { self.signal(pin) } else { None };
        }
    }

    /// The signals that can be at a pin, by the table of the data sheet.
    fn signals(&self, pin: usize) -> [Option<Signal>; 3] {
        use Signal::{Clock, Out, Send, Wave, WireClock, WireLine};
        let map = self.remap;
        let bit = |k: u32| map >> k & 1;
        let (one, two, three) = (map >> 6 & 3, map >> 8 & 3, map >> 10 & 3);
        let wave = |on: bool, t: u8, k: u8| on.then_some(Wave(t, k, false));
        let not = |on: bool, k: u8| on.then_some(Wave(0, k, true));
        let a = match pin {
            0 => wave(two & 1 == 0, 1, 0),
            1 => wave(two & 1 == 0, 1, 1),
            2 => wave(two < 2, 1, 2),
            3 => wave(two < 2, 1, 3),
            6 => wave(three == 0, 2, 0),
            7 => wave(three == 0, 2, 1),
            8..=11 => wave(one < 3, 0, pin as u8 - 8),
            15 => wave(two & 1 != 0, 1, 0),
            16 => wave(three != 3, 2, 2),
            17 => wave(three != 3, 2, 3),
            19 => wave(two & 1 != 0, 1, 1),
            20 => wave(three == 2, 2, 0),
            21 => wave(three == 2, 2, 1),
            22..=25 => wave(bit(12) == 0, 3, pin as u8 - 22),
            26 => wave(two >= 2, 1, 2),
            27 => wave(two >= 2, 1, 3),
            29 => not(one == 0, 0),
            30 => not(one == 0, 1),
            31 => not(one == 0, 2),
            38..=41 => wave(three == 3, 2, pin as u8 - 38),
            60..=63 => wave(bit(12) != 0, 3, pin as u8 - 60),
            _ => None,
        };
        let b = match pin {
            2 => Some(Send(1)).filter(|_| bit(3) == 0),
            5 => Some(Clock(0)).filter(|_| bit(0) == 0),
            7 => Some(Out(0)).filter(|_| bit(0) == 0),
            9 => Some(Send(0)).filter(|_| bit(2) == 0),
            16 => not(one == 1, 1),
            17 => not(one == 1, 2),
            19 => Some(Clock(0)).filter(|_| bit(0) != 0),
            21 => Some(Out(0)).filter(|_| bit(0) != 0),
            22 => Some(WireClock(0)).filter(|_| bit(1) == 0),
            23 => Some(WireLine(0)).filter(|_| bit(1) == 0),
            24 => Some(WireClock(0)).filter(|_| bit(1) != 0),
            25 => Some(WireLine(0)).filter(|_| bit(1) != 0),
            26 => Some(WireClock(1)),
            27 => Some(WireLine(1)),
            29 => Some(Clock(1)),
            31 => Some(Out(1)),
            42 => Some(Send(2)).filter(|_| map >> 4 & 3 == 1),
            _ => None,
        };
        let c = match pin {
            7 => not(one == 1, 0),
            22 => Some(Send(0)).filter(|_| bit(2) != 0),
            26 => Some(Send(2)).filter(|_| map >> 4 & 3 == 0),
            _ => None,
        };
        [a, b, c]
    }

    fn is_working(&self, signal: Signal) -> bool {
        let slow = |k: u32| self.clocks.slow >> k & 1 != 0;
        let fast = |k: u32| self.clocks.fast >> k & 1 != 0;
        match signal {
            Signal::Wave(0, ..) => fast(11),
            Signal::Wave(t, ..) => slow(u32::from(t) - 1),
            Signal::Send(0) => fast(14),
            Signal::Send(k) => slow(16 + u32::from(k)),
            Signal::Clock(k) | Signal::Out(k) => {
                (if k == 0 { fast(12) } else { slow(14) }) && self.buses[usize::from(k)].leads()
            }
            Signal::WireClock(k) | Signal::WireLine(k) => {
                slow(21 + u32::from(k)) && self.wires[usize::from(k)].is_on()
            }
        }
    }

    /// The one that drives a pin: the first that works, or else the first that could.
    fn signal(&self, pin: usize) -> Option<Signal> {
        let all = self.signals(pin);
        let drives = |s: &Signal| {
            self.is_working(*s)
                && match *s {
                    Signal::Wave(t, k, not) => self.timers[usize::from(t)].drives(k.into(), not),
                    Signal::Send(k) => self.serials[usize::from(k)].output(0).is_some(),
                    _ => true,
                }
        };
        let found = all.iter().flatten().find(|s| drives(s));
        found.or(all.iter().flatten().find(|s| self.is_working(**s))).copied()
    }

    fn signal_level(&self, signal: Signal, now: u64) -> Option<bool> {
        match signal {
            Signal::Wave(t, k, not) => self.timers[usize::from(t)].level(k.into(), not),
            Signal::Send(k) => self.serials[usize::from(k)].output(now),
            Signal::Clock(k) => Some(self.buses[usize::from(k)].clock()),
            Signal::Out(k) => Some(self.buses[usize::from(k)].output()),
            Signal::WireClock(k) => Some(self.wires[usize::from(k)].clock),
            Signal::WireLine(k) => Some(self.wires[usize::from(k)].line),
        }
    }

    /// Finds what a pin does now. Gives whether that is something else than before.
    fn see_pin(&mut self, pin: usize, now: u64) -> bool {
        let port = &self.ports[pin / 16];
        let mode = port.modes >> (4 * (pin % 16)) & 15;
        let out = port.out >> (pin % 16) & 1 != 0;
        let does = match (mode & 3, mode >> 2) {
            (0, 2) => {
                if out {
                    Pin::Up
                } else {
                    Pin::Down
                }
            }
            (0, _) => Pin::Free,
            (_, kind) => {
                let level = if kind & 2 == 0 {
                    Some(out)
                } else {
                    self.routes[pin].and_then(|s| self.signal_level(s, now))
                };
                match (level, kind & 1 != 0) {
                    (Some(false), _) => Pin::Low,
                    (Some(true), false) => Pin::High,
                    _ => Pin::Free,
                }
            }
        };
        if does == self.pins[pin] {
            return false;
        }
        self.pins[pin] = does;
        if self.watched >> pin & 1 != 0 {
            self.changed = now;
            self.stop.get_or_insert(Stop::Pins);
        }
        true
    }

    fn see_pins(&mut self, now: u64) {
        for pin in 0..PORTS * 16 {
            self.see_pin(pin, now);
        }
        for (k, s) in self.serials.iter_mut().enumerate() {
            s.is_watched = false;
            for pin in 0..PORTS * 16 {
                s.is_watched |=
                    self.routes[pin] == Some(Signal::Send(k as u8)) && self.watched >> pin & 1 != 0;
            }
        }
        self.see_levels(now);
    }

    /// Looks again at pins that one of the parts drives.
    fn see_parts(&mut self, now: u64) {
        let was = self.routes;
        self.route();
        if was != self.routes {
            return self.see_pins(now);
        }
        self.see_routed(now);
    }

    fn see_routed(&mut self, now: u64) {
        let mut others = 0u8;
        for pin in 0..PORTS * 16 {
            if self.routes[pin].is_some() && self.see_pin(pin, now) {
                others |= 1 << (pin / 16);
            }
        }
        for p in 0..PORTS {
            if others >> p & 1 != 0 {
                self.see_port(p, now);
            }
        }
    }

    pub fn pin(&self, pin: usize) -> Pin {
        self.pins[pin]
    }

    pub fn watch(&mut self, pins: u128, now: u64) {
        self.watched = pins;
        self.see_pins(now);
    }

    pub fn set_level(&mut self, pin: usize, level: bool, now: u64) {
        let bit = 1u16 << (pin % 16);
        let around = &mut self.around[pin / 16];
        *around = if level { *around | bit } else { *around & !bit };
        let (p, k) = (pin / 16, pin % 16);
        let new = self.level_at(p, k);
        if new != (self.levels[p] >> k & 1 != 0) {
            self.levels[p] ^= bit;
            self.see_edge(p, k, new, now);
        }
    }

    /// Works out which level each pin has, and tells those who listen.
    fn see_levels(&mut self, now: u64) {
        // A pin that lets go of a line can change what is seen at once, so this goes round.
        (0..PORTS).for_each(|p| self.see_port(p, now));
    }

    fn see_port(&mut self, p: usize, now: u64) {
        let levels = (0..16).fold(0, |all, k| all | u16::from(self.level_at(p, k)) << k);
        let mut other = levels ^ self.levels[p];
        self.levels[p] = levels;
        while other != 0 {
            let k = other.trailing_zeros() as usize;
            other &= other - 1;
            self.see_edge(p, k, levels >> k & 1 != 0, now);
        }
    }

    fn level_at(&self, p: usize, k: usize) -> bool {
        let pin = p * 16 + k;
        let is_watched = self.watched >> pin & 1 != 0;
        let is_analog = self.ports[p].modes >> (4 * k) & 15 == 0;
        match self.pins[pin] {
            Pin::High => true,
            Pin::Low => false,
            _ if is_analog => false,
            _ if is_watched => self.around[p] >> k & 1 != 0,
            Pin::Up => true,
            Pin::Down => false,
            // Nothing is there, so it stays.
            Pin::Free => self.levels[p] >> k & 1 != 0,
        }
    }

    fn see_edge(&mut self, p: usize, k: usize, level: bool, now: u64) {
        let from = self.edges_from[k / 4] >> (4 * (k % 4)) & 15;
        if from as usize == p {
            let wanted = self.edges[if level { 2 } else { 3 }] >> k & 1 != 0;
            if wanted {
                self.edge(1 << k, now);
            }
        }
        let pin = p * 16 + k;
        for signal in self.signals(pin).into_iter().flatten() {
            if let Signal::Wave(t, channel, false) = signal
                && self.is_working(signal)
            {
                self.timers[usize::from(t)].see(channel.into(), level, now);
            }
        }
        let bit = |k: u32| self.remap >> k & 1 != 0;
        let hears = match pin {
            10 if !bit(2) => Some(0),
            23 if bit(2) => Some(0),
            3 if !bit(3) => Some(1),
            27 if self.remap >> 4 & 3 == 0 => Some(2),
            43 if self.remap >> 4 & 3 == 1 => Some(2),
            _ => None,
        };
        if let Some(s) = hears {
            self.serials[s].see(level, now);
        }
        match pin {
            6 if !bit(0) => self.buses[0].input = level,
            20 if bit(0) => self.buses[0].input = level,
            30 => self.buses[1].input = level,
            _ => {}
        }
        let wire = match pin {
            22 | 23 if !bit(1) => Some((0, pin - 22)),
            24 | 25 if bit(1) => Some((0, pin - 24)),
            26 | 27 => Some((1, pin - 26)),
            _ => None,
        };
        if let Some((w, which)) = wire {
            self.wires[w].see(which, level, now);
        }
    }

    /// Edges that the program listens to.
    fn edge(&mut self, lines: u32, now: u64) {
        self.edges[4] |= lines & (self.edges[0] | self.edges[1]);
        self.event |= lines & self.edges[1] != 0;
        for s in &mut self.samplers {
            if lines & 1 << 11 != 0 && s.trigger() == Some(6) {
                s.start(now);
            }
        }
    }

    // Time.

    pub fn next(&self) -> u64 {
        let mut next = self.guard_at.unwrap_or(u64::MAX);
        for ready in [self.clocks.quartz_ready, self.clocks.lock_ready] {
            // Zero is one that is ready already.
            next = if ready == 0 { next } else { next.min(ready) };
        }
        next = self.timers.iter().fold(next, |n, t| n.min(t.next()));
        next = self.serials.iter().fold(next, |n, s| n.min(s.next()));
        next = self.samplers.iter().fold(next, |n, s| n.min(s.next()));
        next = self.buses.iter().fold(next, |n, s| n.min(s.next()));
        self.wires.iter().fold(next, |n, s| n.min(s.next()))
    }

    /// Does all that is due.
    pub fn look(&mut self, now: u64) {
        for ready in [&mut self.clocks.quartz_ready, &mut self.clocks.lock_ready] {
            if *ready <= now && *ready != 0 {
                *ready = 0;
                self.is_other_clock = true;
            }
        }
        if self.is_other_clock {
            self.see_clocks(now);
        }
        if self.guard_at.is_some_and(|at| at <= now) {
            self.wants_reset = true;
            return;
        }
        let mut is_other = false;
        for t in &mut self.timers {
            if t.next() <= now {
                t.catch_up(now);
                is_other = true;
            }
        }
        self.see_happened(now);
        for k in 0..self.serials.len() {
            if self.serials[k].next() <= now {
                self.serials[k].look(now);
                is_other = true;
            }
        }
        for b in &mut self.buses {
            if b.next() <= now {
                b.look(now);
                is_other = true;
            }
        }
        for w in &mut self.wires {
            if w.next() <= now {
                w.look(now);
                is_other = true;
            }
        }
        for s in &mut self.samplers {
            if s.next() <= now
                && let Some(channel) = s.look(now)
            {
                let source = match channel {
                    16 => Source::Warmth,
                    17 => Source::Band,
                    k => Source::Pin(k),
                };
                self.stop = Some(Stop::Sample(source, Reference::Supply));
            }
        }
        if is_other {
            self.see_routed(now);
        }
    }

    /// Passes on what the timers did.
    fn see_happened(&mut self, now: u64) {
        /// The channels of the mover for the updates and compares of each timer.
        const MOVES: [[u8; 5]; 4] =
            [[5, 2, 3, 6, 4], [2, 5, 7, 1, 7], [3, 6, 0, 2, 3], [7, 1, 4, 5, 0]];
        for t in 0..4 {
            let happened = std::mem::take(&mut self.timers[t].happened);
            if happened == 0 {
                continue;
            }
            let moves = self.timers[t].transfers(happened);
            for (k, channel) in MOVES[t].into_iter().enumerate() {
                if moves >> k & 1 != 0 && channel != 0 {
                    self.moves |= 1 << (channel - 1);
                }
            }
            for s in &mut self.samplers {
                let begins = match s.trigger() {
                    Some(k @ 0..=2) => t == 0 && happened >> (k + 1) & 1 != 0,
                    Some(3) => t == 1 && happened & 4 != 0,
                    Some(4) => t == 2 && self.timers[t].sends_out(happened),
                    Some(5) => t == 3 && happened & 16 != 0,
                    _ => false,
                };
                if begins {
                    s.start(now);
                }
            }
        }
        let wants = |t: usize| {
            self.samplers.iter().any(|s| match s.trigger() {
                Some(0..=2) => t == 0,
                Some(3) => t == 1,
                Some(4) => t == 2,
                Some(5) => t == 3,
                _ => false,
            })
        };
        let wanted = [0, 1, 2, 3].map(wants);
        for (t, is_wanted) in self.timers.iter_mut().zip(wanted) {
            t.is_wanted = is_wanted;
        }
    }

    /// The next thing that is to be moved without the processor.
    pub fn next_move(&mut self) -> Option<Move> {
        if self.movers.channels.iter().all(|c| !c.is_on()) {
            return None;
        }
        let mut asked = self.moves;
        let mut ask = |channel: u8, is_asked: bool| asked |= u8::from(is_asked) << (channel - 1);
        ask(1, self.samplers[0].is_new);
        for (k, (out, into)) in [(4, 5), (7, 6), (2, 3)].into_iter().enumerate() {
            let (sends, hears) = self.serials[k].transfers();
            ask(out, sends && self.is_working(Signal::Send(k as u8)));
            ask(into, hears);
        }
        for (k, (out, into)) in [(3, 2), (5, 4)].into_iter().enumerate() {
            let (sends, hears) = self.buses[k].transfers();
            ask(out, sends);
            ask(into, hears);
        }
        for (k, (out, into)) in [(6, 7), (4, 5)].into_iter().enumerate() {
            let (sends, hears) = self.wires[k].transfers();
            ask(out, sends);
            ask(into, hears);
        }
        let first = self.movers.first(asked)?;
        self.moves &= !(1 << first);
        if first == 0 {
            self.samplers[0].is_new = false;
        }
        Some(self.movers.take(first))
    }

    /// The lines that ask for the processor, as in the table of the data sheet.
    pub fn lines(&self) -> u128 {
        let mut lines = 0u128;
        let mut ask = |k: u32, is_asked: bool| lines |= u128::from(is_asked) << k;
        let edges = self.edges[4] & self.edges[0];
        (0..5).for_each(|k| ask(6 + k, edges >> k & 1 != 0));
        ask(23, edges & 0x3E0 != 0);
        ask(40, edges & 0xFC00 != 0);
        let moved = self.movers.asks();
        (0..7).for_each(|k| ask(11 + k, moved >> k & 1 != 0));
        ask(18, self.samplers.iter().any(Sampler::asks));
        let first = self.timers[0].asks();
        ask(25, first & 1 != 0);
        ask(26, first & 0x60 != 0);
        ask(27, first & 0x1E != 0);
        (1..4).for_each(|t| ask(27 + t as u32, self.timers[t].asks() != 0));
        for (k, w) in self.wires.iter().enumerate() {
            let (events, wrong) = w.asks();
            ask(31 + 2 * k as u32, events);
            ask(32 + 2 * k as u32, wrong);
        }
        (0..2).for_each(|k| ask(35 + k as u32, self.buses[k].asks()));
        (0..3).for_each(|k| ask(37 + k as u32, self.serials[k].asks()));
        lines
    }

    /// Answers the question for a voltage, as a part of the whole.
    pub fn give(&mut self, part: f64) {
        for s in &mut self.samplers {
            s.give(part);
        }
    }

    /// Takes what was said over all serial ports.
    pub fn said(&mut self) -> Vec<u8> {
        self.serials.iter_mut().flat_map(|s| std::mem::take(&mut s.said)).collect()
    }

    /// Types something, to the first serial port that listens.
    pub fn hear(&mut self, bytes: &[u8], now: u64) {
        self.typed.extend(bytes);
        self.pass_on(now);
    }

    pub fn pass_on(&mut self, now: u64) {
        if self.typed.is_empty() {
            return;
        }
        if let Some(s) = self.serials.iter_mut().find(|s| s.hears_on()) {
            s.typed.extend(self.typed.drain(..));
            s.listen(now);
        }
    }
}
