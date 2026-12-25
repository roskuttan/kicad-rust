//! Diodes.

use super::junction::{Block, Depletion, Warmth, conduction, critical_voltage, initial, reverse};
use super::{Device, Setup};
use crate::matrix::Complex;
use crate::state::{Goal, Phase, Sim, SmallSignal, State};
use ecad_spice::{Element, Settings};

const ANODE: usize = 0;
const CATHODE: usize = 1;

/// Room among the states: the voltage, then the charge and its current.
const VOLTAGE: usize = 0;
const CHARGE: usize = 1;

pub struct Diode {
    block: Block,
    /// The anode behind the series resistance.
    inner: usize,
    series: f64,
    junction: Junction,
    start: Option<f64>,
}

/// A junction with what it remembers. Power transistors have one too.
pub struct Junction {
    law: Law,
    state: State,
    off: bool,
    /// For small signals.
    pub conductance: f64,
    pub capacitance: f64,
}

/// The current and the charge of a diode at a temperature.
pub struct Law {
    vt: f64,
    /// Emission coefficients: forward, side, breakdown, recombination, tunnelling.
    n: f64,
    side_n: Option<f64>,
    breakdown_n: f64,
    recombination_n: f64,
    tunnel_n: f64,
    saturation: f64,
    side_saturation: f64,
    recombination: Option<f64>,
    tunnel: f64,
    side_tunnel: f64,
    breakdown: Option<f64>,
    critical: f64,
    forward_knee: Option<f64>,
    reverse_knee: Option<f64>,
    transit: f64,
    area: Depletion,
    side: Depletion,
    potential: f64,
    grading: f64,
    /// Capacitance of metal and polysilicon.
    fixed: f64,
}

impl Diode {
    pub fn new(setup: &mut Setup, element: &Element) -> Diode {
        let model = setup.model(element);
        let settings = &element.settings;
        let temperature = setup.temperature_of(settings);
        let warmth = Warmth::new(temperature, setup.nominal_temperature(model));
        let (area, resistance) = (area(setup, element), model.or("rs", 0.0));
        let law = Law::new(model, settings, warmth, area, setup.options.reltol);
        let series = if resistance == 0.0 {
            0.0
        } else {
            let first = model.any(&["trs", "trs1"]).unwrap_or(0.0);
            area.0 / resistance / warmth.factor(first, model.or("trs2", 0.0))
        };
        let mut nodes = element.nodes[..2].to_vec();
        let inner = if series != 0.0 {
            nodes.push(setup.inner_node(element, "internal"));
            2
        } else {
            ANODE
        };
        let block = Block::new(setup, nodes, &[&[ANODE, inner], &[inner, CATHODE]]);
        Diode {
            block,
            inner,
            series,
            junction: Junction::new(setup, law, settings.flag("off")),
            start: initial(settings, 0, "ic"),
        }
    }

    /// The currents for small signals.
    fn flows(&self, _: f64, mut add: impl FnMut([usize; 2], [usize; 2], f64, f64)) {
        if self.series != 0.0 {
            let series = [ANODE, self.inner];
            add(series, series, self.series, 0.0);
        }
        let across = [self.inner, CATHODE];
        add(across, across, self.junction.conductance, self.junction.capacitance);
    }
}

/// The area and the length of the edge, for all parallel diodes together.
fn area(setup: &Setup, element: &Element) -> (f64, f64) {
    let (model, settings) = (setup.model(element), &element.settings);
    let count = settings.or("m", 1.0);
    let sized = settings.has("w") || settings.has("l");
    let given = |name: &str, default: f64| {
        settings.get(name).unwrap_or(if sized { default } else { model.or(name, default) })
    };
    if model.or("level", 1.0) == 3.0
        && let (Some(width), Some(length)) = (settings.get("w"), settings.get("l"))
    {
        return (width * length * count, 2.0 * (width + length) * count);
    }
    (given("area", 1.0) * count, given("pj", 0.0) * count)
}

impl Law {
    pub fn new(
        model: &Settings,
        settings: &Settings,
        warmth: Warmth,
        (area, edge): (f64, f64),
        reltol: f64,
    ) -> Law {
        let count = settings.or("m", 1.0);
        let any = |names: &[&str], default: f64| model.any(names).unwrap_or(default);
        let Warmth { vt, rise, temperature, .. } = warmth;
        let from_reference = temperature - super::junction::REFERENCE;
        let n = model.or("n", 1.0);
        let side_n = model.get("ns");
        let (gap, exponent) = (model.or("eg", 1.11), model.or("xti", 3.0));
        let grown = |emission: f64| warmth.saturation(gap, exponent, emission).exp();
        let saturation = any(&["is", "js"], 1e-14).max(1e-28) * area * grown(n);
        let side_saturation = model.or("jsw", 0.0) * edge * grown(side_n.unwrap_or(1.0));
        let recombination_n = model.or("nr", 2.0);
        let tunnel_n = model.or("ntun", 30.0);
        let tunnel_grown =
            warmth.saturation(model.or("keg", 1.0) * gap, model.or("xtitun", 3.0), tunnel_n).exp();

        let grading =
            any(&["m", "mj"], 0.5) * warmth.factor(model.or("tm1", 0.0), model.or("tm2", 0.0));
        let grading = grading.min(0.9);
        let side_grading = model.or("mjsw", 0.33);
        let layer =
            |capacitance: f64, potential: f64, grading: f64, fraction: f64, rates: [f64; 2]| {
                let (potential, factor) = if model.or("tlevc", 0.0) == 1.0 {
                    (potential - rates[0] * from_reference, 1.0 + rates[1] * from_reference)
                } else {
                    warmth.junction(potential, grading)
                };
                // The straight line begins at 1 V at the latest.
                let potential = potential.min(1.0 / fraction);
                (potential, Depletion::new(capacitance * factor, potential, grading, fraction))
            };
        let (potential, area_layer) = layer(
            any(&["cjo", "cj0", "cj"], 0.0) * area,
            any(&["vj", "pb"], 1.0),
            grading,
            model.or("fc", 0.5),
            [any(&["tpb", "tvj"], 0.0), any(&["cta", "ctc"], 0.0)],
        );
        let (_, side_layer) = layer(
            any(&["cjp", "cjsw"], 0.0) * edge,
            any(&["php", "vjsw"], 1.0),
            side_grading,
            model.or("fcs", 0.5),
            [model.or("tphp", 0.0), model.or("ctp", 0.0)],
        );

        let breakdown_n = model.or("nbv", n);
        let breakdown = model.get("bv").map(|voltage| {
            let rate = model.or("tcv", 0.0) * rise;
            let voltage =
                if model.or("tlev", 0.0) == 0.0 { voltage - rate } else { voltage * (1.0 - rate) };
            let level = model.or("level", 1.0);
            let current = any(&["ibv", "ib"], 1e-3) * if level == 3.0 { area } else { count };
            matched_breakdown(voltage, current, saturation, breakdown_n * vt, vt, reltol)
        });

        let mut fixed = 0.0;
        if model.or("level", 1.0) == 3.0 {
            let given = |name: &str| settings.get(name).unwrap_or(model.or(name, 0.0));
            let oxide = 3.9 / (4e-7 * std::f64::consts::PI * 299792458f64.powi(2));
            for (width, length, thickness, offset) in
                [("wm", "lm", "xom", "xm"), ("wp", "lp", "xoi", "xp")]
            {
                let offset = model.or(offset, 0.0);
                fixed += oxide / model.or(thickness, 1e-6)
                    * count
                    * (given(width) + offset)
                    * (given(length) + offset);
            }
        }
        let knee = |names: &[&str]| model.any(names).filter(|&i| i >= 1e-28).map(|i| i * area);
        Law {
            vt,
            n,
            side_n,
            breakdown_n,
            recombination_n,
            tunnel_n,
            saturation,
            side_saturation,
            recombination: model.get("isr").map(|isr| isr * area * grown(recombination_n)),
            tunnel: model.or("jtun", 0.0) * area * tunnel_grown,
            side_tunnel: model.or("jtunsw", 0.0) * edge * tunnel_grown,
            breakdown,
            critical: critical_voltage(n * vt, saturation),
            forward_knee: knee(&["ikf", "ik"]),
            reverse_knee: knee(&["ikr"]),
            transit: model.or("tt", 0.0)
                * warmth.factor(model.or("ttt1", 0.0), model.or("ttt2", 0.0)),
            area: area_layer,
            side: side_layer,
            potential,
            grading,
            fixed,
        }
    }

    /// The current at a voltage and its slope.
    fn current(&self, voltage: f64, gmin: f64) -> (f64, f64) {
        let vt = self.vt;
        let vte = self.n * vt;
        let breakdown_vt = self.breakdown_n * vt;
        // Junctions of the area and of the edge, each in one of three regions.
        let branch = |saturation: f64, vt: f64| match self.breakdown {
            Some(limit) if voltage < -3.0 * vt && voltage < -limit => {
                let grown = saturation * (-(limit + voltage) / breakdown_vt).exp();
                (-grown, grown / breakdown_vt)
            }
            _ if voltage < -3.0 * vt => reverse(voltage, vt, saturation),
            _ => conduction(voltage, vt, saturation),
        };
        let mut saturation = self.saturation;
        let (mut current, mut slope) = (0.0, 0.0);
        let mut add = |(i, g): (f64, f64)| {
            current += i;
            slope += g;
        };
        match self.side_n {
            Some(n) if self.side_saturation != 0.0 => add(branch(self.side_saturation, n * vt)),
            _ => saturation += self.side_saturation,
        }
        add(branch(saturation, vte));
        if voltage >= -3.0 * vte
            && let Some(recombination) = self.recombination
        {
            let vt = self.recombination_n * vt;
            let grown = (voltage / vt).exp();
            let part = 1.0 - voltage / self.potential;
            let square = part * part + 0.005;
            let factor = square.powf(self.grading / 2.0);
            let factor_slope = -self.grading * part * square.powf(self.grading / 2.0 - 1.0);
            let current = recombination * (grown - 1.0) * factor;
            add((current, recombination * grown / vt * factor + current * factor_slope));
        }
        let tunnel = self.tunnel + self.side_tunnel;
        if tunnel != 0.0 {
            let vt = self.tunnel_n * vt;
            let grown = tunnel * (-voltage / vt).exp();
            add((tunnel - grown, grown / vt));
        }
        let forward = voltage >= -3.0 * vte;
        let knee = if forward { self.forward_knee } else { self.reverse_knee };
        if let Some(knee) = knee
            && (if forward { current > 1e-18 } else { current < -1e-18 })
        {
            let part = current.abs() / knee;
            let root = part.sqrt();
            slope =
                ((1.0 + root) * slope - part * slope / (2.0 * root)) / (1.0 + 2.0 * root + part);
            current /= 1.0 + root;
        }
        (current + gmin * voltage, slope + gmin)
    }

    /// The charge and its slope, from the voltage, the current and its slope.
    fn charge(&self, voltage: f64, current: f64, slope: f64) -> (f64, f64) {
        let (area, area_slope) = self.area.at(voltage);
        let (side, side_slope) = self.side.at(voltage);
        (
            self.transit * current + area + side,
            self.transit * slope + area_slope + side_slope + self.fixed,
        )
    }
}

/// The voltage from which the breakdown current grows so that it meets the given point.
fn matched_breakdown(
    voltage: f64,
    current: f64,
    saturation: f64,
    breakdown_vt: f64,
    vt: f64,
    reltol: f64,
) -> f64 {
    if current < saturation * voltage / vt {
        return voltage;
    }
    let mut matched = voltage - breakdown_vt * (1.0 + current / saturation).ln();
    for _ in 0..25 {
        matched = voltage - breakdown_vt * (current / saturation + 1.0 - matched / vt).ln();
        let found = saturation * (((voltage - matched) / breakdown_vt).exp() - 1.0 + matched / vt);
        if (found - current).abs() <= reltol * current {
            break;
        }
    }
    matched
}

impl Junction {
    pub fn new(setup: &mut Setup, law: Law, off: bool) -> Junction {
        let state = setup.states(1);
        setup.charge();
        Junction { law, state, off, conductance: 0.0, capacitance: 0.0 }
    }

    /// Adds its current from one node of a device to another. `start` is the voltage it starts with
    /// if the user gave one.
    pub fn load(&mut self, sim: &mut Sim, block: &mut Block, across: [usize; 2], start: f64) {
        let state = self.state;
        let law = &self.law;
        let is_held = self.off && matches!(sim.phase, Phase::Junction | Phase::Fix);
        let voltage = match sim.phase {
            Phase::SmallSignal => sim.states[0][state + VOLTAGE],
            Phase::First => sim.states[1][state + VOLTAGE],
            Phase::Junction if sim.use_initial && sim.goal == Goal::Start => start,
            _ if is_held => 0.0,
            Phase::Junction => law.critical,
            phase => {
                let new = if phase == Phase::Predict {
                    *sim.now(state + VOLTAGE) = sim.last(state + VOLTAGE);
                    sim.predicted(state + VOLTAGE)
                } else {
                    block.voltage(sim, across[0], across[1])
                };
                let old = sim.states[0][state + VOLTAGE];
                let vt = law.breakdown_n * law.vt;
                match law.breakdown {
                    Some(limit) if new < (10.0 * vt - limit).min(0.0) => {
                        let critical = law.critical;
                        -(sim.limit_junction(-(new + limit), -(old + limit), vt, critical) + limit)
                    }
                    _ => sim.limit_junction(new, old, law.n * law.vt, law.critical),
                }
            }
        };
        if matches!(sim.phase, Phase::Junction | Phase::First) {
            sim.unsettled = true;
        }
        let (mut current, mut slope) = law.current(voltage, sim.gmin);
        if sim.needs_charges() {
            let (charge, capacitance) = law.charge(voltage, current, slope);
            if sim.phase == Phase::SmallSignal {
                self.capacitance = capacitance;
                self.conductance = slope;
                return;
            }
            current += sim.charge(state + CHARGE, charge);
            slope += sim.ag[0] * capacitance;
        }
        *sim.now(state + VOLTAGE) = voltage;
        block.flow(across, current, &[(across, slope, voltage)]);
    }
}

impl Device for Diode {
    fn load(&mut self, sim: &mut Sim) {
        let start = self.start.unwrap_or_else(|| self.block.voltage(sim, ANODE, CATHODE));
        self.block.clear();
        if self.series != 0.0 {
            self.block.conduct(ANODE, self.inner, self.series);
        }
        self.junction.load(sim, &mut self.block, [self.inner, CATHODE], start);
        if sim.phase != Phase::SmallSignal {
            self.block.load(sim);
        }
    }

    fn load_small(&self, _: &Sim, small: &mut SmallSignal) {
        self.flows(small.omega, |path, control, conductance, capacitance| {
            self.block.small(small, path, control, conductance, capacitance);
        });
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        if terminal > 1 { 0.0 } else { self.block.current(sim, terminal) }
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
