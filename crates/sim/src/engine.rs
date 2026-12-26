//! Solves the equations of a circuit: at rest, for small signals and over time.
//!
//! The methods and their limits are those of ngspice.

use crate::devices::{Device, Setup, Unknown};
use crate::matrix::{Complex, Entry, Factors, Pattern, Singular};
use crate::state::{Goal, Options, Phase, Sim, SmallSignal, State, almost_equal};
use crate::{Error, Failure};
use ecad_spice::Circuit;

pub(crate) struct Engine {
    pub sim: Sim,
    pub devices: Vec<Box<dyn Device>>,
    pub unknowns: Vec<Unknown>,
    pub warnings: Vec<ecad_spice::Error>,
    pattern: Pattern,
    factors: Option<Factors<f64>>,
    /// The entry of each node in its own equation.
    diagonals: Vec<Entry>,
    held: Vec<Held>,
    /// With how much more of an error each may have than others.
    charges: Vec<(State, f64)>,
    charges_from: Vec<usize>,
    /// How often the equations were solved so far.
    pub rounds: usize,
    /// How much longer a step may be than the one before it.
    pub growth: f64,
}

/// A node with a given voltage at the start.
struct Held {
    node: usize,
    voltage: f64,
    /// Whether it keeps the voltage (`.ic`) or only starts from it (`.nodeset`).
    holds: bool,
    diagonal: Entry,
    /// Entries for voltages in the equation of the node.
    row: Vec<Entry>,
    has_currents: bool,
}

/// How far a search for a solution went.
type Found = Result<(), Failure>;

impl Engine {
    /// Prepares a circuit. The temperature is in kelvin.
    pub fn new(circuit: &Circuit, options: Options, temperature: f64) -> Result<Engine, Error> {
        let mut setup = Setup::new(circuit, &options, temperature);
        let devices = setup.devices()?;
        let nodes = setup.unknowns.len();
        let is_node: Vec<bool> =
            setup.unknowns.iter().map(|unknown| matches!(unknown, Unknown::Voltage(_))).collect();
        let diagonals: Vec<Entry> = (1..nodes)
            .filter(|&node| is_node[node])
            .map(|node| setup.entries.at(node, node))
            .collect();
        let held = circuit.starts.iter().filter(|start| start.node != 0).map(|start| {
            let row = setup.entries.row(start.node);
            let voltages = row.iter().filter(|(column, _)| is_node[*column]);
            Held {
                node: start.node,
                voltage: start.voltage,
                holds: start.holds,
                diagonal: setup.entries.at(start.node, start.node),
                row: voltages.map(|(_, entry)| *entry).collect(),
                has_currents: row.iter().any(|(column, _)| !is_node[*column]),
            }
        });
        let held = held.collect();
        let size = setup.unknowns.len();
        let pattern = setup.entries.pattern(size - 1);
        let (values, states) = (setup.entries.count(), setup.states);
        let (unknowns, warnings) = (setup.unknowns, setup.warnings);
        let charges = setup.charges.into_iter().map(|c| (c, 1.0)).collect();
        let charges_from = setup.charges_from;
        let mut sim = Sim::new(options);
        sim.x = vec![0.0; size];
        sim.right = vec![0.0; size];
        sim.matrix = vec![0.0; values];
        sim.states = std::array::from_fn(|_| vec![0.0; states]);
        Ok(Engine {
            sim,
            devices,
            unknowns,
            warnings,
            pattern,
            factors: None,
            diagonals,
            held,
            charges,
            charges_from,
            rounds: 0,
            growth: 2.0,
        })
    }

    /// Sets up the equations at the voltages of the last iteration.
    fn load(&mut self) {
        let sim = &mut self.sim;
        sim.matrix.fill(0.0);
        sim.right.fill(0.0);
        for device in &mut self.devices {
            device.load(sim);
        }
        let shunt = sim.shunt + 1.0 / sim.options.rshunt;
        if shunt != 0.0 {
            for &entry in &self.diagonals {
                sim.matrix[entry] += shunt;
            }
        }
        if !sim.is_dc() {
            return;
        }
        let searching = matches!(sim.phase, Phase::Junction | Phase::Fix);
        for held in &self.held {
            let applies =
                if held.holds { sim.goal == Goal::Start && !sim.use_initial } else { searching };
            if applies {
                for &entry in &held.row {
                    sim.matrix[entry] = 0.0;
                }
                let weight = if held.has_currents { 1e10 } else { 1.0 };
                sim.matrix[held.diagonal] = weight;
                sim.right[held.node] = weight * held.voltage * sim.source_factor;
            }
        }
    }

    /// Solves the equations. The new unknowns are then in `right`.
    fn solve(&mut self, reorder: bool) -> Found {
        let kept = match &mut self.factors {
            Some(factors) if !reorder => factors.again(&self.sim.matrix).is_ok(),
            _ => false,
        };
        if !kept {
            let factors = Factors::new(&self.pattern, &self.sim.matrix);
            self.factors = Some(factors.map_err(|error| self.singular(error))?);
        }
        if let Some(factors) = &mut self.factors {
            factors.solve(&mut self.sim.right);
        }
        Ok(())
    }

    fn singular(&self, Singular(at): Singular) -> Failure {
        Failure::NoSolution(self.unknowns.get(at).map_or_else(String::new, name))
    }

    /// Whether the unknowns changed by no more than the errors that are allowed.
    fn is_settled(&self) -> bool {
        let options = &self.sim.options;
        for (at, unknown) in self.unknowns.iter().enumerate().skip(1) {
            let (new, old) = (self.sim.right[at], self.sim.x[at]);
            let least = match unknown {
                Unknown::Voltage(_) => options.vntol,
                Unknown::Current(_) => options.abstol,
            };
            let difference = (new - old).abs();
            let allowed = options.reltol * old.abs().max(new.abs()) + least;
            if !difference.is_finite() || difference > allowed {
                return false;
            }
        }
        true
    }

    /// Solves the equations until the solution does not change any more.
    fn iterate(&mut self, limit: usize) -> Found {
        // Some circuits need more than the limits that ngspice has by default.
        let limit = limit.max(100);
        if self.sim.goal == Goal::Start && self.sim.use_initial {
            self.load();
            return Ok(());
        }
        let has_guesses = self.held.iter().any(|held| !held.holds);
        let mut again = false;
        let mut reorder = false;
        for round in 1.. {
            self.sim.unsettled = false;
            self.load();
            self.rounds += 1;
            let phase = self.sim.phase;
            reorder |= phase == Phase::Junction || phase == Phase::First && round == 1;
            self.solve(reorder)?;
            reorder = false;
            if round > limit {
                return Err(Failure::NotSettled);
            }
            let mut settled = !self.sim.unsettled && round != 1 && self.is_settled();
            self.sim.phase = match phase {
                Phase::Float => {
                    if self.sim.is_dc() && has_guesses && again {
                        settled = false;
                        again = false;
                    }
                    if settled {
                        // The states of the elements belong to the unknowns that were put in.
                        return Ok(());
                    }
                    Phase::Float
                }
                Phase::Junction => {
                    reorder = true;
                    Phase::Fix
                }
                Phase::Fix => {
                    again = true;
                    if settled { Phase::Float } else { Phase::Fix }
                }
                Phase::First => {
                    reorder = round == 1;
                    Phase::Float
                }
                Phase::Predict | Phase::SmallSignal => Phase::Float,
            };
            std::mem::swap(&mut self.sim.x, &mut self.sim.right);
        }
        unreachable!("the loop ends at the limit")
    }

    /// Finds the state at rest, if need be step by step from an easier circuit.
    pub fn rest(&mut self, goal: Goal, limit: usize) -> Found {
        self.sim.goal = goal;
        self.sim.phase = Phase::Junction;
        let Err(first) = self.iterate(limit) else { return Ok(()) };
        if self.step_conductance(limit, |sim| &mut sim.shunt).is_ok()
            || self.step_conductance(limit, |sim| &mut sim.gmin).is_ok()
            || self.step_sources().is_ok()
        {
            return Ok(());
        }
        Err(first)
    }

    fn clear(&mut self) {
        self.sim.x.fill(0.0);
        self.sim.states[0].fill(0.0);
        self.sim.phase = Phase::Junction;
    }

    /// Starts with a large conductance and lowers it, which `value` picks: one from each node to
    /// ground, or one across each junction.
    fn step_conductance(&mut self, limit: usize, value: fn(&mut Sim) -> &mut f64) -> Found {
        let normal = *value(&mut self.sim);
        let target = self.sim.options.gmin.max(normal);
        let most = self.sim.options.iterations[1].max(1);
        let mut factor: f64 = 10.0;
        let mut good = 1e-2;
        self.clear();
        *value(&mut self.sim) = good / factor;
        let mut kept = (self.sim.x.clone(), self.sim.states[0].clone());
        loop {
            let before = self.rounds;
            if self.iterate(most).is_ok() {
                let rounds = self.rounds - before;
                let now = *value(&mut self.sim);
                self.sim.phase = Phase::Float;
                if now <= target {
                    break;
                }
                kept.0.clone_from(&self.sim.x);
                kept.1.clone_from(&self.sim.states[0]);
                if rounds <= most / 4 {
                    factor = (factor * factor.sqrt()).min(10.0);
                }
                if rounds > 3 * most / 4 {
                    factor = factor.sqrt().max(1.00005);
                }
                good = now;
                *value(&mut self.sim) = if now < factor * target {
                    factor = now / target;
                    target
                } else {
                    now / factor
                };
            } else {
                if factor < 1.00005 {
                    break;
                }
                factor = factor.sqrt().sqrt();
                *value(&mut self.sim) = good / factor;
                self.sim.x.clone_from(&kept.0);
                self.sim.states[0].clone_from(&kept.1);
            }
        }
        *value(&mut self.sim) = normal;
        self.iterate(limit)
    }

    /// Switches the sources off and turns them up.
    fn step_sources(&mut self) -> Found {
        let most = self.sim.options.iterations[1].max(1);
        self.clear();
        self.sim.source_factor = 0.0;
        let mut found = self.iterate(most);
        if found.is_err() {
            self.sim.shunt = self.sim.gmin * 1e10;
            for _ in 0..=10 {
                found = self.iterate(most);
                if found.is_err() {
                    break;
                }
                self.sim.shunt /= 10.0;
                self.sim.phase = Phase::Float;
            }
            self.sim.shunt = 0.0;
        }
        let mut good = 0.0;
        if found.is_ok() {
            let mut kept = (self.sim.x.clone(), self.sim.states[0].clone());
            let mut raise = 0.001;
            self.sim.source_factor = raise;
            while raise >= 1e-7 && good < 1.0 {
                let before = self.rounds;
                found = self.iterate(most);
                self.sim.phase = Phase::Float;
                if found.is_ok() {
                    good = self.sim.source_factor;
                    kept.0.clone_from(&self.sim.x);
                    kept.1.clone_from(&self.sim.states[0]);
                    self.sim.source_factor = good + raise;
                    let rounds = self.rounds - before;
                    if rounds <= most / 4 {
                        raise *= 1.5;
                    }
                    if rounds > 3 * most / 4 {
                        raise *= 0.5;
                    }
                } else {
                    if self.sim.source_factor - good < 1e-8 {
                        break;
                    }
                    raise = (raise / 10.0).min(0.01);
                    self.sim.source_factor = good;
                    self.sim.x.clone_from(&kept.0);
                    self.sim.states[0].clone_from(&kept.1);
                }
                self.sim.source_factor = self.sim.source_factor.min(1.0);
            }
        }
        self.sim.source_factor = 1.0;
        if good == 1.0 { Ok(()) } else { found.and(Err(Failure::NotSettled)) }
    }

    /// Makes room for the values of a new point. Those of the last ones move back.
    pub fn next_point(&mut self) {
        self.sim.states.rotate_right(1);
    }

    /// Finds the state at rest for the next value of a sweep, starting from the last one.
    pub fn sweep(&mut self, is_first: bool) -> Found {
        self.next_point();
        self.sim.goal = Goal::Sweep;
        let limits = self.sim.options.iterations;
        self.sim.phase = if is_first { Phase::Junction } else { Phase::Predict };
        if self.iterate(limits[1]).is_err() {
            self.rest(Goal::Sweep, limits[0])?;
        }
        if is_first {
            let (now, last) = self.sim.states.split_at_mut(1);
            last[0].clone_from(&now[0]);
        }
        Ok(())
    }

    /// Calculates how small signals at each frequency change the unknowns.
    pub fn small_signal(
        &mut self,
        frequencies: impl Iterator<Item = f64>,
        mut point: impl FnMut(&SmallSignal, &Sim, &[Box<dyn Device>]) -> Found,
    ) -> Found {
        let limit = self.sim.options.iterations[0];
        self.rest(Goal::OperatingPoint, limit)?;
        self.sim.phase = Phase::SmallSignal;
        self.load();
        let mut small = SmallSignal {
            matrix: vec![Complex::default(); self.sim.matrix.len()],
            right: vec![Complex::default(); self.sim.x.len()],
            ..SmallSignal::default()
        };
        let mut factors: Option<Factors<Complex>> = None;
        for frequency in frequencies {
            small.frequency = frequency;
            small.omega = std::f64::consts::TAU * frequency;
            small.matrix.fill(Complex::default());
            small.right.fill(Complex::default());
            for device in &self.devices {
                device.load_small(&self.sim, &mut small);
            }
            let kept = factors.as_mut().is_some_and(|f| f.again(&small.matrix).is_ok());
            if !kept {
                let new = Factors::new(&self.pattern, &small.matrix);
                factors = Some(new.map_err(|error| self.singular(error))?);
            }
            if let Some(factors) = &mut factors {
                factors.solve(&mut small.right);
            }
            point(&small, &self.sim, &self.devices)?;
        }
        Ok(())
    }

    /// Lets the charges of an element have so many times the error of others.
    pub fn bear(&mut self, element: usize, error: f64) {
        let from = self.charges_from[element];
        let to = self.charges_from.get(element + 1).copied().unwrap_or(self.charges.len());
        self.charges[from..to].iter_mut().for_each(|c| c.1 = error);
    }

    /// The longest next step that keeps the errors small.
    fn longest_step(&self, step: f64) -> f64 {
        let mut longest = f64::INFINITY;
        for &(charge, bears) in &self.charges {
            longest = longest.min(self.sim.step_for(charge, bears));
        }
        for device in &self.devices {
            device.limit_step(&self.sim, &mut longest);
        }
        // The first order bears steps that get longer quickly, as long as they are far from the error
        // that is allowed. This error goes with the square of the step.
        let most = match self.sim.order {
            1 => (0.1 * (longest * step).sqrt()).clamp(2.0 * step, self.growth * step),
            _ => 2.0 * step,
        };
        longest.min(most)
    }

    /// Finds the state from which time starts.
    pub fn begin(&mut self, [step, stop, max_step]: [f64; 3], shortest: f64) -> Found {
        let limits = self.sim.options.iterations;
        self.sim.step = step;
        self.sim.stop = stop;
        self.sim.time = 0.0;
        self.sim.breaks.times = vec![0.0, stop];
        self.sim.breaks.near = 10.0 * shortest;
        if self.sim.use_initial {
            for held in self.held.iter().filter(|held| held.holds) {
                self.sim.x[held.node] = held.voltage;
            }
        }
        self.rest(Goal::Start, limits[0])?;
        let sim = &mut self.sim;
        sim.goal = Goal::Transient;
        sim.phase = Phase::First;
        sim.order = 1;
        sim.deltas = [max_step; 7];
        sim.delta = (stop / 100.0).min(step) / 10.0;
        sim.ag = [0.0; 7];
        let (now, last) = sim.states.split_at_mut(1);
        last[0].clone_from(&now[0]);
        Ok(())
    }

    /// Follows the circuit over time and calls `point` for each moment.
    pub fn transient(
        &mut self,
        [step, stop, max_step]: [f64; 3],
        mut point: impl FnMut(&Sim, &[Box<dyn Device>]) -> Found,
    ) -> Found {
        let shortest = 1e-11 * max_step;
        let limits = self.sim.options.iterations;
        self.begin([step, stop, max_step], shortest)?;
        // The longest step that would have been taken before the last break.
        let mut usual = stop / 50.0;
        let mut is_first = true;
        loop {
            self.accept();
            point(&self.sim, &self.devices)?;
            let sim = &mut self.sim;
            if almost_equal(sim.time, stop, 100) {
                return Ok(());
            }
            sim.delta = sim.delta.min(max_step);
            let first = sim.breaks.times[0];
            if almost_equal(sim.time, first, 100) || first - sim.time <= shortest {
                // After a break, start again with short steps.
                sim.order = 1;
                let next = sim.breaks.times.get(1).map_or(f64::INFINITY, |next| next - first);
                sim.delta = sim.delta.min(0.1 * usual.min(next));
                if is_first {
                    if sim.use_initial {
                        sim.breaks.add(step, sim.time);
                    }
                    sim.delta /= 10.0;
                }
            }
            while sim.breaks.times[0] < stop
                && (sim.breaks.times[0] <= sim.time + sim.breaks.near
                    || almost_equal(sim.breaks.times[0], sim.time, 100))
            {
                sim.breaks.next();
            }
            if sim.time + sim.delta > sim.breaks.times[0] {
                usual = sim.delta;
                sim.delta = sim.breaks.times[0] - sim.time;
            }
            sim.deltas.rotate_right(1);
            sim.deltas[0] = sim.delta;
            sim.states.rotate_right(1);
            self.advance(&mut is_first, shortest, limits[2])?;
        }
    }

    /// Makes a point in time final.
    pub fn accept(&mut self) {
        for device in &mut self.devices {
            device.accept(&mut self.sim);
        }
        if self.sim.time > self.sim.breaks.times[0] {
            self.sim.breaks.next();
        }
    }

    /// Lets go of how the equations were solved so far, after a large change of a part.
    pub fn forget(&mut self) {
        self.factors = None;
    }

    /// Takes one step in time, a shorter one if need be.
    pub fn advance(&mut self, is_first: &mut bool, shortest: f64, limit: usize) -> Found {
        self.advance_with(is_first, shortest, limit, false)
    }

    /// The same. If it is blind, the error is not looked at: after a jump nothing tells it.
    pub fn advance_with(
        &mut self,
        is_first: &mut bool,
        shortest: f64,
        limit: usize,
        is_blind: bool,
    ) -> Found {
        let accepted = self.sim.x.clone();
        loop {
            let tried = self.sim.delta;
            let before = self.sim.time;
            self.sim.time += tried;
            self.sim.deltas[0] = tried;
            self.sim.prepare_integration();
            let found = self.iterate(limit);
            self.sim.phase = Phase::Predict;
            if *is_first {
                let (past, older) = self.sim.states.split_at_mut(2);
                older[0].clone_from(&past[1]);
                older[1].clone_from(&past[1]);
            }
            if found.is_err() {
                self.sim.x.clone_from(&accepted);
                self.sim.time = before;
                self.sim.delta = tried / 8.0;
                if *is_first {
                    self.sim.phase = Phase::First;
                }
                self.sim.order = 1;
            } else {
                if *is_first {
                    *is_first = false;
                    return Ok(());
                }
                if is_blind {
                    self.sim.delta = self.growth * tried;
                    return Ok(());
                }
                let mut next = self.longest_step(tried);
                if next > 0.9 * tried {
                    if self.sim.order == 1 && self.sim.options.max_order > 1 && next <= 2.0 * tried
                    {
                        self.sim.order = 2;
                        next = self.longest_step(tried);
                        if next <= 1.05 * tried {
                            self.sim.order = 1;
                        }
                    }
                    self.sim.delta = next;
                    return Ok(());
                }
                self.sim.time = before;
                self.sim.delta = next;
            }
            if self.sim.delta <= shortest {
                if tried <= shortest {
                    return Err(Failure::StepTooShort(self.sim.time));
                }
                self.sim.delta = shortest;
            }
        }
    }
}

/// The name of an unknown as people write it.
pub(crate) fn name(unknown: &Unknown) -> String {
    match unknown {
        Unknown::Voltage(node) => format!("v({node})"),
        Unknown::Current(element) => format!("i({element})"),
    }
}
