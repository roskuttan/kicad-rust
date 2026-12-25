//! Commands that say what to calculate.

use crate::netlist::Netlist;
use crate::reader::split;
use crate::scan::scan;
use crate::{Error, Expr};

/// What to calculate for a circuit.
#[derive(Clone, PartialEq, Debug)]
pub enum Analysis {
    /// The state at rest (`.op`).
    OperatingPoint,
    /// How the circuit behaves over time (`.tran`).
    Transient {
        /// The step in time that the results are wanted for. Steps may be shorter.
        step: f64,
        stop: f64,
        /// From when on results are kept.
        start: f64,
        max_step: Option<f64>,
        /// Start from given values instead of the state at rest (`uic`).
        use_initial: bool,
    },
    /// The answer to small signals at many frequencies (`.ac`).
    SmallSignal { spacing: Spacing, points: f64, start: f64, stop: f64 },
    /// The state at rest for many values (`.dc`). The first one changes fastest.
    Sweep(Vec<Sweep>),
}

/// How frequencies are spread.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spacing {
    /// So many points for each factor of ten.
    Decade,
    /// So many points for each factor of two.
    Octave,
    /// So many points in all.
    Linear,
}

/// A value that is changed step by step.
#[derive(Clone, PartialEq, Debug)]
pub struct Sweep {
    /// A source, a resistor or `temp`.
    pub name: String,
    pub start: f64,
    pub stop: f64,
    pub step: f64,
}

impl Netlist {
    /// The analyses that the netlist asks for.
    pub fn analyses(&self) -> Result<Vec<Analysis>, Error> {
        let mut analyses = Vec::new();
        for statement in &self.commands {
            let analysis = self.analysis(&statement.text);
            let place = statement.place.clone();
            analyses.extend(analysis.map_err(|message| Error { place, message })?);
        }
        Ok(analyses)
    }

    /// Reads a command such as `.tran 1u 10m`. Gives nothing for commands that are no analysis.
    pub fn analysis(&self, command: &str) -> Result<Option<Analysis>, String> {
        let command = command.trim().to_ascii_lowercase();
        let (name, rest) = split(&command);
        let items = scan(rest);
        let word = |at: usize| items.get(at).map_or("", |item| item.value.text.as_str());
        let number = |at: usize, what: &str| {
            let item = items.get(at).ok_or_else(|| format!("`{name}` needs {what}"))?;
            let expr: &Expr = item.value.expr.as_ref().map_err(String::clone)?;
            self.top_number(expr).map_err(|error| format!("{what} of `{name}`: {error}"))
        };
        Ok(Some(match name.trim_start_matches('.') {
            "op" => Analysis::OperatingPoint,
            "tran" => {
                let count =
                    items.iter().take_while(|item| !matches!(item.value.text.as_str(), "uic"));
                let count = count.count();
                let rest = items[count..].iter().map(|item| item.value.text.as_str());
                let use_initial = rest.clone().any(|word| word == "uic");
                let (step, stop) = match count {
                    // LTspice needs no step.
                    1 => (number(0, "an end")? / 1000.0, number(0, "an end")?),
                    _ => (number(0, "a step")?, number(1, "an end")?),
                };
                let start = if count > 2 { number(2, "a start")? } else { 0.0 };
                let max_step = if count > 3 { Some(number(3, "a longest step")?) } else { None };
                if !(step > 0.0 && stop > 0.0 && start >= 0.0 && start < stop) {
                    return Err("`tran` needs a step and an end above zero".to_string());
                }
                Analysis::Transient { step, stop, start, max_step, use_initial }
            }
            "ac" => {
                let spacing = match word(0) {
                    "dec" => Spacing::Decade,
                    "oct" => Spacing::Octave,
                    "lin" => Spacing::Linear,
                    other => {
                        return Err(format!("`ac` needs `dec`, `oct` or `lin`, found `{other}`"));
                    }
                };
                let points = number(1, "a number of points")?;
                let (start, stop) = (number(2, "a first")?, number(3, "a last frequency")?);
                if points < 1.0 || start < 0.0 || stop < start {
                    return Err("`ac` needs points and frequencies in ascending order".to_string());
                }
                if start == 0.0 && spacing != Spacing::Linear {
                    return Err("`ac` cannot start at 0 with `dec` or `oct`".to_string());
                }
                Analysis::SmallSignal { spacing, points, start, stop }
            }
            "dc" => {
                let mut sweeps = Vec::new();
                for at in (0..items.len()).step_by(4) {
                    let sweep = Sweep {
                        name: word(at).to_string(),
                        start: number(at + 1, "a start")?,
                        stop: number(at + 2, "an end")?,
                        step: number(at + 3, "a step")?,
                    };
                    if sweep.step == 0.0 && sweep.start != sweep.stop {
                        return Err("the step of `dc` is zero".to_string());
                    }
                    sweeps.push(sweep);
                }
                if sweeps.is_empty() {
                    return Err("`dc` needs a source".to_string());
                }
                Analysis::Sweep(sweeps)
            }
            _ => return Ok(None),
        }))
    }
}
