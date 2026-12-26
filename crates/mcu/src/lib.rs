//! Processors that run their real program, cycle by cycle, beside a circuit.

mod arm;
mod avr;
pub mod ccmp;
mod chip;
mod esp;
mod load;

pub use arm::{Arm, Fault, Stm32};
pub use avr::{Avr, Model, Pin, Place, Reference, Source, Stop};
pub use chip::{Chip, Core, Facts, Kept, Leg};
pub use esp::{Esp, Frame, EspKept, EspKind};
pub use load::{Firmware, Trouble, open, read};
