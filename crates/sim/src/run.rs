//! Runs analyses and collects their results.

use crate::engine::Engine;
use crate::live::Live;
use crate::matrix::Complex;
use crate::state::{Goal, Options, Sim, ZERO_CELSIUS};
use crate::{Error, Failure};
use ecad_spice::{Analysis, Circuit, Kind, Netlist, Spacing, Sweep};

/// A circuit that is ready to be simulated.
///
/// ```
/// use ecad_sim::{Probe, Simulation};
/// use ecad_spice::{Analysis, Dialect, Netlist};
/// let netlist = Netlist::parse("divider\nV1 in 0 10\nR1 in out 3k\nR2 out 0 1k", Dialect::NGSPICE)?;
/// let simulation = Simulation::new(&netlist)?;
/// let out = simulation.voltage("out").unwrap();
/// let results = simulation.run(&Analysis::OperatingPoint, &[out], &mut |_| true)?;
/// assert!((results.real(0)[0] - 2.5).abs() < 1e-9);
/// # Ok::<(), ecad_sim::Error>(())
/// ```
pub struct Simulation<'a> {
    netlist: &'a Netlist,
    circuit: Circuit,
    options: Options,
}

/// A quantity to record.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Probe {
    /// The voltage at a node, by its place in [`Circuit::nodes`].
    Voltage(usize),
    /// The current into a terminal of an element, by its place in [`Circuit::elements`].
    Current { element: usize, terminal: usize },
    /// The power that an element takes in.
    Power(usize),
}

/// What an analysis found.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Results {
    /// The times, frequencies or swept values.
    pub axis: Vec<f64>,
    /// The values of a second sweep. Then `axis` starts again for each of them.
    pub outer: Vec<f64>,
    /// The values of each probe.
    pub samples: Vec<Samples>,
    /// How often the equations were solved.
    pub rounds: usize,
    /// What was left out or looks wrong in the netlist.
    pub warnings: Vec<ecad_spice::Error>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Samples {
    Real(Vec<f64>),
    Complex(Vec<Complex>),
}

/// Told how far an analysis is, from 0 to 1. It goes on for as long as this gives true.
pub type Progress<'a> = &'a mut dyn FnMut(f64) -> bool;

impl Results {
    /// The values of a probe. Empty for small signals.
    pub fn real(&self, probe: usize) -> &[f64] {
        match &self.samples[probe] {
            Samples::Real(values) => values,
            Samples::Complex(_) => &[],
        }
    }

    /// The values of a probe for small signals, else empty.
    pub fn complex(&self, probe: usize) -> &[Complex] {
        match &self.samples[probe] {
            Samples::Complex(values) => values,
            Samples::Real(_) => &[],
        }
    }
}

impl<'a> Simulation<'a> {
    /// Expands a netlist at the temperature it asks for.
    pub fn new(netlist: &'a Netlist) -> Result<Simulation<'a>, Error> {
        let circuit = netlist.circuit(netlist.temperature())?;
        let options = Options::new(&circuit.options);
        Ok(Simulation { netlist, circuit, options })
    }

    pub fn circuit(&self) -> &Circuit {
        &self.circuit
    }

    pub fn options(&self) -> &Options {
        &self.options
    }

    pub fn options_mut(&mut self) -> &mut Options {
        &mut self.options
    }

    /// The voltage at a node.
    pub fn voltage(&self, node: &str) -> Option<Probe> {
        let node = node.to_ascii_lowercase();
        self.circuit.nodes.iter().position(|name| *name == node).map(Probe::Voltage)
    }

    /// The current into the first terminal of an element.
    pub fn current(&self, element: &str) -> Option<Probe> {
        let element = element.to_ascii_lowercase();
        let place = self.circuit.elements.iter().position(|other| other.name == element)?;
        Some(Probe::Current { element: place, terminal: 0 })
    }

    fn engine(&self, celsius: f64) -> Result<Engine, Error> {
        if celsius == self.netlist.temperature() {
            return Engine::new(&self.circuit, self.options.clone(), celsius + ZERO_CELSIUS);
        }
        let circuit = self.netlist.circuit(celsius)?;
        Engine::new(&circuit, self.options.clone(), celsius + ZERO_CELSIUS)
    }

    /// Starts the circuit with everything at zero volts, to run for as long as one likes with steps
    /// of at most `longest` seconds.
    pub fn live(self, longest: f64) -> Result<Live, Error> {
        let engine = self.engine(self.netlist.temperature())?;
        Live::new(engine, self.circuit, longest)
    }

    /// Runs an analysis and records the probes.
    pub fn run(
        &self,
        analysis: &Analysis,
        probes: &[Probe],
        progress: Progress,
    ) -> Result<Results, Error> {
        let mut engine = self.engine(self.netlist.temperature())?;
        let real = || Samples::Real(Vec::new());
        let mut results =
            Results { samples: probes.iter().map(|_| real()).collect(), ..Results::default() };
        results.warnings.extend(self.circuit.warnings.iter().chain(&engine.warnings).cloned());
        let mut check = |part: f64| match progress(part) {
            true => Ok(()),
            false => Err(Failure::Stopped),
        };
        match analysis {
            Analysis::OperatingPoint => {
                let limit = self.options.iterations[0];
                engine.rest(Goal::OperatingPoint, limit).map_err(Error::Failed)?;
                results.axis.push(0.0);
                self.record(&engine, probes, &mut results);
            }
            Analysis::Transient { step, stop, start, max_step, use_initial } => {
                let max_step = max_step
                    .filter(|&max| max > 0.0)
                    .unwrap_or_else(|| step.min((stop - start) / 50.0));
                engine.sim.use_initial = *use_initial;
                let found = engine.transient([*step, *stop, max_step], |sim, devices| {
                    check(sim.time / stop)?;
                    if sim.time >= *start && !(*use_initial && sim.time == 0.0) {
                        results.axis.push(sim.time);
                        for (probe, samples) in probes.iter().zip(&mut results.samples) {
                            let Samples::Real(samples) = samples else { continue };
                            samples.push(self.value(*probe, sim, devices));
                        }
                    }
                    Ok(())
                });
                results.rounds = engine.rounds;
                return match found {
                    Ok(()) => Ok(results),
                    Err(failure) => Err(Error::Partly(failure, Box::new(results))),
                };
            }
            Analysis::SmallSignal { spacing, points, start, stop } => {
                results.samples.fill(Samples::Complex(Vec::new()));
                let frequencies = frequencies(*spacing, *points, *start, *stop);
                let count = frequencies.len() as f64;
                let found = engine.small_signal(frequencies.into_iter(), |small, sim, devices| {
                    check(results.axis.len() as f64 / count)?;
                    results.axis.push(small.frequency);
                    let x = &small.right;
                    for (probe, samples) in probes.iter().zip(&mut results.samples) {
                        let Samples::Complex(samples) = samples else { continue };
                        samples.push(match *probe {
                            Probe::Voltage(node) => x[node],
                            Probe::Current { element, terminal } => {
                                devices[element].small_current(sim, small, x, terminal)
                            }
                            // Small signals have no power of their own.
                            Probe::Power(_) => Complex::default(),
                        });
                    }
                    Ok(())
                });
                found.map_err(Error::Failed)?;
            }
            Analysis::Sweep(sweeps) => {
                self.sweep(engine, sweeps, probes, &mut results, &mut check)?;
                return Ok(results);
            }
        }
        results.rounds = engine.rounds;
        Ok(results)
    }

    fn sweep(
        &self,
        mut engine: Engine,
        sweeps: &[Sweep],
        probes: &[Probe],
        results: &mut Results,
        check: &mut dyn FnMut(f64) -> Result<(), Failure>,
    ) -> Result<(), Error> {
        let mut places = Vec::new();
        for sweep in sweeps {
            let find = || self.circuit.elements.iter().position(|e| e.name == sweep.name);
            places.push(match sweep.name.as_str() {
                "temp" => None,
                name => {
                    let place = find().ok_or_else(|| Error::NoSuchSource(name.to_string()))?;
                    let kind = &self.circuit.elements[place].kind;
                    let is_source = matches!(
                        kind,
                        Kind::VoltageSource(_) | Kind::CurrentSource(_) | Kind::Resistor
                    );
                    if !is_source {
                        return Err(Error::NoSuchSource(name.to_string()));
                    }
                    Some(place)
                }
            });
        }
        let lists: Vec<Vec<f64>> = sweeps.iter().map(values).collect();
        let total: usize = lists.iter().map(Vec::len).product();
        let mut last = vec![usize::MAX; sweeps.len()];
        for count in 0..total {
            check(count as f64 / total as f64).map_err(Error::Failed)?;
            let mut rest = count;
            let mut at = Vec::with_capacity(lists.len());
            for list in &lists {
                at.push(rest % list.len());
                rest /= list.len();
            }
            let is_first = at.iter().zip(&last).skip(1).any(|(at, last)| at != last) || count == 0;
            if let Some(level) = sweeps.iter().position(|sweep| sweep.name == "temp")
                && (at[level] != last[level])
            {
                let mut next = self.engine(lists[level][at[level]])?;
                if next.sim.x.len() == engine.sim.x.len() {
                    next.sim.x = engine.sim.x;
                    next.sim.states = engine.sim.states;
                }
                next.rounds = engine.rounds;
                engine = next;
            }
            for ((place, list), at) in places.iter().zip(&lists).zip(&at) {
                if let Some(place) = place {
                    engine.devices[*place].set_value(list[*at]);
                }
            }
            engine.sweep(is_first).map_err(Error::Failed)?;
            results.axis.push(lists[0][at[0]]);
            if lists.len() > 1 && is_first {
                results.outer.push(lists[1][at[1]]);
            }
            self.record(&engine, probes, results);
            last = at;
        }
        results.rounds = engine.rounds;
        Ok(())
    }

    fn record(&self, engine: &Engine, probes: &[Probe], results: &mut Results) {
        for (probe, samples) in probes.iter().zip(&mut results.samples) {
            let Samples::Real(samples) = samples else { continue };
            samples.push(self.value(*probe, &engine.sim, &engine.devices));
        }
    }

    fn value(&self, probe: Probe, sim: &Sim, devices: &[Box<dyn crate::devices::Device>]) -> f64 {
        match probe {
            Probe::Voltage(node) => sim.x[node],
            Probe::Current { element, terminal } => devices[element].current(sim, terminal),
            Probe::Power(element) => {
                let nodes = self.circuit.elements[element].nodes.iter().enumerate();
                nodes.map(|(at, &node)| sim.x[node] * devices[element].current(sim, at)).sum()
            }
        }
    }
}

/// The values of a sweep, with its end if the steps meet it.
fn values(sweep: &Sweep) -> Vec<f64> {
    if sweep.step == 0.0 {
        return vec![sweep.start];
    }
    let sign = sweep.step.signum();
    let mut values = Vec::new();
    // Added up as in ngspice, so that both have the same number of values.
    let mut value = sweep.start;
    while sign * (value - sweep.stop) <= 1e3 * f64::EPSILON {
        values.push(value);
        value += sweep.step;
    }
    values
}

fn frequencies(spacing: Spacing, points: f64, start: f64, stop: f64) -> Vec<f64> {
    let limit = 1.0 + 1e-3 * 1e-3;
    let mut list = Vec::new();
    match spacing {
        Spacing::Linear => {
            let step = if points > 1.0 { (stop - start) / (points - 1.0) } else { 0.0 };
            for i in 0..points as usize {
                list.push(start + step * i as f64);
            }
        }
        Spacing::Decade | Spacing::Octave => {
            let factor = match spacing {
                Spacing::Decade => {
                    let steps = ((stop / start).log10().abs() * points).floor().max(1.0);
                    ((stop / start).ln() / steps).exp()
                }
                _ => (std::f64::consts::LN_2 / points).exp(),
            };
            let mut frequency = start;
            while frequency <= stop * limit {
                list.push(frequency);
                if factor <= 1.0 {
                    break;
                }
                frequency *= factor;
            }
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreads_frequencies() {
        let list = frequencies(Spacing::Decade, 10.0, 1.0, 1e6);
        assert_eq!(list.len(), 61);
        assert!((list[60] - 1e6).abs() < 1.0);
        assert_eq!(frequencies(Spacing::Octave, 1.0, 1.0, 16.0).len(), 5);
        assert_eq!(frequencies(Spacing::Linear, 5.0, 0.0, 4.0), [0.0, 1.0, 2.0, 3.0, 4.0]);
        assert_eq!(frequencies(Spacing::Decade, 10.0, 50.0, 50.0), [50.0]);
    }

    #[test]
    fn sweeps_up_and_down() {
        let sweep = |start, stop, step| Sweep { name: String::new(), start, stop, step };
        assert_eq!(values(&sweep(0.0, 5.0, 0.1)).len(), 51);
        assert_eq!(values(&sweep(1.0, -1.0, -0.5)), [1.0, 0.5, 0.0, -0.5, -1.0]);
    }
}
