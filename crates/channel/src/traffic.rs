//! What goes over the lines of each bus: how quick the bits are, what drives them, what takes them,
//! and how much a receiver has to see.
//!
//! Limits are only here where a standard or a maker says them. Where none could be read, the eye is
//! shown without a verdict.

use ecad_intent::{Bus, Duty, MemoryKind};
use ecad_wave::Complex;

/// The least that a receiver has to see: a height in volts, for a part of the time of a bit.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Limit {
    pub volts: f64,
    pub part: f64,
    /// Who says so.
    pub from: &'static str,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Traffic {
    /// In bits per second on each line.
    pub speed: f64,
    /// From 10 % to 90 %, in seconds.
    pub edge: f64,
    /// Of the driver, for each line.
    pub ohms: f64,
    /// Between a one and a zero without any load. Of a pair, between its lines.
    pub volts: f64,
    /// How large a bit is that is the same as the one before it, against one that changes. Senders of quick
    /// serial lines make it smaller, as lossy lines carry it better.
    pub again: f64,
    /// What a receiver ends each line with.
    pub end: Option<f64>,
    /// What each pin holds at both ends, in farads, and the time that a signal needs through its package,
    /// in seconds.
    pub pin: (f64, f64),
    pub limit: Option<Limit>,
}

const MEGA: f64 = 1e6;
const PICO: f64 = 1e-12;
/// 3.5 dB less, as PCI Express at 2.5 and 5 GT/s and USB 3 at 5 Gbit/s have it.
const SOFTER: f64 = 0.668;

impl Traffic {
    /// `None` for signals that are no plain ones and zeros, such as Ethernet and antennas, and for those
    /// that nothing is known of. `duty` is what the line does at a memory.
    pub fn of(bus: Bus, duty: Option<Duty>) -> Option<Traffic> {
        let edge = bus.needs().edge * PICO;
        let general = Traffic {
            speed: 0.0,
            edge,
            ohms: 50.0,
            volts: 0.0,
            again: 1.0,
            end: None,
            pin: (1.0 * PICO, 30.0 * PICO),
            limit: None,
        };
        let limit = |volts, part, from| Some(Limit { volts, part, from });
        // Without an end, inputs of plain logic want 30 % and 70 % of the supply.
        let logic = |speed: f64, volts: f64, ohms: f64, farads: f64| {
            let limit = limit(0.4 * volts, 0.5, "inputs of CMOS chips want 30 % and 70 % of the supply");
            Some(Traffic { speed, volts, ohms, pin: (farads, 30.0 * PICO), limit, ..general })
        };
        let pair = |speed: f64, volts: f64, limit| Some(Traffic { speed, volts, end: Some(50.0), limit, ..general });
        match bus {
            Bus::Memory(kind) => memory(kind, duty, general),
            // Section 7.1.2: 45 ohms at both ends, 400 mV at the receiver.
            Bus::Usb2 => {
                let limit = limit(0.3, 0.3, "the USB-IF: a receiver has to take 150 mV each way");
                Some(Traffic { speed: 480.0 * MEGA, volts: 1.6, ohms: 45.0, end: Some(45.0), limit, pin: (3.0 * PICO, 30.0 * PICO), ..general })
            }
            Bus::UsbFull => logic(12.0 * MEGA, 3.3, 45.0, 10.0 * PICO),
            Bus::Usb3 => pair(5000.0 * MEGA, 2.0, None).map(|t| Traffic { again: SOFTER, ..t }),
            // Without the help that receivers of 8 GT/s and more give themselves.
            Bus::Pcie => {
                let limit = limit(0.12, 0.6, "PCI Express 2.1: 120 mV for 0.6 of a bit at 5 GT/s");
                pair(5000.0 * MEGA, 1.6, limit).map(|t| Traffic { again: SOFTER, ..t })
            }
            Bus::Sata => pair(6000.0 * MEGA, 1.6, None),
            Bus::DisplayPort => pair(5400.0 * MEGA, 1.6, None),
            Bus::Hdmi => pair(3400.0 * MEGA, 2.0, None),
            Bus::Serial => pair(5000.0 * MEGA, 1.6, None),
            Bus::Mipi => pair(1000.0 * MEGA, 0.8, limit(0.14, 0.3, "MIPI D-PHY: a receiver has to take 70 mV each way")),
            Bus::Lvds => pair(600.0 * MEGA, 1.4, limit(0.2, 0.3, "TIA-644: a receiver has to take 100 mV each way")),
            Bus::Rgmii => logic(250.0 * MEGA, 2.5, 45.0, 3.0 * PICO),
            Bus::SdCard => logic(208.0 * MEGA, 1.8, 45.0, 5.0 * PICO),
            Bus::Qspi => logic(133.0 * MEGA, 3.3, 45.0, 5.0 * PICO),
            Bus::Spi => logic(50.0 * MEGA, 3.3, 45.0, 5.0 * PICO),
            Bus::Clock | Bus::ClockPair | Bus::Ethernet | Bus::Crystal | Bus::Radio => None,
            Bus::Switching | Bus::Slow | Bus::Unknown => None,
        }
    }

    /// The same at another speed. Edges are taken along, as faster chips have faster ones.
    pub fn at(self, speed: f64) -> Traffic {
        Traffic { speed, edge: self.edge * self.speed / speed, ..self }
    }

    /// What the sender makes of each frequency with [`Traffic::again`].
    pub fn shape(&self, hertz: f64) -> Complex {
        let late = Complex::polar(1.0, -(360.0 * hertz * self.bit()) % 360.0);
        Complex::from((1.0 + self.again) / 2.0) - late * Complex::from((1.0 - self.again) / 2.0)
    }

    pub fn bit(&self) -> f64 {
        1.0 / self.speed
    }
}

fn memory(kind: MemoryKind, duty: Option<Duty>, general: Traffic) -> Option<Traffic> {
    let limit = |volts, part, from| Some(Limit { volts, part, from });
    let ram = |speed: f64, volts, ohms, end, farads: f64, limit| {
        let pin = (farads * PICO, 30.0 * PICO);
        // Commands come once for each clock, and end where the board ends them, as clocks do. Those and
        // strobes are pairs, which no limit is known for.
        let (speed, end, volts, limit) = match duty {
            Some(Duty::Command) => (speed / 2.0, None, volts, None),
            Some(Duty::Clock) => (speed, None, 2.0 * volts, None),
            Some(Duty::Strobe) => (speed, end, 2.0 * volts, None),
            Some(_) => (speed, end, volts, limit),
            // Only its name says that it belongs to a memory, so it could be any of these.
            None => (speed, end, volts, None),
        };
        Some(Traffic { speed: speed * MEGA, volts, ohms, end, pin, limit, ..general })
    };
    match kind {
        MemoryKind::Sdram | MemoryKind::Octal | MemoryKind::Ddr1 | MemoryKind::Unknown => None,
        MemoryKind::Ddr2 => ram(800.0, 1.8, 20.0, Some(75.0), 3.0, None),
        MemoryKind::Lpddr3 => ram(1600.0, 1.2, 34.0, Some(120.0), 1.5, None),
        // 10 ps before the strobe at 150 mV and 45 ps after it at 100 mV, of 625 ps.
        MemoryKind::Ddr3 => {
            let from = "DDR3-1600: 150 mV for 10 ps before the strobe, 100 mV for 45 ps after it";
            let mut t = ram(1600.0, 1.5, 34.0, Some(60.0), 2.3, limit(0.3, 0.09, from))?;
            if duty == Some(Duty::Command) {
                // Of 1250 ps.
                let from = "DDR3-1600: 150 mV for 170 ps before the clock, 100 mV for 120 ps after it";
                t.limit = limit(0.3, 0.23, from);
                t.pin.0 = 1.2 * PICO;
            }
            Some(t)
        }
        MemoryKind::Ddr4 => {
            let from = "DDR4-2666: the mask of the receiver, 120 mV for 0.22 of a bit";
            let mut t = ram(2666.0, 1.2, 34.0, Some(48.0), 1.15, limit(0.12, 0.22, from))?;
            if duty == Some(Duty::Command) {
                // 55 ps before the clock at 90 mV and 80 ps after it at 65 mV, of 750 ps.
                let from = "DDR4-2666: 90 mV for 55 ps before the clock, 65 mV for 80 ps after it";
                t.limit = limit(0.18, 0.18, from);
                t.pin.0 = 0.7 * PICO;
            }
            Some(t)
        }
        MemoryKind::Lpddr4 => {
            let from = "LPDDR4-3200: the mask of the receiver, 140 mV for 0.25 of a bit";
            // It pulls down with 40 ohms, and up to a third of 1.1 V.
            ram(3200.0, 0.73, 40.0, Some(40.0), 1.0, limit(0.14, 0.25, from))
        }
        MemoryKind::Ddr5 => ram(4800.0, 1.1, 34.0, Some(48.0), 0.9, None),
        MemoryKind::Lpddr5 => ram(6400.0, 0.5, 40.0, Some(40.0), 0.8, None),
    }
}
