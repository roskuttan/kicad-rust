//! Processors that run their real program, cycle by cycle, beside a circuit.

mod avr;
mod load;

pub use avr::{Avr, Pin, Reference, Source, Stop};
pub use load::{Firmware, Trouble, read};
