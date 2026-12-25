//! Bipolar transistors, by the model of Gummel and Poon.

use super::junction::{Block, Depletion, Warmth, conduction, critical_voltage, initial, reverse};
use super::{Device, Setup};
use crate::matrix::Complex;
use crate::state::{Goal, Phase, Sim, SmallSignal, State};
use ecad_spice::{Element, Settings};

const COLLECTOR: usize = 0;
const BASE: usize = 1;
const EMITTER: usize = 2;
const SUBSTRATE: usize = 3;

/// Room among the states: first the voltages, then the current for the excess phase, then charges.
const BE: usize = 0;
const BC: usize = 1;
/// From the base to the collector behind its outer resistance.
const BX: usize = 2;
const SUB: usize = 3;
const DELAYED: usize = 4;
const CHARGE_BE: usize = 5;
const CHARGE_BC: usize = 7;
const CHARGE_SUB: usize = 9;
const CHARGE_EPI: usize = 11;
const CHARGE_OUTER: usize = 13;

pub struct Bipolar {
    block: Block,
    law: Law,
    /// Inner nodes. Without a resistance in between they are the outer ones.
    outer_collector: usize,
    collector: usize,
    base: usize,
    emitter: usize,
    /// The node that the junction to the substrate is at.
    body: usize,
    /// -1 if the junction to the substrate is the other way round than the others.
    body_sign: f64,
    state: State,
    off: bool,
    start: [Option<f64>; 2],
    small: Small,
}

/// Values for small signals.
#[derive(Default)]
struct Small {
    base: f64,
    pi: f64,
    mu: f64,
    gm: f64,
    out: f64,
    /// Capacitances.
    be: f64,
    bc: f64,
    sub: f64,
    outer: f64,
    /// How the charge between base and emitter depends on the voltage to the collector.
    cross: f64,
    epi: [f64; 3],
    epi_capacitance: f64,
}

struct Law {
    vt: f64,
    /// Emission coefficients times the thermal voltage: forward, reverse, leaks, substrate.
    vt_forward: f64,
    vt_reverse: f64,
    vt_leak_be: f64,
    vt_leak_bc: f64,
    vt_sub: f64,
    saturation_be: f64,
    saturation_bc: f64,
    leak_be: f64,
    leak_bc: f64,
    saturation_sub: Option<f64>,
    beta_forward: f64,
    beta_reverse: f64,
    /// One over the Early voltages and the knee currents.
    early_forward: f64,
    early_reverse: f64,
    knee_forward: f64,
    knee_reverse: f64,
    knee_exponent: Option<f64>,
    collector_conductance: f64,
    emitter_conductance: f64,
    base_resistance: f64,
    least_base_resistance: f64,
    half_resistance_current: f64,
    transit_forward: f64,
    transit_reverse: f64,
    transit_bias: f64,
    transit_voltage: f64,
    transit_current: f64,
    /// The time by which the current is late.
    excess: f64,
    layer_be: Depletion,
    layer_bc: Depletion,
    /// The part of the base-collector capacitance that is at the outer base.
    layer_outer: Depletion,
    layer_sub: Depletion,
    critical: f64,
    critical_sub: f64,
    epi: Option<Epi>,
}

/// The lightly doped part of the collector, by the model of Kull.
struct Epi {
    resistance: f64,
    voltage: f64,
    doping: f64,
    charge: f64,
}

impl Bipolar {
    pub fn new(setup: &mut Setup, element: &Element) -> Result<Bipolar, String> {
        let model = setup.model(element);
        let level = model.or("level", 1.0);
        if !matches!(level, 1.0 | 2.0 | 6.0) {
            return Err(format!("models of level {level} are not supported yet"));
        }
        let settings = &element.settings;
        let is_pnp = element.model.is_some_and(|m| setup.circuit.models[m].kind.contains("pnp"));
        let is_lateral = match model.get("subs") {
            Some(1.0) => false,
            Some(-1.0) => true,
            _ => is_pnp,
        };
        let warmth = Warmth::new(setup.temperature_of(settings), setup.nominal_temperature(model));
        let law = Law::new(model, settings, warmth, is_pnp, is_lateral);

        let mut nodes = element.nodes.clone();
        nodes.truncate(4);
        nodes.resize(4, 0);
        let mut inner = |from: usize, resistance: f64, name: &str| {
            if resistance == 0.0 {
                return from;
            }
            nodes.push(setup.inner_node(element, name));
            nodes.len() - 1
        };
        let outer_collector = inner(COLLECTOR, model.or("rc", 0.0), "collcx");
        let epi = if law.epi.is_some() { 1.0 } else { 0.0 };
        let collector = inner(outer_collector, epi, "collector");
        let base = inner(BASE, model.or("rb", 0.0), "base");
        let emitter = inner(EMITTER, model.or("re", 0.0), "emitter");
        let body = if is_lateral { base } else { collector };
        let groups: [&[usize]; 6] = [
            &[collector, base, emitter],
            &[COLLECTOR, outer_collector],
            &[outer_collector, collector, base],
            &[BASE, base],
            &[EMITTER, emitter],
            &[SUBSTRATE, body],
        ];
        let mut block = Block::new(setup, nodes, &groups[..2]);
        block.sign = if is_pnp { -1.0 } else { 1.0 };
        block.count = settings.or("m", 1.0);
        block.link(setup, if law.epi.is_some() { &groups[2..] } else { &groups[3..] });
        if law.layer_outer.exists() {
            block.link(setup, &[&[BASE, collector]]);
        }
        let state = setup.states(5);
        for _ in 0..4 {
            setup.charge();
        }
        if law.epi.is_none() {
            // This charge is always zero.
            setup.charges.pop();
        }
        // The charge at the outer base does not limit the step in time, as in ngspice.
        setup.states(2);
        Ok(Bipolar {
            block,
            law,
            outer_collector,
            collector,
            base,
            emitter,
            body,
            body_sign: if is_lateral { -1.0 } else { 1.0 },
            state,
            off: settings.flag("off"),
            start: [initial(settings, 0, "icvbe"), initial(settings, 1, "icvce")],
            small: Small::default(),
        })
    }

    /// The voltages that the user gave for the start, from base to emitter and to collector.
    fn started(&self, sim: &Sim) -> [f64; 2] {
        let sign = self.block.sign;
        let be = self.start[0].map(|v| sign * v);
        let ce = self.start[1].map(|v| sign * v);
        let be = be.unwrap_or_else(|| self.block.voltage(sim, BASE, EMITTER));
        [be, be - ce.unwrap_or_else(|| self.block.voltage(sim, COLLECTOR, EMITTER))]
    }

    /// The voltages of the junctions, limited, and the one from the outer base to the collector.
    fn voltages(&mut self, sim: &mut Sim) -> [f64; 5] {
        let (state, law) = (self.state, &self.law);
        let from_outer = |sim: &Sim| self.block.voltage(sim, BASE, self.collector);
        let from_body = |sim: &Sim| self.body_sign * self.block.voltage(sim, SUBSTRATE, self.body);
        let all = |values: &[f64]| [values[state + BE], values[state + BC], values[state + BX]];
        match sim.phase {
            Phase::SmallSignal => {
                let [be, bc, bx] = all(&sim.states[0]);
                [be, bc, bx, from_body(sim), from_outer(sim)]
            }
            Phase::First => {
                sim.unsettled = true;
                let [be, bc, bx] = all(&sim.states[1]);
                if sim.use_initial {
                    return [be, bc, bx, 0.0, self.started(sim)[1]];
                }
                [be, bc, bx, from_body(sim), from_outer(sim)]
            }
            Phase::Junction => {
                sim.unsettled = true;
                if sim.use_initial && sim.goal == Goal::Start {
                    let [be, bc] = self.started(sim);
                    return [be, bc, bc, 0.0, bc];
                }
                [if self.off { 0.0 } else { law.critical }, 0.0, 0.0, 0.0, 0.0]
            }
            Phase::Fix if self.off => [0.0; 5],
            phase => {
                let [be, bc, bx] = if phase == Phase::Predict {
                    let new = [BE, BC, BX].map(|at| sim.predicted(state + at));
                    for at in [BE, BC, BX, SUB] {
                        *sim.now(state + at) = sim.last(state + at);
                    }
                    new
                } else {
                    [self.emitter, self.collector, self.outer_collector]
                        .map(|node| self.block.voltage(sim, self.base, node))
                };
                let (sub, outer) = (from_body(sim), from_outer(sim));
                let old = |sim: &Sim, at: usize| sim.states[0][state + at];
                let (vt, critical) = (law.vt, law.critical);
                let be = sim.limit_junction(be, old(sim, BE), vt, critical);
                let bc = sim.limit_junction(bc, old(sim, BC), vt, critical);
                let sub = sim.limit_junction(sub, old(sim, SUB), vt, law.critical_sub);
                [be, bc, bx, sub, outer]
            }
        }
    }

    /// The currents for small signals.
    fn flows(&self, omega: f64, mut add: impl FnMut([usize; 2], [usize; 2], f64, f64)) {
        let Bipolar { outer_collector, collector, emitter, body, law, small: s, .. } = self;
        let (b, outer_collector) = (self.base, *outer_collector);
        let (to_emitter, to_collector) = ([b, *emitter], [b, *collector]);
        // The delay turns the phase.
        let (mut gm, mut late) = (s.gm, 0.0);
        if law.excess != 0.0 {
            let whole = s.gm + s.out;
            let turn = law.excess * omega;
            gm = whole * turn.cos() - s.out;
            late = if omega == 0.0 { 0.0 } else { -whole * turn.sin() / omega };
        }
        add(to_emitter, to_emitter, s.pi, s.be);
        add(to_emitter, to_collector, s.mu, s.bc + s.cross);
        let path = [*collector, *emitter];
        add(path, to_emitter, gm + s.out, late);
        add(path, to_collector, -(s.out + s.mu), -s.bc);
        if b != BASE {
            add([BASE, b], [BASE, b], s.base, 0.0);
        }
        if outer_collector != COLLECTOR {
            let path = [COLLECTOR, outer_collector];
            add(path, path, law.collector_conductance, 0.0);
        }
        if *emitter != EMITTER {
            let path = [EMITTER, *emitter];
            add(path, path, law.emitter_conductance, 0.0);
        }
        if *collector != outer_collector {
            let (path, outer) = ([outer_collector, *collector], [b, outer_collector]);
            add(path, path, s.epi[0], 0.0);
            add(path, to_collector, s.epi[1], 0.0);
            add(path, outer, s.epi[2], 0.0);
            add(outer, outer, 0.0, s.epi_capacitance);
        }
        if law.layer_outer.exists() {
            let path = [BASE, *collector];
            add(path, path, 0.0, s.outer);
        }
        let path = [SUBSTRATE, *body];
        add(path, path, 0.0, s.sub);
    }
}

impl Law {
    fn new(
        model: &Settings,
        settings: &Settings,
        warmth: Warmth,
        is_pnp: bool,
        is_lateral: bool,
    ) -> Law {
        let any = |names: &[&str], default: f64| model.any(names).unwrap_or(default);
        // Coefficients have the name of the value they are for, with `t` before and 1 or 2 after.
        let warm = |name: &str| {
            let first = match name {
                "rb" | "rc" | "re" => any(&[&format!("t{name}1"), &format!("t{name}")], 0.0),
                _ => model.or(&format!("t{name}1"), 0.0),
            };
            warmth.factor(first, model.or(&format!("t{name}2"), 0.0))
        };
        let inverse = |value: Option<f64>, name: &str| match value {
            Some(value) if value != 0.0 => 1.0 / (value * warm(name)),
            _ => 0.0,
        };
        let Warmth { vt, rise, temperature, nominal, .. } = warmth;
        let area = settings.or("area", 1.0);
        let (area_base, area_collector) = (settings.or("areab", area), settings.or("areac", area));
        // Which area a junction to the collector has depends on how the transistor is built.
        let (area_bc, area_sub) =
            if is_lateral { (area_collector, area_base) } else { (area_base, area_collector) };

        let (nf, nr) = (model.or("nf", 1.0), model.or("nr", 1.0));
        let is = model.or("is", 1e-16);
        let split = model.get("ibe").zip(model.get("ibc"));
        let level = model.or("tlev", 0.0);
        let log = warmth.saturation(model.or("eg", 1.11), model.or("xti", 3.0), 1.0);
        let power = |value: f64, name: &str| value.powf(warm(name));
        let saturation;
        let (mut saturation_be, mut saturation_bc);
        let mut saturation_sub = model.get("iss");
        if level == 3.0 {
            saturation = area * power(is, "is");
            (saturation_be, saturation_bc) = (saturation, saturation);
            if let Some((be, bc)) = split {
                (saturation_be, saturation_bc) = (area * power(be, "is"), power(bc, "is"));
            }
            saturation_sub = saturation_sub.map(|iss| power(iss, "iss"));
        } else {
            saturation = area * is * log.exp();
            (saturation_be, saturation_bc) = (saturation, saturation);
            let mut factor = log.exp();
            if let Some((be, bc)) = split {
                factor = (log / nr).exp();
                (saturation_be, saturation_bc) = (area * be * (log / nf).exp(), bc * factor);
            }
            saturation_sub = saturation_sub.map(|iss| iss * factor);
        }
        saturation_bc *= area_bc;
        let saturation_sub =
            saturation_sub.map(|iss| iss * if split.is_some() { area_sub } else { area });

        let growth = model.or("xtb", 0.0);
        let beta_factor = match level {
            0.0 => (growth * (temperature / nominal).ln()).exp(),
            1.0 => 1.0 + growth * rise,
            _ => 1.0,
        };
        let beta = |name: &str, default: f64| {
            let is_given = model.has(&format!("t{name}1")) || model.has(&format!("t{name}2"));
            model.or(name, default) * if is_given { warm(name) } else { beta_factor }
        };
        let (ne, nc) = (model.or("ne", 1.5), model.or("nc", 2.0));
        let leak = |names: &[&str], emission: f64, name: &str| {
            let given = any(names, 0.0);
            let given = if given > 1e-4 { is * given } else { given };
            if level == 3.0 {
                power(given, name)
            } else {
                given * (log / emission).exp() / beta_factor
            }
        };

        let fraction = model.or("fc", 0.5).min(0.9999);
        let layer = |capacitance: f64, potential: f64, grading: f64, rates: [f64; 2], fraction| {
            let (potential, factor) = if model.or("tlevc", 0.0) == 1.0 {
                (potential - rates[0] * rise, 1.0 + rates[1] * rise)
            } else {
                warmth.junction(potential, grading)
            };
            move |part: f64| {
                Depletion::new(part * capacitance * factor, potential, grading, fraction)
            }
        };
        let grading = |names: &[&str], default: f64, name: &str| {
            (any(names, default) * warm(name)).min(0.999)
        };
        let layer_be = layer(
            model.or("cje", 0.0) * area,
            any(&["vje", "pe"], 0.75),
            grading(&["mje", "me"], 0.33, "mje"),
            [model.or("tvje", 0.0), model.or("cte", 0.0)],
            fraction,
        );
        let layer_bc = layer(
            model.or("cjc", 0.0) * area_bc,
            any(&["vjc", "pc"], 0.75),
            grading(&["mjc", "mc"], 0.33, "mjc"),
            [model.or("tvjc", 0.0), model.or("ctc", 0.0)],
            fraction,
        );
        let layer_sub = layer(
            any(&["cjs", "csub", "ccs"], 0.0) * area_sub,
            any(&["vjs", "ps"], 0.75),
            grading(&["mjs", "ms"], 0.0, "mjs"),
            [model.or("tvjs", 0.0), model.or("cts", 0.0)],
            0.0,
        );
        let inner_part = model.or("xcjc", 1.0);

        let epi = model.get("rco").map(|resistance| {
            let (mut resistance, mut voltage) = (resistance.max(0.01), model.or("vo", 10.0));
            let mut doping = model.or("gamma", 1e-11);
            if model.or("quasimod", 0.0) == 1.0 {
                let ratio = temperature / nominal;
                let exponents = if is_pnp { (2.2, 0.52) } else { (2.42, 0.87) };
                resistance *= ratio.powf(model.or("cn", exponents.0));
                voltage *= ratio.powf(model.or("d", exponents.1));
                doping *= ratio.powf(model.or("xti", 3.0))
                    * (-model.or("vg", 1.206) * (1.0 - ratio) / vt).exp();
            }
            Epi { resistance, voltage, doping, charge: model.or("qco", 0.0) }
        });
        let rb = model.or("rb", 0.0);
        let tf = model.or("tf", 0.0);
        Law {
            vt,
            vt_forward: vt * nf * warm("nf"),
            vt_reverse: vt * nr * warm("nr"),
            vt_leak_be: vt * ne * warm("ne"),
            vt_leak_bc: vt * nc * warm("nc"),
            vt_sub: vt * model.or("ns", 1.0) * warm("ns"),
            saturation_be,
            saturation_bc,
            leak_be: area * leak(&["ise", "c2"], ne, "ise"),
            leak_bc: area_bc * leak(&["isc", "c4"], nc, "isc"),
            saturation_sub,
            beta_forward: beta("bf", 100.0),
            beta_reverse: beta("br", 1.0),
            early_forward: inverse(model.any(&["vaf", "va"]), "vaf"),
            early_reverse: inverse(model.any(&["var", "vb"]), "var"),
            knee_forward: inverse(model.any(&["ikf", "ik"]), "ikf") / area,
            knee_reverse: inverse(model.get("ikr"), "ikr") / area,
            knee_exponent: model.any(&["nkf", "nk"]).map(|n| n.min(1.0)),
            collector_conductance: inverse(model.get("rc"), "rc") * area,
            emitter_conductance: inverse(model.get("re"), "re") * area,
            base_resistance: rb * warm("rb") / area,
            least_base_resistance: model.or("rbm", rb) * warm("rm") / area,
            half_resistance_current: model.or("irb", 0.0) * warm("irb") * area,
            transit_forward: tf * warm("tf"),
            transit_reverse: model.or("tr", 0.0) * warm("tr"),
            transit_bias: model.or("xtf", 0.0),
            transit_voltage: model
                .get("vtf")
                .filter(|&v| v != 0.0)
                .map_or(0.0, |v| 1.0 / (v * 1.44)),
            transit_current: model.or("itf", 0.0) * warm("itf") * area,
            excess: model.or("ptf", 0.0).to_radians() * tf,
            layer_be: layer_be(1.0),
            layer_bc: layer_bc(inner_part),
            layer_outer: layer_bc(1.0 - inner_part),
            layer_sub: layer_sub(1.0),
            critical: critical_voltage(vt, saturation),
            critical_sub: saturation_sub.map_or(50.0, |iss| critical_voltage(vt, iss)),
            epi,
        }
    }

    /// The current from the base or the collector to the substrate.
    fn substrate(&self, voltage: f64, gmin: f64) -> (f64, f64) {
        let (current, slope) = match self.saturation_sub {
            None => (0.0, 0.0),
            Some(iss) if voltage <= -3.0 * self.vt_sub => reverse(voltage, self.vt_sub, iss),
            Some(iss) => {
                let grown = (voltage / self.vt_sub).min(709.0).exp();
                (iss * (grown - 1.0), iss * grown / self.vt_sub)
            }
        };
        (current + gmin * voltage, slope + gmin)
    }
}

impl Epi {
    /// The current through it with its slopes by the voltages across it, at the inner and at the
    /// outer end; then the charges at both ends with their slopes.
    fn at(&self, across: f64, inner: f64, outer: f64, vt: f64, gmin: f64) -> ([f64; 4], [f64; 4]) {
        let Epi { resistance, voltage, doping, charge } = *self;
        let end = |v: f64| {
            let grown = doping * (v / vt).exp();
            let root = (1.0 + grown).sqrt();
            (root, grown / (2.0 * vt * root))
        };
        let ((ki, ki_slope), (kx, kx_slope)) = (end(inner), end(outer));
        // Unlike in ngspice, the charges do not jump to zero when the current turns round. That
        // would be a huge current for a moment.
        let charges =
            [charge * (ki - 1.0), charge * ki_slope, charge * (kx - 1.0), charge * kx_slope];
        if across <= 0.0 {
            let slope = 1.0 / resistance + gmin;
            return ([slope * across, slope, 0.0, 0.0], charges);
        }
        let ratio = (1.0 + ki) / (1.0 + kx);
        let ratio_inner = ki_slope / (1.0 + kx);
        let ratio_outer = -(1.0 + ki) * kx_slope / ((kx + 1.0) * (kx + 1.0));
        let drop = vt * (ki - kx - ratio.ln());
        let drop_inner = vt * (ki_slope - ratio_inner / ratio);
        let drop_outer = vt * (-kx_slope - ratio_outer / ratio);
        let ohmic = (across + drop) / resistance;
        let limit = 1.0 + across / voltage;
        (
            [
                ohmic / limit + gmin * across,
                1.0 / resistance / limit - ohmic / voltage / (limit * limit) + gmin,
                drop_inner / resistance / limit,
                drop_outer / resistance / limit,
            ],
            charges,
        )
    }
}

impl Device for Bipolar {
    fn load(&mut self, sim: &mut Sim) {
        let [be, bc, bx, sub, outer] = self.voltages(sim);
        let (state, law) = (self.state, &self.law);
        let gmin = sim.gmin;
        let (mut ibe, mut gbe) = conduction(be, law.vt_forward, law.saturation_be);
        let (ibc, gbc) = conduction(bc, law.vt_reverse, law.saturation_bc);
        let leak = |saturation: f64, voltage: f64, vt: f64| {
            let (current, slope) = match saturation {
                0.0 => (0.0, 0.0),
                _ => conduction(voltage, vt, saturation),
            };
            (current + gmin * voltage, slope + gmin)
        };
        let (leak_be, leak_be_slope) = leak(law.leak_be, be, law.vt_leak_be);
        let (leak_bc, leak_bc_slope) = leak(law.leak_bc, bc, law.vt_leak_bc);
        let (mut isub, mut gsub) = law.substrate(sub, gmin);

        // The charge in the base, from the Early effect and high currents.
        let q1 = 1.0 / (1.0 - law.early_forward * bc - law.early_reverse * be);
        let (mut qb, mut qb_be, mut qb_bc) =
            (q1, q1 * q1 * law.early_reverse, q1 * q1 * law.early_forward);
        if law.knee_forward != 0.0 || law.knee_reverse != 0.0 {
            let q2 = law.knee_forward * ibe + law.knee_reverse * ibc;
            let square = (1.0 + 4.0 * q2).max(0.0);
            let (root, slope) = match law.knee_exponent {
                _ if square == 0.0 => (1.0, 1.0),
                None => (square.sqrt(), 1.0 / square.sqrt()),
                Some(n) => (square.powf(n), 2.0 * square.powf(n) * n / square),
            };
            qb = q1 * (1.0 + root) / 2.0;
            qb_be = q1 * (qb * law.early_reverse + law.knee_forward * gbe * slope);
            qb_bc = q1 * (qb * law.early_forward + law.knee_reverse * gbc * slope);
        }

        // The forward current comes late.
        let (mut late, mut forward, mut forward_slope) = (0.0, ibe, gbe);
        if law.excess != 0.0 && sim.goal == Goal::Transient {
            let step = sim.delta / law.excess;
            let (second, first) = (3.0 * step * step, 3.0 * step);
            let whole = 1.0 + second + first;
            if sim.phase == Phase::First {
                sim.states[1][state + DELAYED] = ibe / qb;
                sim.states[2][state + DELAYED] = ibe / qb;
            }
            let ratio = sim.delta / sim.deltas[1];
            late = (sim.states[1][state + DELAYED] * (1.0 + ratio + first)
                - sim.states[2][state + DELAYED] * ratio)
                / whole;
            forward = ibe * second / whole;
            forward_slope = gbe * second / whole;
            *sim.now(state + DELAYED) = late + forward / qb;
        }

        let mut ic = late + (forward - ibc) / qb - ibc / law.beta_reverse - leak_bc;
        let mut ib = ibe / law.beta_forward + leak_be + ibc / law.beta_reverse + leak_bc;
        let span = law.base_resistance - law.least_base_resistance;
        let mut base = law.least_base_resistance + span / qb;
        if law.half_resistance_current != 0.0 {
            let part = (ib / law.half_resistance_current).max(1e-9);
            let z = (-1.0 + (1.0 + 14.59025 * part).sqrt()) / 2.4317 / part.sqrt();
            let tan = z.tan();
            base = law.least_base_resistance + 3.0 * span * (tan - z) / z / tan / tan;
        }
        if base != 0.0 {
            base = 1.0 / base;
        }
        let mut pi = gbe / law.beta_forward + leak_be_slope;
        let mut mu = gbc / law.beta_reverse + leak_bc_slope;
        let out = (gbc + (forward - ibc) * qb_bc / qb) / qb;
        let gm = (forward_slope - (forward - ibc) * qb_be / qb) / qb - out;

        let across = bc - bx;
        let epi = law.epi.as_ref().map(|epi| epi.at(across, bc, bx, law.vt, gmin));
        let (epi_flow, epi_charge) = epi.unwrap_or_default();

        let mut cross = 0.0;
        let mut epi_rate = (0.0, 0.0);
        let mut outer_rate = (0.0, 0.0);
        if sim.needs_charges() {
            if law.transit_forward != 0.0 && be > 0.0 {
                let (mut longer, mut slope, mut by_bc) = (0.0, 0.0, 0.0);
                if law.transit_bias != 0.0 {
                    longer = law.transit_bias * (bc * law.transit_voltage).exp();
                    slope = longer;
                    if law.transit_current != 0.0 {
                        let part = ibe / (ibe + law.transit_current);
                        longer *= part * part;
                        slope = longer * (3.0 - part - part);
                    }
                    by_bc = ibe * longer * law.transit_voltage;
                }
                ibe = ibe * (1.0 + longer) / qb;
                gbe = (gbe * (1.0 + slope) - ibe * qb_be) / qb;
                cross = law.transit_forward * (by_bc - ibe * qb_bc) / qb;
            }
            let with_transit = |(charge, slope): (f64, f64), time: f64, i: f64, g: f64| {
                (time * i + charge, time * g + slope)
            };
            let (q_be, c_be) = with_transit(law.layer_be.at(be), law.transit_forward, ibe, gbe);
            let (q_bc, c_bc) = with_transit(law.layer_bc.at(bc), law.transit_reverse, ibc, gbc);
            let (q_bc, c_bc) = (q_bc + epi_charge[0], c_bc + epi_charge[1]);
            let (q_outer, c_outer) = law.layer_outer.at(outer);
            let (q_sub, c_sub) = law.layer_sub.at(sub);
            if sim.phase == Phase::SmallSignal {
                self.small = Small {
                    base,
                    pi,
                    mu,
                    gm,
                    out,
                    be: c_be,
                    bc: c_bc,
                    sub: c_sub,
                    outer: c_outer,
                    cross,
                    epi: [epi_flow[1], epi_flow[2], epi_flow[3]],
                    epi_capacitance: epi_charge[3],
                };
                return;
            }
            let rate = sim.ag[0];
            let i_be = sim.charge(state + CHARGE_BE, q_be);
            let i_bc = sim.charge(state + CHARGE_BC, q_bc);
            cross *= rate;
            pi += rate * c_be;
            mu += rate * c_bc;
            ib += i_be + i_bc;
            ic -= i_bc;
            isub += sim.charge(state + CHARGE_SUB, q_sub);
            gsub += rate * c_sub;
            if law.epi.is_some() {
                let current = sim.charge(state + CHARGE_EPI, epi_charge[2]);
                epi_rate = (current, rate * epi_charge[3]);
            }
            if law.layer_outer.exists() {
                outer_rate = (sim.charge(state + CHARGE_OUTER, q_outer), rate * c_outer);
            }
        }
        for (at, voltage) in [(BE, be), (BC, bc), (BX, bx), (SUB, sub)] {
            *sim.now(state + at) = voltage;
        }

        let Bipolar { outer_collector, collector, emitter, body, .. } = *self;
        let (b, block) = (self.base, &mut self.block);
        let (to_emitter, to_collector) = ([b, emitter], [b, collector]);
        block.clear();
        block.flow(to_emitter, ib, &[(to_emitter, pi, be), (to_collector, mu + cross, bc)]);
        block.flow(
            [collector, emitter],
            ic,
            &[(to_emitter, gm + out, be), (to_collector, -(out + mu), bc)],
        );
        if b != BASE {
            block.conduct(BASE, b, base);
        }
        if outer_collector != COLLECTOR {
            block.conduct(COLLECTOR, outer_collector, law.collector_conductance);
        }
        if emitter != EMITTER {
            block.conduct(EMITTER, emitter, law.emitter_conductance);
        }
        if collector != outer_collector {
            let (path, outer) = ([outer_collector, collector], [b, outer_collector]);
            let [current, by_path, by_inner, by_outer] = epi_flow;
            let slopes =
                [(path, by_path, across), (to_collector, by_inner, bc), (outer, by_outer, bx)];
            block.flow(path, current, &slopes);
            block.flow(outer, epi_rate.0, &[(outer, epi_rate.1, bx)]);
        }
        if outer_rate.1 != 0.0 {
            let path = [BASE, collector];
            block.flow(path, outer_rate.0, &[(path, outer_rate.1, outer)]);
        }
        let path = [SUBSTRATE, body];
        let sign = self.body_sign;
        block.flow(path, sign * isub, &[(path, gsub, sign * sub)]);
        block.load(sim);
    }

    fn load_small(&self, _: &Sim, small: &mut SmallSignal) {
        self.flows(small.omega, |path, control, conductance, capacitance| {
            self.block.small(small, path, control, conductance, capacitance);
        });
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        if terminal > 3 { 0.0 } else { self.block.current(sim, terminal) }
    }

    fn small_current(
        &self,
        _: &Sim,
        small: &SmallSignal,
        x: &[Complex],
        terminal: usize,
    ) -> Complex {
        let mut current = Complex::default();
        self.flows(small.omega, |path, control, conductance, capacitance| {
            let admittance = Complex::new(conductance, small.omega * capacitance);
            current += self.block.small_part(x, terminal, path, control, admittance);
        });
        current
    }
}
