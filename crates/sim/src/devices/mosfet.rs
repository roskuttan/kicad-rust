//! Small MOSFETs: a channel, two junctions to the body, and a gate with capacitances after Meyer.

use super::channel::{Channel, Flow};
use super::junction::{
    Block, Depletion, Warmth, conduction, critical_voltage, initial, limit_drain, limit_gate,
};
use super::{Device, Setup};
use crate::matrix::Complex;
use crate::state::{Goal, Phase, Sim, SmallSignal, State};
use ecad_spice::Element;

const DRAIN: usize = 0;
const GATE: usize = 1;
const SOURCE: usize = 2;
const BODY: usize = 3;

/// Room among the states: voltages from the source, half of the gate's capacitances, then charges
/// with their currents.
const GS: usize = 0;
const DS: usize = 1;
const BS: usize = 2;
const HALF: usize = 3;
const CHARGE_BODY: usize = 6;

/// A junction between the body and the drain or the source.
struct Side {
    saturation: f64,
    critical: f64,
    bottom: Depletion,
    wall: Depletion,
}

pub struct Mosfet {
    block: Block,
    /// Nodes behind the resistances.
    drain: usize,
    source: usize,
    channel: Channel,
    vt: f64,
    /// At the source, then at the drain.
    sides: [Side; 2],
    /// Conductances of drain and source.
    series: [f64; 2],
    /// Capacitances from the gate to source, drain and body that never change.
    overlap: [f64; 3],
    oxide: f64,
    /// The threshold at the last voltages.
    threshold: f64,
    state: State,
    /// Charges of the gate to source, drain and body.
    charges: [State; 3],
    off: bool,
    /// Voltages of drain, gate and body for the start.
    start: [Option<f64>; 3],
    small: Small,
}

/// Conductances and capacitances for small signals.
#[derive(Default)]
struct Small {
    /// By gate, drain and body.
    channel: [f64; 3],
    /// At the source, then at the drain.
    junctions: [(f64, f64); 2],
    gate: [f64; 3],
}

impl Mosfet {
    pub fn new(setup: &mut Setup, element: &Element, level: i64) -> Result<Mosfet, String> {
        let (model, settings) = (setup.model(element), &element.settings);
        let kind = element.model.map_or("", |m| setup.circuit.models[m].kind.as_str());
        let sign = if kind == "pmos" { -1.0 } else { 1.0 };
        let warmth = Warmth::new(setup.temperature_of(settings), setup.nominal_temperature(model));
        let options = setup.options;
        let sizes =
            [settings.or("l", options.mos_length), settings.or("w", options.mos_width)];

        let potential = model.or("pb", 0.8);
        let bulk = warmth.potential(potential);
        let channel = Channel::new(level, sign, model, sizes, warmth, bulk)?;

        let fraction = model.or("fc", 0.5);
        let layer = |capacitance: f64, grading: f64| {
            let (potential, factor) = warmth.junction(potential, grading);
            Depletion::new(capacitance * factor, potential, grading, fraction)
        };
        let grown = warmth.silicon();
        let density = model.or("js", 0.0) * grown;
        let count = settings.or("m", 1.0);
        let areas = [
            settings.or("as", options.mos_source_area),
            settings.or("ad", options.mos_drain_area),
        ];
        let is_by_area = density != 0.0 && areas.iter().all(|&area| area != 0.0);
        let side = |place: usize, whole: &str, edge: &str| {
            let area = areas[place];
            let saturation = match is_by_area {
                true => density * area,
                false => model.or("is", 1e-14) * grown,
            };
            let bottom = model.get(whole).unwrap_or(model.or("cj", 0.0) * area);
            let wall = model.or("cjsw", 0.0) * settings.or(edge, 0.0);
            let default_wall = if level == 1 { 0.5 } else { 0.33 };
            Side {
                saturation,
                critical: critical_voltage(warmth.vt, count * saturation),
                bottom: layer(bottom, model.or("mj", 0.5)),
                wall: layer(wall, model.or("mjsw", default_wall)),
            }
        };
        let sides = [side(0, "cbs", "ps"), side(1, "cbd", "pd")];

        let series = |own: &str, squares: &str| {
            let sheet = || model.or("rsh", 0.0) * settings.or(squares, 1.0);
            let resistance = model.get(own).unwrap_or_else(sheet);
            if resistance > 0.0 { 1.0 / resistance } else { 0.0 }
        };
        let series = [series("rd", "nrd"), series("rs", "nrs")];
        let mut nodes = element.nodes.clone();
        // With three nodes, the body is at the source.
        nodes.resize(4, element.nodes[2]);
        let mut inner = |outer: usize, name: &str| {
            if series[outer / 2] == 0.0 {
                return outer;
            }
            nodes.push(setup.inner_node(element, name));
            nodes.len() - 1
        };
        let (drain, source) = (inner(DRAIN, "drain"), inner(SOURCE, "source"));
        let groups: [&[usize]; 3] =
            [&[drain, GATE, source, BODY], &[DRAIN, drain], &[SOURCE, source]];
        let mut block = Block::new(setup, nodes, &groups);
        block.sign = sign;
        block.count = count;

        let state = setup.states(CHARGE_BODY + 4);
        Ok(Mosfet {
            block,
            drain,
            source,
            vt: warmth.vt,
            sides,
            series,
            overlap: [
                model.or("cgso", 0.0) * channel.width,
                model.or("cgdo", 0.0) * channel.width,
                model.or("cgbo", 0.0) * channel.length,
            ],
            oxide: channel.oxide * channel.length * channel.width,
            channel,
            threshold: 0.0,
            state,
            charges: [setup.charge(), setup.charge(), setup.charge()],
            off: settings.flag("off"),
            start: [
                initial(settings, 0, "icvds"),
                initial(settings, 1, "icvgs"),
                initial(settings, 2, "icvbs"),
            ],
            small: Small::default(),
        })
    }

    /// The voltages of gate, drain and body from the source.
    fn voltages(&self, sim: &mut Sim) -> [f64; 3] {
        let state = self.state;
        let solved = |sim: &Sim| {
            [GATE, self.drain, BODY].map(|node| self.block.voltage(sim, node, self.source))
        };
        match sim.phase {
            Phase::SmallSignal => solved(sim),
            Phase::First => [GS, DS, BS].map(|at| sim.last(state + at)),
            Phase::Junction | Phase::Fix if self.off => [0.0; 3],
            Phase::Junction => {
                sim.unsettled = true;
                let is_initial = sim.use_initial && sim.goal == Goal::Start;
                let given = |place: usize, node: usize| match self.start[place] {
                    Some(voltage) => self.block.sign * voltage,
                    None if is_initial => self.block.voltage(sim, node, SOURCE),
                    None => 0.0,
                };
                let voltages = [given(1, GATE), given(0, DRAIN), given(2, BODY)];
                if voltages == [0.0; 3] && !is_initial {
                    return [self.channel.threshold, 0.0, -1.0];
                }
                voltages
            }
            phase => {
                let new = if phase == Phase::Predict {
                    let new = [GS, DS, BS].map(|at| sim.predicted(state + at));
                    for at in [GS, DS, BS] {
                        *sim.now(state + at) = sim.last(state + at);
                    }
                    new
                } else {
                    solved(sim)
                };
                self.limited(sim, new)
            }
        }
    }

    /// Keeps the change since the last iteration small.
    fn limited(&self, sim: &mut Sim, [gs, ds, bs]: [f64; 3]) -> [f64; 3] {
        let [old_gs, old_ds, old_bs] = [GS, DS, BS].map(|at| sim.states[0][self.state + at]);
        let bd = bs - ds;
        let [gs, ds] = limit(gs, ds, old_gs, old_ds, self.threshold);
        let [at_source, at_drain] = &self.sides;
        if ds >= 0.0 {
            [gs, ds, sim.limit_junction(bs, old_bs, self.vt, at_source.critical)]
        } else {
            let bd = sim.limit_junction(bd, old_bs - old_ds, self.vt, at_drain.critical);
            [gs, ds, bd + ds]
        }
    }

    /// The channel's current from drain to source, seen from where the voltage is lower.
    fn channel(&self, [gs, ds, bs]: [f64; 3]) -> (Flow, [usize; 2], [f64; 3]) {
        if ds >= 0.0 {
            (self.channel.at(gs, ds, bs), [self.drain, self.source], [gs, ds, bs])
        } else {
            let turned = [gs - ds, -ds, bs - ds];
            let flow = self.channel.at(turned[0], turned[1], turned[2]);
            (flow, [self.source, self.drain], turned)
        }
    }

    /// Half of the gate's capacitances to source, drain and body that change with the voltages.
    fn halves(&self, flow: &Flow, [gate, across, _]: [f64; 3], is_turned: bool) -> [f64; 3] {
        let [near, far, body] = meyer(
            gate - flow.threshold,
            across,
            flow.saturation,
            self.channel.potential,
            self.oxide,
        );
        if is_turned { [far, near, body] } else { [near, far, body] }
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

/// Half of the capacitances from the gate to source, drain and body after Meyer. `over` is the
/// gate's voltage above the threshold.
fn meyer(over: f64, across: f64, saturation: f64, potential: f64, oxide: f64) -> [f64; 3] {
    let saturation = saturation.max(0.025);
    if over <= -0.5 * potential {
        let body = if over <= -potential { 0.5 } else { -0.5 * over / potential };
        return [0.0, 0.0, body * oxide];
    }
    let (whole, body) = if over <= 0.0 {
        (oxide / 3.0 + over * oxide / (1.5 * potential), -0.5 * over / potential * oxide)
    } else {
        (oxide / 3.0, 0.0)
    };
    if across >= saturation {
        return [whole, 0.0, body];
    }
    let rest = saturation - across;
    let square = (saturation + rest) * (saturation + rest);
    [
        whole * (1.0 - rest * rest / square),
        whole * (1.0 - saturation * saturation / square),
        body,
    ]
}

impl Device for Mosfet {
    fn load(&mut self, sim: &mut Sim) {
        let voltages = self.voltages(sim);
        let [gs, ds, bs] = voltages;
        let (flow, path, seen) = self.channel(voltages);
        self.threshold = flow.threshold;
        let is_turned = ds < 0.0;
        let state = self.state;
        self.block.clear();
        let [gate_on, drain_on, body_on] = flow.current.by;
        let low = path[1];
        self.block.flow(
            path,
            flow.current.value,
            &[
                ([GATE, low], gate_on, seen[0]),
                (path, drain_on, seen[1]),
                ([BODY, low], body_on, seen[2]),
            ],
        );

        let ends = [(self.source, bs), (self.drain, bs - ds)];
        for (place, (node, voltage)) in ends.into_iter().enumerate() {
            let side = &self.sides[place];
            let (mut current, mut slope) = conduction(voltage, self.vt, side.saturation);
            current += sim.gmin * voltage;
            slope += sim.gmin;
            if sim.needs_charges() {
                let (bottom, wall) = (side.bottom.at(voltage), side.wall.at(voltage));
                let capacitance = bottom.1 + wall.1;
                if sim.phase == Phase::SmallSignal {
                    self.small.junctions[place] = (slope, capacitance);
                    continue;
                }
                current += sim.charge(state + CHARGE_BODY + 2 * place, bottom.0 + wall.0);
                slope += sim.ag[0] * capacitance;
            }
            self.block.flow([BODY, node], current, &[([BODY, node], slope, voltage)]);
        }

        let halves = self.halves(&flow, seen, is_turned);
        if sim.phase == Phase::SmallSignal {
            self.small.channel = flow.current.by;
            self.small.gate = std::array::from_fn(|at| 2.0 * halves[at] + self.overlap[at]);
            return;
        }
        let [last_gs, last_ds, last_bs] = [GS, DS, BS].map(|at| sim.last(state + at));
        let gate = [gs, gs - ds, gs - bs];
        let last = [last_gs, last_gs - last_ds, last_gs - last_bs];
        for (at, node) in [self.source, self.drain, BODY].into_iter().enumerate() {
            let before = match sim.goal {
                Goal::Transient => sim.last(state + HALF + at),
                _ => halves[at],
            };
            let capacitance = halves[at] + before + self.overlap[at];
            let (current, slope) =
                sim.grow(self.charges[at], gate[at], gate[at] - last[at], capacitance);
            self.block.flow([GATE, node], current, &[([GATE, node], slope, gate[at])]);
            *sim.now(state + HALF + at) = halves[at];
        }
        for (at, voltage) in [(GS, gs), (DS, ds), (BS, bs)] {
            *sim.now(state + at) = voltage;
        }
        if self.drain != DRAIN {
            self.block.conduct(DRAIN, self.drain, self.series[0]);
        }
        if self.source != SOURCE {
            self.block.conduct(SOURCE, self.source, self.series[1]);
        }
        self.block.load(sim);
    }

    fn load_small(&self, sim: &Sim, small: &mut SmallSignal) {
        self.flows(sim, |path, control, conductance, capacitance| {
            self.block.small(small, path, control, conductance, capacitance);
        });
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        if terminal > BODY { 0.0 } else { self.block.current(sim, terminal) }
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

impl Mosfet {
    /// The currents for small signals.
    fn flows(&self, sim: &Sim, mut add: impl FnMut([usize; 2], [usize; 2], f64, f64)) {
        let (drain, source) = (self.drain, self.source);
        let is_turned = self.block.voltage(sim, drain, source) < 0.0;
        let path = if is_turned { [source, drain] } else { [drain, source] };
        let [gate_on, drain_on, body_on] = self.small.channel;
        add(path, [GATE, path[1]], gate_on, 0.0);
        add(path, path, drain_on, 0.0);
        add(path, [BODY, path[1]], body_on, 0.0);
        for (node, (conductance, capacitance)) in [source, drain].into_iter().zip(self.small.junctions)
        {
            add([BODY, node], [BODY, node], conductance, capacitance);
        }
        for (node, capacitance) in [source, drain, BODY].into_iter().zip(self.small.gate) {
            add([GATE, node], [GATE, node], 0.0, capacitance);
        }
        for ((outer, inner), conductance) in [(DRAIN, drain), (SOURCE, source)].into_iter().zip(self.series) {
            if inner != outer {
                add([outer, inner], [outer, inner], conductance, 0.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::meyer;

    #[test]
    fn capacitances_have_no_steps() {
        for (across, saturation) in [(0.0, 0.5), (0.3, 0.5), (2.0, 0.5)] {
            let mut last = meyer(-2.0, across, saturation, 0.6, 1.0);
            for step in 0..3000 {
                let next = meyer(-2.0 + 0.001 * step as f64, across, saturation, 0.6, 1.0);
                assert!(next.iter().zip(last).all(|(a, b)| (a - b).abs() < 2e-3));
                last = next;
            }
        }
        // Far below the threshold the whole gate faces the body, saturated the source has two
        // thirds of it.
        assert_eq!(meyer(-2.0, 0.0, 0.0, 0.6, 1.0), [0.0, 0.0, 0.5]);
        assert_eq!(meyer(1.0, 3.0, 1.0, 0.6, 1.0), [1.0 / 3.0, 0.0, 0.0]);
    }
}
