//! All processors of this crate in one form, with what a circuit has to know about them.

use crate::arm::{name_of, pin_of};
use crate::{Arm, Avr, Firmware, Model, Pin, Place, Stm32, Stop};

/// A processor that can run its program here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Chip {
    Avr(Model),
    Stm32(Stm32),
}

/// What a pad of a chip is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Leg {
    Pin(usize),
    /// Only for the converter.
    Analog(usize),
    Reference,
    /// A pin that holds the chip in reset while it is low. On an AVR it is one of the others too.
    Reset,
    /// While it is high at the start, the chip runs what its maker put in and not the program.
    Boot,
}

/// Typical values from the data sheet.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Facts {
    /// Where a pin sees high and low, as parts of the supply.
    pub sees: (f64, f64),
    /// The supply at which it starts, and below which it is switched off.
    pub least: (f64, f64),
    /// What a pin resists that drives, and its weak resistors, in ohms.
    pub pin: f64,
    pub pull: f64,
    /// The resistor that holds the reset pin up.
    pub reset: f64,
    /// The voltage that it makes inside, and that of its sensor for the temperature at 25 °C.
    pub band: f64,
    pub warmth: f64,
    /// Cycles per second without a quartz, and those of a quartz that says nothing.
    pub inner: f64,
    pub usual: f64,
    /// The quartz that it can take.
    pub quartz: (f64, f64),
}

/// `VOL` of the AVR is 0.45 to 0.5 V at 20 mA, and its weak resistor gives 138 µA at 5 V.
const AVR: Facts = Facts {
    sees: (0.52, 0.43),
    least: (2.7, 2.65),
    pin: 24.0,
    pull: 36e3,
    reset: 40e3,
    band: 1.1,
    warmth: 0.314,
    inner: 8e6,
    usual: 16e6,
    quartz: (3e4, 2.1e7),
};
/// From DS5319. The thresholds lie in the middle between those that are promised, 200 mV apart.
const STM32F1: Facts = Facts {
    sees: (0.48, 0.42),
    least: (1.92, 1.88),
    pin: 25.0,
    pull: 40e3,
    reset: 40e3,
    band: 1.2,
    warmth: 1.43,
    inner: 8e6,
    usual: 8e6,
    quartz: (1e6, 2.5e7),
};

/// How an ELF file names each kind.
const IS_AVR: u16 = 83;
const IS_ARM: u16 = 40;
/// Where an ELF file for an AVR has its other memories, and the one that stays.
const OTHERS: u32 = 0x80_0000;
const KEPT: u32 = 0x81_0000;
/// Where the flash of an STM32 begins.
const FLASH: u32 = 0x0800_0000;

impl Chip {
    /// Finds one by what a part is called, in capitals.
    pub fn of(names: &str) -> Option<Chip> {
        let arm = || names.split_whitespace().find_map(Stm32::of).map(Chip::Stm32);
        Model::of(names).map(Chip::Avr).or_else(arm)
    }

    pub fn name(&self) -> &'static str {
        match self {
            Chip::Avr(m) => m.name,
            Chip::Stm32(c) => c.name,
        }
    }

    pub fn facts(&self) -> &'static Facts {
        match self {
            Chip::Avr(_) => &AVR,
            Chip::Stm32(_) => &STM32F1,
        }
    }

    /// By the name of a pin, in capitals.
    pub fn leg(&self, name: &str) -> Option<Leg> {
        match self {
            Chip::Avr(_) => match Place::of(name)? {
                Place::Pin(14) => Some(Leg::Reset),
                Place::Pin(k) => Some(Leg::Pin(k.into())),
                Place::Analog(k) => Some(Leg::Analog(k.into())),
                Place::Reference => Some(Leg::Reference),
            },
            Chip::Stm32(_) if name.contains("NRST") => Some(Leg::Reset),
            Chip::Stm32(_) if name.contains("BOOT0") => Some(Leg::Boot),
            Chip::Stm32(_) if name.contains("VREF+") => Some(Leg::Reference),
            Chip::Stm32(_) => pin_of(name).map(Leg::Pin),
        }
    }

    /// By the number of a pad and how many there are, if the pins have no names.
    pub fn numbered(&self, number: u32, count: usize) -> Option<Leg> {
        match self {
            Chip::Avr(_) => match Place::numbered(number, count)? {
                Place::Pin(14) => Some(Leg::Reset),
                Place::Pin(k) => Some(Leg::Pin(k.into())),
                Place::Analog(k) => Some(Leg::Analog(k.into())),
                Place::Reference => Some(Leg::Reference),
            },
            Chip::Stm32(_) => self.leg(name_of(number as usize, count)?),
        }
    }

    /// Whether a quartz belongs at a pin.
    pub fn is_for_quartz(&self, leg: Leg) -> bool {
        match self {
            Chip::Avr(_) => matches!(leg, Leg::Pin(6 | 7)),
            Chip::Stm32(_) => matches!(leg, Leg::Pin(48 | 49)),
        }
    }

    /// The channel of the converter at a pin.
    pub fn channel(&self, leg: Leg) -> Option<usize> {
        match (self, leg) {
            (_, Leg::Analog(k)) => Some(k),
            (Chip::Avr(_), Leg::Pin(k @ 8..=13)) => Some(k - 8),
            (Chip::Stm32(_), Leg::Pin(k @ 0..=7)) => Some(k),
            (Chip::Stm32(_), Leg::Pin(k @ 16..=17)) => Some(k - 8),
            (Chip::Stm32(_), Leg::Pin(k @ 32..=37)) => Some(k - 22),
            _ => None,
        }
    }

    /// Seconds from power, or from the end of a reset, until the program begins. An AVR as an Arduino
    /// is set: 65 ms and 16 Ki cycles of its quartz.
    pub fn wait(&self, hz: f64, is_power: bool) -> f64 {
        match self {
            Chip::Avr(_) => 65e-3 + 16_384.0 / hz,
            Chip::Stm32(_) => {
                if is_power {
                    2.5e-3
                } else {
                    20e-6
                }
            }
        }
    }

    /// Puts a program in. `quartz` is the clock at its pins, if there is one.
    pub fn start(&self, firmware: &Firmware, quartz: Option<f64>) -> Result<Core, String> {
        let name = self.name();
        let (machine, from, size) = match self {
            Chip::Avr(m) => (IS_AVR, 0, m.flash),
            Chip::Stm32(c) => (IS_ARM, FLASH, c.flash),
        };
        let other = || Err(format!("This program is for another kind of processor than {name}."));
        if firmware.machine.is_some_and(|m| m != machine) {
            return other();
        }
        // Plain bytes don't say where they belong.
        let from = if firmware.is_plain { 0 } else { from };
        let flash = firmware.image(from, size);
        let length = match self {
            // An ELF file has what belongs in other memories far behind the program.
            Chip::Avr(_) => firmware.outside(0, 0) - firmware.outside(0, OTHERS as usize),
            Chip::Stm32(_) => firmware.outside(0, 0) - firmware.outside(from, 0x100_0000),
        };
        if length > size {
            return Err(format!("The program has {length} bytes, and {name} only holds {size}."));
        }
        match self {
            Chip::Avr(m) => {
                if flash.is_empty() {
                    return other();
                }
                // Every program begins with a jump over the table of its interrupts.
                let first = u16::from_le_bytes([flash[0], flash.get(1).copied().unwrap_or(0)]);
                if firmware.is_plain && first != 0x940C && first & 0xF000 != 0xC000 {
                    return Err("This file is no program.".to_owned());
                }
                let mut avr = Avr::new(&flash, quartz.unwrap_or(AVR.inner), *m);
                avr.keep(&firmware.image(KEPT, 1024));
                Ok(Core::Avr(avr))
            }
            Chip::Stm32(c) => {
                // Every program begins with the end of its memory and where it starts.
                let word =
                    |k: usize| Some(u32::from_le_bytes(flash.get(k..k + 4)?.try_into().ok()?));
                let is_program = word(0).is_some_and(|w| w >> 24 == 0x20)
                    && word(4).is_some_and(|w| w >> 24 == 0x08 && w & 1 != 0);
                if !is_program {
                    let begins = firmware.pieces.iter().map(|p| p.0).min().unwrap_or(0);
                    return match begins {
                        FLASH..=0x08FF_FFFF if begins > FLASH => Err(format!(
                            "The program begins at {begins:#x}, behind a bootloader that isn't here."
                        )),
                        _ if firmware.is_plain => Err("This file is no program.".to_owned()),
                        _ => other(),
                    };
                }
                Ok(Core::Arm(Box::new(Arm::new(&flash, *c, quartz))))
            }
        }
    }
}

/// A processor with its program.
#[derive(Clone, Debug)]
pub enum Core {
    Avr(Avr),
    Arm(Box<Arm>),
}

/// Calls the same on each kind.
macro_rules! each {
    ($core:expr, $it:ident => $does:expr) => {
        match $core {
            Core::Avr($it) => $does,
            Core::Arm($it) => $does,
        }
    };
}

impl Core {
    /// Seconds since the start, of its own clock.
    pub fn now(&self) -> f64 {
        match self {
            Core::Avr(a) => a.now() as f64 / a.hz(),
            Core::Arm(a) => a.now(),
        }
    }

    /// When its pins changed last. An instruction may run a little past it.
    pub fn changed(&self) -> f64 {
        match self {
            Core::Avr(a) => a.changed() as f64 / a.hz(),
            Core::Arm(a) => a.changed(),
        }
    }

    /// Runs until a moment, or until the world around it has to know something.
    pub fn run(&mut self, until: f64) -> Stop {
        match self {
            Core::Avr(a) => a.run((until * a.hz() + 1e-3).max(0.0) as u64),
            Core::Arm(a) => a.run(until),
        }
    }

    /// Cycles per second. The program can change it.
    pub fn hz(&self) -> f64 {
        each!(self, a => a.hz())
    }

    /// Begins again, after it had no power or was held in reset.
    pub fn reset(&mut self, is_power: bool) {
        match self {
            Core::Avr(a) => a.reset(if is_power { 1 } else { 2 }),
            Core::Arm(a) => a.reset(if is_power { 0x0C00_0000 } else { 0x0400_0000 }),
        }
    }

    pub fn watch(&mut self, pins: u128) {
        match self {
            Core::Avr(a) => a.watch(pins as u32),
            Core::Arm(a) => a.watch(pins),
        }
    }

    pub fn set_level(&mut self, pin: usize, level: bool) {
        each!(self, a => a.set_level(pin, level));
    }

    pub fn pin(&self, pin: usize) -> Pin {
        each!(self, a => a.pin(pin))
    }

    /// Answers [`Stop::Sample`]: the voltage as a part of the reference.
    pub fn give(&mut self, part: f64) {
        each!(self, a => a.give(part));
    }

    pub fn said(&mut self) -> Vec<u8> {
        each!(self, a => a.said())
    }

    pub fn hear(&mut self, bytes: &[u8]) {
        each!(self, a => a.hear(bytes));
    }

    pub fn sleeps(&self) -> bool {
        each!(self, a => a.sleeps())
    }

    /// What the program has turned on that isn't simulated.
    pub fn misses(&self) -> Vec<&'static str> {
        match self {
            Core::Avr(_) => Vec::new(),
            Core::Arm(a) => a.misses(),
        }
    }

    /// What went wrong in the program, in words for a person.
    pub fn trouble(&self) -> Option<String> {
        match self {
            Core::Avr(a) => a.trouble.map(|at| format!("There is no instruction at {at:#x}")),
            Core::Arm(a) => a.trouble.map(|(at, fault)| format!("{fault} at {at:#x}")),
        }
    }
}
