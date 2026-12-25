//! Runs the analyses of a schematic.

use crate::circuit::Circuit;
use crate::measure::Measure;
use crate::signal::{Axis, Finder};
use crate::sources::Sources;
use crate::unit::Unit;
use ecad_sim::{Probe, Progress, Results, Samples, Simulation};
use ecad_spice::{Analysis, Dialect, Netlist, statements};
use std::path::Path;

/// What the netlist of a schematic is called in messages.
const NETLIST: &str = "netlist";

/// A circuit that is ready to be simulated.
#[derive(Debug)]
pub struct Study<'a> {
    circuit: &'a Circuit,
    netlist: Netlist,
    /// The analyses to run, as they are written.
    pub commands: Vec<String>,
    /// Those of the schematic's own texts.
    pub measures: Vec<Measure>,
}

/// What an analysis found.
#[derive(Clone, Debug, Default)]
pub struct Record {
    /// Times, frequencies or swept values.
    pub axis: Vec<f64>,
    pub unit: Unit,
    /// The values of a second sweep. The axis starts again for each of them.
    pub outer: Vec<f64>,
    pub curves: Vec<Curve>,
    /// Signals that could not be found, and what looks wrong in the circuit.
    pub problems: Vec<String>,
    /// Why the analysis ended early.
    pub stopped: Option<String>,
}

/// The values of one signal.
#[derive(Clone, Debug)]
pub struct Curve {
    /// As it was asked for, `V(/out)`.
    pub name: String,
    pub unit: Unit,
    pub samples: Samples,
}

impl Record {
    pub fn curve(&self, name: &str) -> Option<&Curve> {
        self.curves.iter().find(|curve| curve.name == name)
    }
}

impl<'a> Study<'a> {
    /// Prepares a circuit. The commands are an analysis, with settings on further lines if there
    /// are any. Without them, the texts of the schematic say what to run.
    pub fn new(
        circuit: &'a Circuit,
        sources: &Sources,
        commands: Option<&str>,
    ) -> Result<Study<'a>, String> {
        let mut text = circuit.to_spice();
        if let Some(commands) = commands {
            text.truncate(text.rfind(".end").unwrap_or(text.len()));
            text.push_str(commands);
            text.push_str("\n.end\n");
        }
        let read = |path: &Path| sources.read(path);
        let dialect = Dialect::LTSPICE_PSPICE;
        let netlist = Netlist::parse_with(NETLIST, &text, sources.folder(), dialect, &read)
            .map_err(|error| explain(&error))?;
        let own = circuit.directives.join("\n");
        let mut study = Study { circuit, netlist, commands: Vec::new(), measures: Vec::new() };
        for (_, line) in statements(&own, 0, dialect) {
            if line.to_lowercase().starts_with(".meas") {
                study.measures.push(Measure::parse(&line).map_err(|e| format!("`{line}`: {e}"))?);
            }
        }
        for (_, line) in statements(commands.unwrap_or(&own), 0, dialect) {
            if study.netlist.analysis(&line)?.is_some() {
                study.commands.push(line);
            }
        }
        Ok(study)
    }

    /// The signals that the parts and nets of the schematic have in an analysis.
    pub fn signals(&self, command: &str) -> Result<Vec<String>, String> {
        let analysis = self.analysis(command)?;
        let simulation = self.simulation()?;
        Ok(Finder::new(self.circuit, simulation.circuit(), &analysis).all())
    }

    /// Runs an analysis and keeps the values of some signals. Gives an error if there are no
    /// results at all.
    pub fn run(
        &self,
        command: &str,
        signals: &[String],
        progress: Progress,
    ) -> Result<Record, String> {
        let analysis = self.analysis(command)?;
        let simulation = self.simulation()?;
        let mut record = Record { unit: self.unit(&analysis), ..Record::default() };
        let mut finder = Finder::new(self.circuit, simulation.circuit(), &analysis);
        let mut found = Vec::new();
        for name in signals {
            match finder.read(name) {
                Ok(signal) => found.push((name, signal)),
                Err(error) => record.problems.push(format!("`{name}`: {error}")),
            }
        }
        let probes: Vec<Probe> = finder.probes;
        let results = match simulation.run(&analysis, &probes, progress) {
            Ok(results) => results,
            Err(ecad_sim::Error::Partly(failure, results)) => {
                record.stopped = Some(failure.to_string());
                *results
            }
            Err(ecad_sim::Error::Netlist(error)) => return Err(explain(&error)),
            Err(error) => return Err(error.to_string()),
        };
        let Results { axis, outer, samples, warnings, .. } = results;
        record.problems.extend(warnings.iter().map(explain));
        let run = axis.len() / outer.len().max(1);
        let along = Axis { values: &axis, unit: record.unit, run };
        for (name, signal) in found {
            match signal.values(&along, &samples) {
                Ok((samples, unit)) => {
                    record.curves.push(Curve { name: name.clone(), unit, samples });
                }
                Err(error) => record.problems.push(format!("`{name}`: {error}")),
            }
        }
        record.axis = axis;
        record.outer = outer;
        Ok(record)
    }

    fn simulation(&self) -> Result<Simulation<'_>, String> {
        Simulation::new(&self.netlist).map_err(|error| match &error {
            ecad_sim::Error::Netlist(error) => explain(error),
            error => error.to_string(),
        })
    }

    fn analysis(&self, command: &str) -> Result<Analysis, String> {
        let analysis = self.netlist.analysis(command)?;
        analysis.ok_or_else(|| format!("`{command}` is not an analysis that is known"))
    }

    /// What the axis counts.
    fn unit(&self, analysis: &Analysis) -> Unit {
        match analysis {
            Analysis::OperatingPoint => Unit::NONE,
            Analysis::Transient { .. } => Unit::SECOND,
            Analysis::SmallSignal { .. } => Unit::HERTZ,
            Analysis::Sweep(sweeps) => match sweeps.first().map_or("", |sweep| &sweep.name) {
                "temp" => Unit::Celsius,
                name if name.starts_with('v') => Unit::VOLT,
                name if name.starts_with('i') => Unit::AMPERE,
                name if name.starts_with('r') => Unit::OHM,
                _ => Unit::NONE,
            },
        }
    }
}

/// Lines of the netlist mean nothing to a person who only sees the schematic, unlike those of a
/// library.
fn explain(error: &ecad_spice::Error) -> String {
    match &*error.place.file {
        NETLIST => error.message.clone(),
        _ => error.to_string(),
    }
}
