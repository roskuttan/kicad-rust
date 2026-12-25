//! Power MOSFETs with the vertical structure that LTspice calls VDMOS.

use super::diode::{Junction, Law};
use super::junction::{Block, Warmth, initial, limit_drain, limit_gate};
use super::{Device, Setup};
use crate::matrix::Complex;
use crate::state::{Goal, Phase, Sim, SmallSignal, State};
use ecad_spice::{Element, Setting, Settings};
use std::f64::consts::FRAC_PI_2;

const DRAIN: usize = 0;
const GATE: usize = 1;
const SOURCE: usize = 2;

/// Room among the states: voltages, half of the capacitances, then charges with their currents.
const GS: usize = 0;
const DS: usize = 1;
const HALF_GD: usize = 2;
const CHARGE_GS: usize = 3;
const CHARGE_GD: usize = 5;

pub struct Vdmos {
    block: Block,
    /// Nodes behind the resistances.
    drain: usize,
    gate: usize,
    source: usize,
    /// The anode of the diode between source and drain.
    body: usize,
    diode: Junction,
    state: State,
    law: Channel,
    /// Conductances of drain, gate, source, diode, and from drain to source.
    series: [f64; 4],
    leak: f64,
    /// The resistance of the drain, a part that grows with the voltage, and the voltage where half
    /// of that is there.
    drift: Option<[f64; 3]>,
    off: bool,
    start: [Option<f64>; 2],
    small: [f64; 3],
}

/// How the current of the channel follows the voltages.
struct Channel {
    beta: f64,
    threshold: f64,
    lambda: f64,
    theta: f64,
    /// The slope and the shift of the current below the threshold.
    slope: f64,
    shift: f64,
    triode: f64,
    gate_source: f64,
    least: f64,
    most: f64,
    steepness: f64,
}

impl Channel {
    /// The current with its slopes by the voltages at the gate and at the drain. With `backwards`,
    /// drain and source have changed places.
    fn at(&self, gs: f64, ds: f64) -> [f64; 3] {
        let backwards = ds < 0.0;
        let over = if backwards { gs - ds } else { gs } - self.threshold;
        let across = ds.abs() * self.triode;
        let (by_drain, by_gate) = (1.0 + self.lambda * ds, 1.0 + self.theta * gs);
        let beta = self.beta * by_drain / by_gate;
        let beta_gs = -self.beta * self.theta * by_drain / (by_gate * by_gate);
        let beta_ds = self.beta * self.lambda / by_gate;
        let part = (over - self.shift) / self.slope;
        // Far above the threshold the logarithm is a straight line.
        let (over, over_slope) = if part > 500.0 {
            (over - self.shift, 1.0)
        } else {
            let grown = part.exp();
            (self.slope * grown.ln_1p(), grown / (grown + 1.0))
        };
        if over <= across {
            let square = 0.5 * over * over;
            [beta * square, beta * over * over_slope + beta_gs * square, beta_ds * square]
        } else {
            let middle = over - 0.5 * across;
            [
                beta * across * middle,
                beta * across * over_slope + across * beta_gs * middle,
                across * beta_ds * middle + beta * self.triode * (middle - 0.5 * across),
            ]
        }
    }

    /// The capacitance between gate and drain.
    fn gate_drain(&self, voltage: f64) -> f64 {
        let part = (self.most - self.least) / (1.0 + FRAC_PI_2);
        let bend = self.steepness * voltage;
        part * if voltage > 0.0 { bend.tanh() } else { bend.atan() } + self.most - part
    }
}

impl Vdmos {
    pub fn new(setup: &mut Setup, element: &Element) -> Vdmos {
        let (model, settings) = (setup.model(element), &element.settings);
        if settings.flag("thermal") {
            setup.warnings.push(ecad_spice::Error {
                place: element.place.clone(),
                message: format!("{}: the heating of a part by itself is left out", element.name),
            });
        }
        let kind = element.model.map_or("", |m| setup.circuit.models[m].kind.as_str());
        let is_p = kind.ends_with('p') || model.has("pchan");
        let sign = if is_p { -1.0 } else { 1.0 };
        let warmth = Warmth::new(setup.temperature_of(settings), setup.nominal_temperature(model));
        let ratio = warmth.temperature / warmth.nominal;
        let any = |names: &[&str], default: f64| model.any(names).unwrap_or(default);

        let slope = model.or("ksubthres", 0.1)
            * warmth.factor(model.or("tksubthres1", 0.0), model.or("tksubthres2", 0.0));
        let threshold =
            any(&["vto", "vth0"], 3.0 * sign) - sign * any(&["tcvth", "vtotc"], 0.0) * warmth.rise;
        let law = Channel {
            beta: model.or("kp", 25.0 + 10.0 * sign) * ratio.powf(any(&["mu", "bex"], -1.5)),
            threshold: sign * threshold,
            lambda: model.or("lambda", 0.0),
            theta: model.or("theta", 0.0),
            slope,
            shift: model.or("subshift", 0.0),
            triode: model.or("mtriode", 1.0),
            gate_source: model.or("cgs", 1.4e-9),
            least: model.or("cgdmin", 2e-11),
            most: model.or("cgdmax", 2e-9),
            steepness: model.or("a", 1.0),
        };

        let grown = |name: &str| {
            warmth.factor(model.or(&format!("{name}1"), 0.0), model.or(&format!("{name}2"), 0.0))
        };
        let by_drain = match model.get("texp0") {
            Some(exponent) => ratio.powf(exponent),
            None => grown("trd"),
        };
        let resistances = [
            model.or("rd", 0.0) * by_drain,
            model.or("rg", 0.0) * grown("trg"),
            model.or("rs", 0.0) * grown("trs"),
            model.or("rb", 0.0) * grown("trb"),
        ];
        let drift = model.get("rq").zip(model.get("vq")).map(|(resistance, voltage)| {
            [resistances[0], resistance * ratio.powf(model.or("texp1", 0.3)), voltage.abs()]
        });
        let mut nodes = element.nodes[..3].to_vec();
        let mut inner = |outer: usize, place: usize, name: &str| {
            if resistances[place] <= 0.0 {
                return outer;
            }
            nodes.push(setup.inner_node(element, name));
            nodes.len() - 1
        };
        let drain = inner(DRAIN, 0, "drain");
        let gate = inner(GATE, 1, "gate");
        let source = inner(SOURCE, 2, "source");
        let body = inner(SOURCE, 3, "body");
        let groups: [&[usize]; 7] = [
            &[drain, gate, source],
            &[DRAIN, drain],
            &[GATE, gate],
            &[SOURCE, source],
            &[DRAIN, SOURCE],
            &[SOURCE, body],
            &[body, DRAIN],
        ];
        let mut block = Block::new(setup, nodes, &groups);
        block.sign = sign;
        // ngspice leaves the capacitances of the gate as they are for transistors in parallel.
        block.count = settings.or("m", 1.0);

        let mut diode = Settings::default();
        for (name, default) in [("is", 1e-14), ("vj", 0.8), ("cjo", 5e-10), ("ibv", 1e-10)] {
            diode.set(name, model.or(name, default));
        }
        for name in ["n", "tt", "eg", "xti", "m", "fc"] {
            if let Some(value) = model.get(name) {
                diode.set(name, value);
            }
        }
        diode.set("nbv", model.or("nbv", 1.0));
        if let Some(voltage) = model.get("bv") {
            diode.0.insert("bv".to_string(), Setting::Number(voltage.abs()));
        }
        let none = Settings::default();
        let diode = Law::new(&diode, &none, warmth, (1.0, 0.0), setup.options.reltol);
        let off = settings.flag("off");
        let state = setup.states(3);
        setup.charge();
        setup.charge();
        Vdmos {
            block,
            drain,
            gate,
            source,
            body,
            diode: Junction::new(setup, diode, off),
            state,
            law,
            series: resistances.map(|r| if r > 0.0 { 1.0 / r } else { 0.0 }),
            leak: match model.get("rds") {
                Some(resistance) if resistance > 0.0 => 1.0 / resistance,
                _ => 1e-15,
            },
            drift,
            off,
            start: [initial(settings, 0, "icvds"), initial(settings, 1, "icvgs")],
            small: [0.0; 3],
        }
    }

    /// The voltages at the gate and the drain, both from the source.
    fn voltages(&self, sim: &mut Sim) -> [f64; 2] {
        let state = self.state;
        match sim.phase {
            Phase::SmallSignal => [sim.states[0][state + GS], sim.states[0][state + DS]],
            Phase::First => [sim.last(state + GS), sim.last(state + DS)],
            Phase::Junction | Phase::Fix if self.off => [0.0; 2],
            Phase::Junction => {
                let sign = self.block.sign;
                let is_initial = sim.use_initial && sim.goal == Goal::Start;
                let given = |place: usize, node: usize| match self.start[place] {
                    Some(voltage) => sign * voltage,
                    None if is_initial => self.block.voltage(sim, node, SOURCE),
                    None => 0.0,
                };
                let (ds, gs) = (given(0, DRAIN), given(1, GATE));
                if ds == 0.0 && gs == 0.0 && !is_initial {
                    return [self.law.threshold + 0.1, 0.0];
                }
                [gs, ds]
            }
            phase => {
                let (gs, ds) = if phase == Phase::Predict {
                    let new = (sim.predicted(state + GS), sim.predicted(state + DS));
                    for at in [GS, DS] {
                        *sim.now(state + at) = sim.last(state + at);
                    }
                    new
                } else {
                    let to_source = |node: usize| self.block.voltage(sim, node, self.source);
                    (to_source(self.gate), to_source(self.drain))
                };
                let (old_gs, old_ds) = (sim.states[0][state + GS], sim.states[0][state + DS]);
                limit(gs, ds, old_gs, old_ds, self.law.threshold)
            }
        }
    }
}

/// Keeps changes small. Which voltage at the gate counts depends on the direction of the current.
pub fn limit(gs: f64, ds: f64, old_gs: f64, old_ds: f64, threshold: f64) -> [f64; 2] {
    let gd = gs - ds;
    if old_ds >= 0.0 {
        let gs = limit_gate(gs, old_gs, threshold);
        [gs, limit_drain(gs - gd, old_ds)]
    } else {
        let gd = limit_gate(gd, old_gs - old_ds, threshold);
        let ds = -limit_drain(gd - gs, -old_ds);
        [gd + ds, ds]
    }
}

impl Device for Vdmos {
    fn load(&mut self, sim: &mut Sim) {
        let start = self.start[0].map_or_else(
            || self.block.voltage(sim, SOURCE, DRAIN),
            |voltage| -self.block.sign * voltage,
        );
        self.block.clear();
        self.diode.load(sim, &mut self.block, [self.body, DRAIN], start);
        let [gs, ds] = self.voltages(sim);
        let gd = gs - ds;
        let [current, by_gate, by_drain] = self.law.at(gs, ds);
        let state = self.state;
        let Vdmos { drain, gate, source, body, .. } = *self;
        if let Some([least, most, half]) = self.drift
            && ds >= 0.0
        {
            let across = self.block.voltage(sim, DRAIN, SOURCE);
            let resistance = least + most * (across / (across + half));
            let resistance = if resistance > 0.0 { resistance } else { least };
            self.series[0] = 1.0 / resistance + sim.gmin;
        }
        let half_gd = 0.5 * self.law.gate_drain(gd);
        if sim.phase == Phase::SmallSignal {
            self.small = [by_gate, by_drain, 2.0 * half_gd];
            return;
        }

        // The charges follow from the capacitances step by step.
        let mut charges = [(0.0, 0.0); 2];
        if sim.goal == Goal::Transient {
            let (last_gs, last_ds) = (sim.last(state + GS), sim.last(state + DS));
            let gate_drain = half_gd + sim.last(state + HALF_GD);
            let parts = [
                (CHARGE_GS, gs - last_gs, self.law.gate_source),
                (CHARGE_GD, gd - (last_gs - last_ds), gate_drain),
            ];
            for ((at, change, capacitance), rate) in parts.into_iter().zip(&mut charges) {
                let charge = match sim.phase {
                    Phase::First => sim.last(state + at),
                    Phase::Predict => sim.predicted(state + at),
                    _ => sim.last(state + at) + change * capacitance,
                };
                if sim.phase == Phase::First {
                    *sim.now(state + at) = charge;
                } else {
                    *rate = (sim.charge(state + at, charge), sim.ag[0] * capacitance);
                }
            }
        } else {
            *sim.now(state + CHARGE_GS) = gs * self.law.gate_source;
            *sim.now(state + CHARGE_GD) = gd * 2.0 * half_gd;
        }
        *sim.now(state + HALF_GD) = half_gd;
        *sim.now(state + GS) = gs;
        *sim.now(state + DS) = ds;

        let block = &mut self.block;
        let (from_source, from_drain) = ([gate, source], [gate, drain]);
        if ds >= 0.0 {
            let slopes = [(from_source, by_gate, gs), ([drain, source], by_drain, ds)];
            block.flow([drain, source], current, &slopes);
        } else {
            let slopes = [(from_drain, by_gate, gd), ([source, drain], by_drain, -ds)];
            block.flow([source, drain], current, &slopes);
        }
        block.flow(from_source, charges[0].0, &[(from_source, charges[0].1, gs)]);
        block.flow(from_drain, charges[1].0, &[(from_drain, charges[1].1, gd)]);
        let inner = [(DRAIN, drain), (GATE, gate), (SOURCE, source), (SOURCE, body)];
        for ((outer, inner), conductance) in inner.into_iter().zip(self.series) {
            if inner != outer {
                block.conduct(outer, inner, conductance);
            }
        }
        block.conduct(DRAIN, SOURCE, self.leak);
        block.load(sim);
    }

    fn load_small(&self, sim: &Sim, small: &mut SmallSignal) {
        self.flows(sim, |path, control, conductance, capacitance| {
            self.block.small(small, path, control, conductance, capacitance);
        });
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        if terminal > 2 { 0.0 } else { self.block.current(sim, terminal) }
    }

    fn small_current(
        &self,
        sim: &Sim,
        small: &SmallSignal,
        x: &[Complex],
        terminal: usize,
    ) -> Complex {
        let mut current = Complex::default();
        self.flows(sim, |path, control, conductance, capacitance| {
            let admittance = Complex::new(conductance, small.omega * capacitance);
            current += self.block.small_part(x, terminal, path, control, admittance);
        });
        current
    }
}

impl Vdmos {
    /// The currents for small signals.
    fn flows(&self, sim: &Sim, mut add: impl FnMut([usize; 2], [usize; 2], f64, f64)) {
        let Vdmos { drain, gate, source, body, .. } = *self;
        let [by_gate, by_drain, gate_drain] = self.small;
        let (path, control) = if sim.states[0][self.state + DS] >= 0.0 {
            ([drain, source], [gate, source])
        } else {
            ([source, drain], [gate, drain])
        };
        add(path, control, by_gate, 0.0);
        add(path, path, by_drain, 0.0);
        add([gate, source], [gate, source], 0.0, self.law.gate_source);
        add([gate, drain], [gate, drain], 0.0, gate_drain);
        let inner = [(DRAIN, drain), (GATE, gate), (SOURCE, source), (SOURCE, body)];
        for ((outer, inner), conductance) in inner.into_iter().zip(self.series) {
            if inner != outer {
                add([outer, inner], [outer, inner], conductance, 0.0);
            }
        }
        add([DRAIN, SOURCE], [DRAIN, SOURCE], self.leak, 0.0);
        add([body, DRAIN], [body, DRAIN], self.diode.conductance, self.diode.capacitance);
    }
}
