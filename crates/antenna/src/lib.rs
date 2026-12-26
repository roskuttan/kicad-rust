//! Antennas made of the copper of a board: where they are, and what a network analyzer would see of them.

mod band;
mod coil;
mod find;
mod model;

pub use band::{Band, NFC};
pub use coil::{Coil, coils};
pub use find::{Antenna, Feed, Found, find};
pub use ecad_fields::Far;
pub use model::{Case, Model, Options, Seen};
