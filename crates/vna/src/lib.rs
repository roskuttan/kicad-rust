//! A network analyzer for boards that are not built yet. It is joined to any two pads, or to an antenna, and
//! shows what a real one would: how much comes back, how much gets through, and which parts would make it
//! better.

mod chart;
mod coil;
mod fit;
mod setup;
mod words;

pub use chart::{Curve, picture, ringing};
pub use coil::{Need, Tuning};
pub use fit::{Fit, Fitted, Part, Spot, fit};
pub use setup::{Fault, Load, Radio, Way, as_measured, radio, way};
pub use words::{Advice, Fix, OFF, overtones, radiates};
