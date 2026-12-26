//! Circuit simulation: the state at rest, sweeps, small signals and behaviour over time.
//!
//! The device equations and the numerical methods follow ngspice 42, so results agree with it.
//! [`Simulation`] runs the analyses.

mod devices;
mod dual;
mod engine;
mod live;
pub mod matrix;
mod random;
mod run;
mod state;

pub use live::Live;
pub use matrix::Complex;
pub use run::{Probe, Progress, Results, Samples, Simulation};
pub use state::{Method, Options};

/// Why there are no results.
#[derive(Clone, PartialEq, Debug)]
pub enum Error {
    /// The netlist is wrong.
    Netlist(ecad_spice::Error),
    /// A sweep names something that is not a source, a resistor or `temp`.
    NoSuchSource(String),
    /// The analysis failed at the start.
    Failed(Failure),
    /// The analysis ended early. The results up to there are kept.
    Partly(Failure, Box<Results>),
}

/// Why an analysis ended early.
#[derive(Clone, PartialEq, Debug)]
pub enum Failure {
    /// The circuit does not say what this voltage or current should be.
    NoSolution(String),
    /// The equations were solved many times without coming to rest.
    NotSettled,
    /// No step in time was short enough, at this time.
    StepTooShort(f64),
    /// The caller stopped it.
    Stopped,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Failure::NoSolution(name) => write!(
                f,
                "nothing sets {name}: a node may have no path to ground, or sources may be in a loop"
            ),
            Failure::NotSettled => write!(f, "no state at rest was found"),
            Failure::StepTooShort(time) => {
                write!(f, "no solution was found after {time:.6e} s, even with the shortest step")
            }
            Failure::Stopped => write!(f, "stopped"),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Netlist(error) => error.fmt(f),
            Error::NoSuchSource(name) => {
                write!(f, "`{name}` cannot be swept: it is no source, resistor or `temp`")
            }
            Error::Failed(failure) | Error::Partly(failure, _) => failure.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<ecad_spice::Error> for Error {
    fn from(error: ecad_spice::Error) -> Error {
        Error::Netlist(error)
    }
}
