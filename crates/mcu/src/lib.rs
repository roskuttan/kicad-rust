//! Processors that run their real program, cycle by cycle, beside a circuit.

mod arm;
mod avr;
mod load;

pub use arm::{Arm, Chip, Fault};
pub use avr::{Avr, Model, Pin, Place, Reference, Source, Stop};
pub use load::{Firmware, Trouble, read};
