//! Switches worked by a voltage or a current.

use super::{Device, Pair, Setup, into};
use crate::matrix::Complex;
use crate::state::{Phase, Sim, SmallSignal, State};
use ecad_spice::Element;

/// What a switch does. Between its thresholds it depends on where it came from.
const OFF: f64 = 0.0;
const ON: f64 = 1.0;
const STAYS_OFF: f64 = 2.0;
const STAYS_ON: f64 = 3.0;

pub struct Switch {
    pair: Pair,
    /// Two nodes, or a current and ground.
    control: [usize; 2],
    threshold: f64,
    /// Below zero, the switch changes slowly between the thresholds instead of late.
    hysteresis: f64,
    on: f64,
    off: f64,
    starts_on: bool,
    /// What it does, and the value that works it.
    state: State,
}

impl Switch {
    pub fn new(
        setup: &mut Setup,
        element: &Element,
        through: Option<usize>,
        starts_on: bool,
    ) -> Switch {
        let model = setup.model(element);
        let (control, threshold, hysteresis) = match through {
            Some(element) => ([setup.currents[element], 0], "it", "ih"),
            None => ([element.nodes[2], element.nodes[3]], "vt", "vh"),
        };
        let conductance = |name, default| model.get(name).map_or(default, |r| 1.0 / r);
        Switch {
            pair: setup.pair(element.nodes[0], element.nodes[1]),
            control,
            threshold: model.or(threshold, 0.0),
            hysteresis: model.or(hysteresis, 0.0),
            on: conductance("ron", 1.0),
            off: conductance("roff", 1e-12),
            starts_on,
            state: setup.states(2),
        }
    }

    fn conductance(&self, sim: &Sim) -> f64 {
        let state = sim.states[0][self.state];
        if state == ON || state == STAYS_ON { self.on } else { self.off }
    }
}

impl Device for Switch {
    fn load(&mut self, sim: &mut Sim) {
        let value = sim.voltage(self.control[0], self.control[1]);
        let (now, last) = (*sim.now(self.state), sim.last(self.state));
        let reach = self.hysteresis.abs();
        let above = value > self.threshold + reach;
        let below = value < self.threshold - reach;
        let state = match sim.phase {
            Phase::SmallSignal => now,
            Phase::Junction | Phase::Fix if self.starts_on => {
                if above {
                    ON
                } else {
                    STAYS_ON
                }
            }
            Phase::Junction | Phase::Fix => {
                if below {
                    OFF
                } else {
                    STAYS_OFF
                }
            }
            _ if above => ON,
            _ if below => OFF,
            Phase::Float if self.hysteresis > 0.0 => now,
            _ if self.hysteresis > 0.0 => last,
            _ if last == STAYS_OFF || last == STAYS_ON => last,
            Phase::Float => {
                if last == ON {
                    STAYS_OFF
                } else {
                    STAYS_ON
                }
            }
            _ => {
                if last == ON {
                    OFF
                } else {
                    ON
                }
            }
        };
        if sim.phase == Phase::Float && state != now {
            sim.unsettled = true;
        }
        *sim.now(self.state) = state;
        *sim.now(self.state + 1) = value;
        let conductance = self.conductance(sim);
        self.pair.conduct(sim, conductance);
    }

    fn load_small(&self, sim: &Sim, small: &mut SmallSignal) {
        self.pair.small(small, self.conductance(sim), 0.0);
    }

    /// Comes close to a threshold with short steps.
    fn limit_step(&self, sim: &Sim, step: &mut f64) {
        let value = sim.states[0][self.state + 1];
        let change = value - sim.last(self.state + 1);
        let limit = if sim.states[0][self.state] == OFF {
            let left = self.threshold + self.hysteresis - value;
            if left <= 0.0 || change <= 0.0 {
                return;
            }
            left * 0.75 + 0.05
        } else {
            let left = self.threshold - self.hysteresis - value;
            if left >= 0.0 || change >= 0.0 {
                return;
            }
            left * 0.75 - 0.05
        };
        *step = step.min(limit / change * sim.deltas[0]);
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        let current = self.pair.voltage(sim) * self.conductance(sim);
        into(terminal, current)
    }

    fn small_current(&self, sim: &Sim, _: &SmallSignal, x: &[Complex], terminal: usize) -> Complex {
        into(terminal, Complex::from(self.conductance(sim)) * self.pair.small_voltage(x))
    }
}
