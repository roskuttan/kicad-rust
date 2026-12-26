//! A circuit that runs on and on, and whose parts can be changed while it does.

use crate::engine::Engine;
use crate::state::{Goal, Phase};
use crate::{Error, Failure};
use ecad_spice::Circuit;

/// The shortest step as a part of the longest.
const SHORTEST: f64 = 1e-12;
/// After a change, the first step has so many seconds. That is far less than anything on a board takes.
const BLIND: f64 = 1e-10;
/// How much longer a step may be than the one before it. The first ones after a change are very short.
const GROWTH: f64 = 10.0;
/// How often the moment is looked for in which something crosses.
const LOOKS: usize = 4;
/// It is found if no more than this part of a step is behind it, or no more than these seconds.
const CLOSE: f64 = 0.001;
const AT_ONCE: f64 = 1e-9;

/// How far estimates of the error in time are trusted, a seventh of what ngspice does.
const TRUST: f64 = 1.0;

/// A circuit in time. It starts with everything at zero volts.
///
/// ```
/// use ecad_sim::Simulation;
/// use ecad_spice::{Dialect, Netlist};
/// let netlist = Netlist::parse("switch\nV1 in 0 10\nR1 in out 1k\nR2 out 0 1G", Dialect::NGSPICE)?;
/// let mut live = Simulation::new(&netlist)?.live(1e-3)?;
/// let (out, switch) = (live.node("out").unwrap(), live.element("r2").unwrap());
/// live.run(0.5, |_, _| None).unwrap();
/// assert!((live.volts(out) - 10.0).abs() < 1e-3);
/// live.set(switch, 1000.0);
/// live.run(0.6, |_, _| None).unwrap();
/// assert!((live.volts(out) - 5.0).abs() < 1e-3);
/// # Ok::<(), ecad_sim::Error>(())
/// ```
pub struct Live {
    engine: Engine,
    circuit: Circuit,
    longest: f64,
    is_first: bool,
    has_changed: bool,
    before: Vec<f64>,
}

impl Live {
    pub(crate) fn new(mut engine: Engine, circuit: Circuit, longest: f64) -> Result<Live, Error> {
        engine.sim.use_initial = true;
        engine.growth = GROWTH;
        // What one changes by hand makes many jumps, and the errors behind them add up.
        engine.sim.options.trtol = engine.sim.options.trtol.min(TRUST);
        let shortest = SHORTEST * longest;
        engine.begin([longest, 1e15, longest], shortest).map_err(Error::Failed)?;
        engine.sim.delta = 1e-4 * longest;
        engine.accept();
        let before = engine.sim.x.clone();
        Ok(Live { engine, circuit, longest, is_first: true, has_changed: false, before })
    }

    /// Seconds since the start.
    pub fn time(&self) -> f64 {
        self.engine.sim.time
    }

    /// The place of a node among the voltages.
    pub fn node(&self, name: &str) -> Option<usize> {
        let name = name.to_ascii_lowercase();
        self.circuit.nodes.iter().position(|n| *n == name)
    }

    pub fn element(&self, name: &str) -> Option<usize> {
        let name = name.to_ascii_lowercase();
        self.circuit.elements.iter().position(|e| e.name == name)
    }

    /// The nodes that an element is between.
    pub fn ends(&self, element: usize) -> &[usize] {
        &self.circuit.elements[element].nodes
    }

    /// The voltage at a node now.
    pub fn volts(&self, node: usize) -> f64 {
        self.engine.sim.x[node]
    }

    /// The current into a terminal of an element now.
    pub fn amps(&self, element: usize, terminal: usize) -> f64 {
        self.engine.devices[element].current(&self.engine.sim, terminal)
    }

    /// The voltages at all nodes, ground first, and what follows them.
    pub fn all_volts(&self) -> &[f64] {
        &self.engine.sim.x
    }

    /// How often the equations were solved so far.
    pub fn rounds(&self) -> usize {
        self.engine.rounds
    }

    /// Changes a resistance, or the voltage or current of a source, from now on.
    pub fn set(&mut self, element: usize, value: f64) {
        self.engine.devices[element].set_value(value);
        self.has_changed = true;
    }

    /// The same for a small change, which needs no small steps behind it unless the errors say so.
    pub fn nudge(&mut self, element: usize, value: f64) {
        self.engine.devices[element].set_value(value);
    }

    /// Changes a capacitance or an inductance from now on. The voltage or the current stays.
    pub fn resize(&mut self, element: usize, value: f64) {
        if let Some((at, times)) = self.engine.devices[element].resize(value) {
            self.engine.sim.states.iter_mut().for_each(|s| s[at] *= times);
        }
        self.has_changed = true;
    }

    /// Lets the charge of a capacitor or the flux of a coil have so many times the error of others.
    /// What only steadies something needs no more.
    pub fn bear(&mut self, element: usize, error: f64) {
        self.engine.bear(element, error);
    }

    /// Goes on until a moment in time.
    ///
    /// After each step `crosses` gets the voltages before and after it. It tells after which part of
    /// the step something happened that others have to know of. Then the step ends there, and so
    /// does this.
    pub fn run(
        &mut self,
        until: f64,
        mut crosses: impl FnMut(&[f64], &[f64]) -> Option<f64>,
    ) -> Result<(), Failure> {
        let near = 1e-15_f64.max(until.abs() * 4.0 * f64::EPSILON);
        while until - self.time() > near {
            if self.step(until, &mut crosses)? {
                break;
            }
        }
        Ok(())
    }

    /// Takes one step, and not past a moment. Gives whether something crossed.
    pub fn step(
        &mut self,
        until: f64,
        mut crosses: impl FnMut(&[f64], &[f64]) -> Option<f64>,
    ) -> Result<bool, Failure> {
        let engine = &mut self.engine;
        let limit = engine.sim.options.iterations[2];
        let shortest = SHORTEST * self.longest;
        let sim = &mut engine.sim;
        sim.delta = sim.delta.min(self.longest);
        let before = sim.time;
        // Sources have bends of their own.
        let bend = sim.breaks.times[0];
        let is_at_bend = (bend - before).abs() <= sim.breaks.near.max(shortest);
        let is_blind = (self.has_changed || is_at_bend) && !self.is_first;
        if is_blind {
            // What was before tells nothing about what comes.
            sim.order = 1;
            sim.delta = BLIND;
        }
        self.has_changed = false;
        let sim = &mut engine.sim;
        while sim.breaks.times.len() > 1 && sim.breaks.times[0] <= before + sim.breaks.near {
            sim.breaks.next();
        }
        let usual = sim.delta;
        sim.delta = sim.delta.max(2.0 * shortest).min(until - before);
        let bend = sim.breaks.times[0];
        if before + sim.delta > bend {
            sim.delta = bend - before;
        }
        let is_cut = sim.delta < usual;
        sim.deltas.rotate_right(1);
        sim.deltas[0] = sim.delta;
        sim.states.rotate_right(1);
        self.before.clone_from(&engine.sim.x);
        debug_assert!(engine.sim.goal == Goal::Transient);
        engine.advance_with(&mut self.is_first, shortest, limit, is_blind)?;
        if is_blind {
            // As if all had moved like this for a while, for the estimate of the errors.
            let sim = &mut engine.sim;
            let taken = sim.deltas[0];
            sim.deltas.fill(taken);
            let (new, past) = sim.states.split_at_mut(2);
            for (k, older) in (1..).zip(past) {
                let k = f64::from(k);
                for (i, o) in older.iter_mut().enumerate() {
                    *o = new[1][i] - k * (new[0][i] - new[1][i]);
                }
            }
        }
        let mut found = None;
        for _ in 0..LOOKS {
            let tried = engine.sim.time - before;
            found = crosses(&self.before, &engine.sim.x).or(found.map(|_| 1.0));
            let Some(part) = found else { break };
            if (1.0 - part) * tried <= AT_ONCE.max(CLOSE * tried) || tried <= AT_ONCE {
                break;
            }
            // The same step again, only up to there. A bit more, so that it is behind it.
            let next = engine.sim.delta;
            engine.sim.time = before;
            engine.sim.delta = (part * tried * (1.0 + 0.5 * CLOSE)).max(0.5 * AT_ONCE);
            engine.sim.phase = Phase::Predict;
            engine.advance(&mut self.is_first, shortest, limit)?;
            engine.sim.delta = engine.sim.delta.max(next.min(self.longest));
        }
        let taken = engine.sim.time - before;
        if is_cut && taken >= 0.999 * engine.sim.deltas[0] {
            // It was only this short because of where it had to end.
            engine.sim.delta = engine.sim.delta.max(usual);
        }
        engine.accept();
        Ok(found.is_some())
    }
}
