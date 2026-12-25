//! Junction FETs after Shichman and Hodges, with the doping profile of Parker and Skellern.

use super::junction::{
    Block, Depletion, Warmth, conduction, critical_voltage, initial, limit_gate,
};
use super::{Device, Setup};
use crate::matrix::Complex;
use crate::state::{Goal, Phase, Sim, SmallSignal, State};
use ecad_spice::Element;

const DRAIN: usize = 0;
const GATE: usize = 1;
const SOURCE: usize = 2;

/// Room among the states: voltages from the gate, currents into gate and drain, and their slopes by
/// the voltages from the gate to the source and to the drain.
const GS: usize = 0;
const GD: usize = 1;
const CURRENTS: usize = 2;
const SLOPES: usize = 4;

pub struct JunctionFet {
    block: Block,
    /// Nodes behind the resistances.
    drain: usize,
    source: usize,
    /// Conductances of drain and source.
    series: [f64; 2],
    beta: f64,
    threshold: f64,
    lambda: f64,
    /// How the current grows: by the square of the voltage above the threshold and by its cube.
    square: f64,
    cube: f64,
    vt: f64,
    saturation: f64,
    critical: f64,
    /// To source and drain.
    layers: [Depletion; 2],
    state: State,
    charges: [State; 2],
    off: bool,
    /// The voltages of drain and gate from the source at the start.
    start: [Option<f64>; 2],
    /// The channel's slopes by gate and drain, then conductance and capacitance to source and drain.
    small: ([f64; 2], [(f64, f64); 2]),
}

impl JunctionFet {
    pub fn new(setup: &mut Setup, element: &Element) -> Result<JunctionFet, String> {
        let (model, settings) = (setup.model(element), &element.settings);
        let level = model.or("level", 1.0);
        if level != 1.0 {
            return Err(format!("JFET models of level {level} are not supported yet"));
        }
        let any = |names: &[&str], default: f64| model.any(names).unwrap_or(default);
        let kind = element.model.map_or("", |m| setup.circuit.models[m].kind.as_str());
        let sign = if kind == "pjf" { -1.0 } else { 1.0 };
        let warmth = Warmth::new(setup.temperature_of(settings), setup.nominal_temperature(model));
        let area = settings.or("area", 1.0);

        let given = any(&["vt0", "vto"], -2.0);
        let threshold = match model.get("vtotc") {
            Some(rise) => given + rise * warmth.rise,
            None => given - model.or("tcv", 0.0) * warmth.rise,
        };
        let ratio = warmth.temperature / warmth.nominal;
        let beta = model.or("beta", 1e-4)
            * match model.get("betatce") {
                Some(rise) => 1.01f64.powf(rise * warmth.rise),
                None => ratio.powf(model.or("bex", 0.0)),
            };
        // The exponent counts only if the model gives it.
        let exponent = model.or("xti", 0.0);
        let grown = warmth.saturation(any(&["eg"], 1.11), exponent, 1.0).exp();
        let saturation = area * model.or("is", 1e-14) * grown;
        let square = model.or("b", 1.0);

        let potential = model.or("pb", 1.0);
        let (warm, factor) = warmth.junction(potential, 0.5);
        let fraction = model.or("fc", 0.5).min(0.95);
        let layer =
            |name: &str| Depletion::new(area * factor * model.or(name, 0.0), warm, 0.5, fraction);
        let series = ["rd", "rs"].map(|name| {
            let resistance = model.or(name, 0.0);
            if resistance > 0.0 { area / resistance } else { 0.0 }
        });
        let mut nodes = element.nodes[..3].to_vec();
        let mut inner = |outer: usize, name: &str| {
            if series[outer / 2] == 0.0 {
                return outer;
            }
            nodes.push(setup.inner_node(element, name));
            nodes.len() - 1
        };
        let (drain, source) = (inner(DRAIN, "drain"), inner(SOURCE, "source"));
        let groups: [&[usize]; 3] = [&[drain, GATE, source], &[DRAIN, drain], &[SOURCE, source]];
        let mut block = Block::new(setup, nodes, &groups);
        block.sign = sign;
        block.count = settings.or("m", 1.0);
        Ok(JunctionFet {
            block,
            drain,
            source,
            series,
            beta: beta * area,
            threshold,
            lambda: model.or("lambda", 0.0),
            square,
            cube: (1.0 - square) / (potential - given),
            vt: warmth.vt,
            saturation,
            critical: critical_voltage(warmth.vt, saturation),
            layers: [layer("cgs"), layer("cgd")],
            state: setup.states(SLOPES + 4),
            charges: [setup.charge(), setup.charge()],
            off: settings.flag("off"),
            start: [initial(settings, 0, "icvds"), initial(settings, 1, "icvgs")],
            small: Default::default(),
        })
    }

    /// The voltages from the gate to source and drain.
    fn voltages(&self, sim: &mut Sim) -> [f64; 2] {
        let state = self.state;
        match sim.phase {
            Phase::SmallSignal => [GS, GD].map(|at| sim.states[0][state + at]),
            Phase::First => [GS, GD].map(|at| sim.last(state + at)),
            Phase::Junction if sim.use_initial && sim.goal == Goal::Start => {
                let given = |place: usize, node: usize| match self.start[place] {
                    Some(voltage) => self.block.sign * voltage,
                    None => self.block.voltage(sim, node, SOURCE),
                };
                let (ds, gs) = (given(0, DRAIN), given(1, GATE));
                [gs, gs - ds]
            }
            Phase::Junction if !self.off => [-1.0; 2],
            Phase::Junction | Phase::Fix if self.off => [0.0; 2],
            phase => {
                let new = if phase == Phase::Predict {
                    let new = [GS, GD].map(|at| sim.predicted(state + at));
                    for at in 0..SLOPES + 4 {
                        *sim.now(state + at) = sim.last(state + at);
                    }
                    new
                } else {
                    [self.source, self.drain].map(|node| self.block.voltage(sim, GATE, node))
                };
                [GS, GD].map(|at| {
                    let old = sim.states[0][state + at];
                    let new = sim.limit_junction(new[at], old, self.vt, self.critical);
                    limit_gate(new, old, self.threshold)
                })
            }
        }
    }

    /// The current through the channel and its slopes by the voltages of gate and drain, both from
    /// the side with the lower voltage.
    fn channel(&self, gate: f64, across: f64) -> [f64; 3] {
        let over = gate - self.threshold;
        if over <= 0.0 {
            return [0.0; 3];
        }
        let beta = self.beta * (1.0 + self.lambda * across);
        let (shape, by_gate, by_drain) = if over >= across {
            let part = 2.0 * self.square + 3.0 * self.cube * (over - across);
            let shape = across * (across * (self.cube * across - self.square) + over * part);
            (shape, across * (part + 3.0 * self.cube * over), (over - across) * part)
        } else {
            let cube = self.cube * over;
            (over * over * (self.square + cube), over * (2.0 * self.square + 3.0 * cube), 0.0)
        };
        [beta * shape, beta * by_gate, beta * by_drain + self.beta * self.lambda * shape]
    }
}

impl Device for JunctionFet {
    fn load(&mut self, sim: &mut Sim) {
        let [gs, gd] = self.voltages(sim);
        if sim.phase == Phase::Junction || sim.phase == Phase::First {
            sim.unsettled = true;
        }
        let ds = gs - gd;
        let (drain, source, state) = (self.drain, self.source, self.state);
        self.block.clear();
        // The channel, seen from the side with the lower voltage.
        let (path, gate, across) =
            if ds >= 0.0 { ([drain, source], gs, ds) } else { ([source, drain], gd, -ds) };
        let [current, by_gate, by_drain] = self.channel(gate, across);
        self.small.0 = [by_gate, by_drain];
        let slopes = [([GATE, path[1]], by_gate, gate), (path, by_drain, across)];
        self.block.flow(path, current, &slopes);

        let mut gate_currents = [(0.0, 0.0); 2];
        for (place, voltage) in [gs, gd].into_iter().enumerate() {
            let (mut current, mut slope) = conduction(voltage, self.vt, self.saturation);
            current += sim.gmin * voltage;
            slope += sim.gmin;
            if sim.needs_charges() {
                let (charge, capacitance) = self.layers[place].at(voltage);
                if sim.phase == Phase::SmallSignal {
                    self.small.1[place] = (slope, capacitance);
                    continue;
                }
                current += sim.charge(self.charges[place], charge);
                slope += sim.ag[0] * capacitance;
            }
            let ends = [GATE, [source, drain][place]];
            self.block.flow(ends, current, &[(ends, slope, voltage)]);
            gate_currents[place] = (current, slope);
        }
        if sim.phase == Phase::SmallSignal {
            return;
        }

        // The currents must be near what the last iteration expected.
        let [(into_source, by_gs), (into_drain, by_gd)] = gate_currents;
        let sign = if ds >= 0.0 { 1.0 } else { -1.0 };
        let currents = [into_source + into_drain, sign * current - into_drain];
        let channel_gs = if ds >= 0.0 { by_gate + by_drain } else { by_drain };
        let channel_gd = if ds >= 0.0 { -by_drain } else { -by_gate - by_drain };
        let slopes = [by_gs, by_gd, channel_gs, channel_gd - by_gd];
        let changes = [gs - sim.states[0][state + GS], gd - sim.states[0][state + GD]];
        for (at, current) in currents.into_iter().enumerate() {
            let old = |place: usize| sim.states[0][state + place];
            let expected = old(CURRENTS + at)
                + old(SLOPES + 2 * at) * changes[0]
                + old(SLOPES + 2 * at + 1) * changes[1];
            let size = expected.abs().max(current.abs());
            let allowed = sim.options.reltol * size + sim.options.abstol;
            if (expected - current).abs() > allowed {
                sim.unsettled = true;
            }
        }
        for (at, value) in [gs, gd].into_iter().chain(currents).chain(slopes).enumerate() {
            *sim.now(state + at) = value;
        }
        if drain != DRAIN {
            self.block.conduct(DRAIN, drain, self.series[0]);
        }
        if source != SOURCE {
            self.block.conduct(SOURCE, source, self.series[1]);
        }
        self.block.load(sim);
    }

    fn load_small(&self, sim: &Sim, small: &mut SmallSignal) {
        self.flows(sim, |path, control, conductance, capacitance| {
            self.block.small(small, path, control, conductance, capacitance);
        });
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        if terminal > SOURCE { 0.0 } else { self.block.current(sim, terminal) }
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

impl JunctionFet {
    /// The currents for small signals.
    fn flows(&self, sim: &Sim, mut add: impl FnMut([usize; 2], [usize; 2], f64, f64)) {
        let (drain, source) = (self.drain, self.source);
        let ds = sim.states[0][self.state + GS] - sim.states[0][self.state + GD];
        let path = if ds >= 0.0 { [drain, source] } else { [source, drain] };
        let ([by_gate, by_drain], junctions) = self.small;
        add(path, [GATE, path[1]], by_gate, 0.0);
        add(path, path, by_drain, 0.0);
        for (node, (conductance, capacitance)) in [source, drain].into_iter().zip(junctions) {
            add([GATE, node], [GATE, node], conductance, capacitance);
        }
        let inner = [(DRAIN, drain), (SOURCE, source)];
        for ((outer, inner), conductance) in inner.into_iter().zip(self.series) {
            if inner != outer {
                add([outer, inner], [outer, inner], conductance, 0.0);
            }
        }
    }
}
