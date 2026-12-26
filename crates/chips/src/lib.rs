//! Displays, sensors, memories and other chips that talk over a few wires, as their data sheets say.
//!
//! A chip sees the edges at its pins, each at its moment, and answers with what its own pins do. It
//! knows nothing of the circuit around it. [`find`] gives the one that a name stands for.

use std::fmt::Debug;

/// What a pin does to its net.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Drive {
    High,
    Low,
    #[default]
    Off,
}

impl Drive {
    pub fn of(is_high: bool) -> Drive {
        if is_high { Drive::High } else { Drive::Low }
    }
}

/// A pin that changes, so many seconds from now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Change {
    pub pin: usize,
    pub to: Drive,
    pub after: f64,
}

/// What a chip does. Moments are in seconds, pins by their places in [`Model::pins`].
pub trait Act: Debug + Send + Sync {
    /// The same chip in the same state.
    fn copy(&self) -> Box<dyn Act>;

    /// It gets power, or loses it. Without power it does nothing and forgets what it can.
    fn power(&mut self, now: f64, is_on: bool);

    /// The level at one of its pins has changed.
    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>);

    /// When it does something by itself.
    fn due(&self) -> f64 {
        f64::INFINITY
    }

    fn wake(&mut self, _now: f64, _out: &mut Vec<Change>) {}
}

impl Clone for Box<dyn Act> {
    fn clone(&self) -> Self {
        self.copy()
    }
}
