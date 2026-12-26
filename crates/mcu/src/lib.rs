//! Processors that run their real program, cycle by cycle, beside a circuit.

mod arm;
mod avr;
mod chip;
mod esp;
mod load;

pub use arm::{Arm, Fault, Stm32};
pub use avr::{Avr, Model, Pin, Place, Reference, Source, Stop};
pub use chip::{Chip, Core, Facts, Leg};
pub use esp::Esp;
pub use load::{Firmware, Trouble, read};
