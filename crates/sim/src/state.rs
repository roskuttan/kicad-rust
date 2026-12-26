//! The numbers of a simulation while it runs: unknowns, equations, past values, settings.

use crate::matrix::{Complex, Entry};
use ecad_spice::{Settings, Work};

/// Settings of the simulator, named as in `.options`.
#[derive(Clone, PartialEq, Debug)]
pub struct Options {
    /// The relative error allowed (`reltol`).
    pub reltol: f64,
    /// The errors allowed for currents, voltages and charges.
    pub abstol: f64,
    pub vntol: f64,
    pub chgtol: f64,
    /// How far estimates of the error in time are trusted (`trtol`).
    pub trtol: f64,
    /// The conductance that is put across junctions.
    pub gmin: f64,
    /// A resistor from each node to ground, if it is not infinite.
    pub rshunt: f64,
    /// How often equations are solved for one point: the first one, one of a sweep, one in time.
    pub iterations: [usize; 3],
    pub method: Method,
    pub max_order: usize,
    /// 0.5 for the trapezoidal rule, less to damp ringing.
    pub xmu: f64,
    /// The temperature at which models were measured, in kelvin.
    pub nominal_temperature: f64,
    /// Default sizes of MOS transistors.
    pub mos_length: f64,
    pub mos_width: f64,
    pub mos_drain_area: f64,
    pub mos_source_area: f64,
}

/// How quantities are integrated over time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    Trapezoidal,
    Gear,
}

impl Default for Options {
    fn default() -> Options {
        Options::new(&Settings::default())
    }
}

impl Options {
    pub fn new(settings: &Settings) -> Options {
        let number = |name, default| settings.get(name).unwrap_or(default);
        let count = |name, default| settings.get(name).map_or(default, |n| n.max(1.0) as usize);
        let gear = settings.text("method").is_some_and(|method| method.starts_with('g'));
        Options {
            reltol: number("reltol", 1e-3),
            abstol: number("abstol", 1e-12),
            vntol: number("vntol", 1e-6),
            chgtol: number("chgtol", 1e-14),
            trtol: number("trtol", 7.0),
            gmin: number("gmin", 1e-12),
            rshunt: number("rshunt", f64::INFINITY),
            iterations: [count("itl1", 100), count("itl2", 50), count("itl4", 10)],
            method: if gear { Method::Gear } else { Method::Trapezoidal },
            max_order: count("maxord", 2).min(if gear { 6 } else { 2 }),
            xmu: number("xmu", 0.5),
            nominal_temperature: number("tnom", 27.0) + ZERO_CELSIUS,
            mos_length: number("defl", 1e-4),
            mos_width: number("defw", 1e-4),
            mos_drain_area: number("defad", 0.0),
            mos_source_area: number("defas", 0.0),
        }
    }
}

/// 0 degrees Celsius in kelvin.
pub const ZERO_CELSIUS: f64 = 273.15;

/// What is being calculated.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal {
    OperatingPoint,
    /// The state before a transient analysis starts.
    Start,
    Sweep,
    Transient,
}

/// Where the values for the next iteration come from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// Junctions start at a voltage where they begin to conduct.
    Junction,
    /// Elements marked `off` are kept off.
    Fix,
    /// The last iteration.
    Float,
    /// The first step in time.
    First,
    /// The last point.
    Predict,
    /// The small signal values are needed.
    SmallSignal,
}

/// A place in the state vectors.
pub type State = usize;

pub struct Sim {
    pub options: Options,
    pub goal: Goal,
    pub phase: Phase,
    /// Start from the initial conditions of the elements instead of a solution (`uic`).
    pub use_initial: bool,
    pub time: f64,
    pub delta: f64,
    /// The last steps in time, the present one first.
    pub deltas: [f64; 7],
    pub order: usize,
    /// Factors for integration.
    pub ag: [f64; 7],
    /// The step and the end that the analysis asks for.
    pub step: f64,
    pub stop: f64,
    pub gmin: f64,
    /// A conductance that is put from each node to ground while a solution is searched.
    pub shunt: f64,
    /// The part of all sources that is on while a solution is searched.
    pub source_factor: f64,
    /// The unknowns from the last iteration. Place 0 is ground.
    pub x: Vec<f64>,
    pub matrix: Vec<f64>,
    pub right: Vec<f64>,
    /// Values that elements remember, now and at the last points.
    pub states: [Vec<f64>; 8],
    /// Set by elements that had to limit a change.
    pub unsettled: bool,
    pub breaks: Breaks,
    pub work: Work,
}

/// Moments that the simulation must not step over.
#[derive(Clone, Debug, Default)]
pub struct Breaks {
    /// In ascending order. The last one is the end.
    pub times: Vec<f64>,
    /// Moments closer than this are one.
    pub near: f64,
}

impl Breaks {
    pub fn add(&mut self, time: f64, now: f64) {
        if time <= now || almost_equal(time, now, 3) {
            return;
        }
        let at = self.times.partition_point(|&other| other < time);
        let last = self.times.len().saturating_sub(1);
        if let Some(next) = self.times.get_mut(at)
            && *next - time <= self.near
        {
            // The end stays where it is.
            if at < last {
                *next = time;
            }
        } else if at == 0 || time - self.times[at - 1] > self.near {
            self.times.insert(at, time);
        }
    }

    /// Takes the first one out, but not the end.
    pub fn next(&mut self) {
        if self.times.len() > 1 {
            self.times.remove(0);
        }
    }
}

/// Whether two numbers differ in their last digits only.
pub fn almost_equal(a: f64, b: f64, steps: i64) -> bool {
    if a == b {
        return true;
    }
    let order = |x: f64| {
        let bits = x.to_bits() as i64;
        if bits < 0 { i64::MIN.wrapping_sub(bits) } else { bits }
    };
    a.is_finite() && b.is_finite() && order(a).wrapping_sub(order(b)).saturating_abs() <= steps
}

impl Sim {
    pub fn new(options: Options) -> Sim {
        Sim {
            goal: Goal::OperatingPoint,
            phase: Phase::Junction,
            use_initial: false,
            time: 0.0,
            delta: 0.0,
            deltas: [0.0; 7],
            order: 1,
            ag: [0.0; 7],
            step: 0.0,
            stop: 0.0,
            gmin: options.gmin,
            shunt: 0.0,
            source_factor: 1.0,
            x: Vec::new(),
            matrix: Vec::new(),
            right: Vec::new(),
            states: Default::default(),
            unsettled: false,
            breaks: Breaks::default(),
            work: Work::default(),
            options,
        }
    }

    /// Whether capacitors have no effect, that is, whether time stands still.
    pub fn is_dc(&self) -> bool {
        self.goal != Goal::Transient
    }

    /// Whether the initial conditions of elements are to be used now.
    pub fn takes_initial(&self) -> bool {
        self.use_initial && self.phase == Phase::First
            || self.use_initial && self.goal == Goal::Start && self.phase == Phase::Junction
    }

    pub fn voltage(&self, a: usize, b: usize) -> f64 {
        self.x[a] - self.x[b]
    }

    pub fn now(&mut self, state: State) -> &mut f64 {
        &mut self.states[0][state]
    }

    pub fn last(&self, state: State) -> f64 {
        self.states[1][state]
    }

    /// The part of the rate of change of a charge that follows from its past. The charge is at
    /// `state`, its rate after it.
    pub fn history(&self, state: State) -> f64 {
        let (ag, states) = (&self.ag, &self.states);
        match (self.options.method, self.order) {
            (Method::Trapezoidal, 1) => ag[1] * states[1][state],
            (Method::Trapezoidal, _) => -ag[1] * states[1][state + 1] - ag[0] * states[1][state],
            (Method::Gear, order) => (1..=order).map(|i| ag[i] * states[i][state]).sum(),
        }
    }

    /// Takes a new charge and gives the current into it at this moment.
    pub fn charge(&mut self, state: State, charge: f64) -> f64 {
        self.states[0][state] = charge;
        if self.phase == Phase::First {
            self.states[1][state] = charge;
        }
        let current = self.ag[0] * self.states[0][state] + self.history(state);
        self.states[0][state + 1] = current;
        if self.phase == Phase::First {
            self.states[1][state + 1] = current;
        }
        current
    }

    /// Prepares the factors for integration with the present step.
    pub fn prepare_integration(&mut self) {
        let (delta, order) = (self.delta, self.order);
        self.ag = [0.0; 7];
        match (self.options.method, order) {
            (Method::Trapezoidal, 1) => {
                self.ag[0] = 1.0 / delta;
                self.ag[1] = -1.0 / delta;
            }
            (Method::Trapezoidal, _) => {
                let xmu = self.options.xmu;
                self.ag[0] = 1.0 / delta / (1.0 - xmu);
                self.ag[1] = xmu / (1.0 - xmu);
            }
            (Method::Gear, _) => {
                // The factors are such that polynomials up to this order are followed exactly.
                let mut m = [[0.0; 7]; 7];
                m[0][..=order].fill(1.0);
                let mut past = 0.0;
                for i in 1..=order {
                    past += self.deltas[i - 1];
                    let mut power = 1.0;
                    for row in m.iter_mut().take(order + 1).skip(1) {
                        power *= past / delta;
                        row[i] = power;
                    }
                }
                let ag = &mut self.ag;
                ag[1] = -1.0 / delta;
                for i in 1..=order {
                    for j in i + 1..=order {
                        m[j][i] /= m[i][i];
                        for k in i + 1..=order {
                            m[j][k] -= m[j][i] * m[i][k];
                        }
                        ag[j] -= m[j][i] * ag[i];
                    }
                }
                for i in (0..=order).rev() {
                    for j in i + 1..=order {
                        ag[i] -= m[i][j] * ag[j];
                    }
                    ag[i] /= m[i][i];
                }
            }
        }
    }

    /// The longest step for which the error in a charge stays small enough, or so many times that.
    pub fn step_for(&self, state: State, bears: f64) -> f64 {
        const GEAR: [f64; 6] =
            [0.5, 0.2222222222, 0.1363636364, 0.096, 0.07299270073, 0.05830903790];
        const TRAPEZOIDAL: [f64; 2] = [0.5, 0.08333333333];
        let options = &self.options;
        let (order, states) = (self.order, &self.states);
        let largest = |at: usize| states[0][at].abs().max(states[1][at].abs());
        let by_current = options.abstol + options.reltol * largest(state + 1);
        let by_charge = options.reltol * largest(state).max(options.chgtol) / self.delta;
        let allowed = by_current.max(by_charge);
        // The next derivative, from divided differences.
        let mut differences = [0.0; 8];
        for (difference, states) in differences.iter_mut().zip(&states[..=order + 1]) {
            *difference = states[state];
        }
        let mut spans = self.deltas;
        for left in (0..=order).rev() {
            for i in 0..=left {
                differences[i] = (differences[i] - differences[i + 1]) / spans[i];
            }
            for i in 0..left {
                spans[i] = spans[i + 1] + self.deltas[i];
            }
        }
        let factor = match options.method {
            Method::Gear => GEAR[order - 1],
            Method::Trapezoidal => TRAPEZOIDAL[order - 1],
        };
        let step = bears * options.trtol * allowed / options.abstol.max(factor * differences[0].abs());
        match order {
            1 => step,
            2 => step.sqrt(),
            _ => step.powf(1.0 / order as f64),
        }
    }
}

/// The equations of a small signal analysis at one frequency.
#[derive(Default)]
pub struct SmallSignal {
    /// The angular frequency.
    pub omega: f64,
    pub frequency: f64,
    pub matrix: Vec<Complex>,
    pub right: Vec<Complex>,
}

impl SmallSignal {
    /// Adds a conductance and a capacitance to an entry.
    pub fn add(&mut self, entry: Entry, conductance: f64, capacitance: f64) {
        self.matrix[entry] += Complex::new(conductance, self.omega * capacitance);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaks_are_sorted_and_apart() {
        let mut breaks = Breaks { times: vec![0.0, 10.0], near: 0.1 };
        for time in [5.0, 3.0, 5.05, 2.95, 9.95, 0.5, 1.0] {
            breaks.add(time, 1.0);
        }
        assert_eq!(breaks.times, [0.0, 2.95, 5.0, 10.0]);
    }

    #[test]
    fn follows_a_parabola() {
        for (method, order) in
            [(Method::Trapezoidal, 2), (Method::Gear, 2), (Method::Gear, 3), (Method::Gear, 1)]
        {
            let mut sim = Sim::new(Options { method, ..Options::default() });
            let charge = |t: f64| if order == 1 { 3.0 * t } else { 2.0 * t * t - t };
            let rate = |t: f64| if order == 1 { 3.0 } else { 4.0 * t - 1.0 };
            sim.deltas = [0.1, 0.2, 0.05, 0.1, 0.1, 0.1, 0.1];
            sim.delta = 0.1;
            sim.order = order;
            sim.phase = Phase::Float;
            let mut time = 1.0;
            for (i, delta) in [0.0, 0.1, 0.2, 0.05, 0.1].into_iter().enumerate() {
                time -= delta;
                sim.states[i] = vec![charge(time), rate(time)];
            }
            sim.prepare_integration();
            let current = sim.charge(0, charge(1.0));
            assert!((current - rate(1.0)).abs() < 1e-9, "{method:?} {order}: {current}");
        }
    }
}
