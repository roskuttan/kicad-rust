//! The current through the channel of small MOSFETs, levels 1 to 3 of SPICE.

use super::junction::{BOLTZMANN, CHARGE, Warmth, gap};
use crate::dual::Dual;
use ecad_spice::Settings;
use std::f64::consts::PI;

/// Voltages at gate, drain and body, all from the source. Slopes are by these three.
type Number = Dual<3>;

/// How well fields pass through vacuum, oxide and silicon, in farad per metre.
const VACUUM: f64 = 8.854214871e-12;
const OXIDE: f64 = 3.9 * VACUUM;
const SILICON: f64 = 11.7 * VACUUM;

pub struct Flow {
    pub current: Number,
    /// The voltage at the gate from which on it conducts.
    pub threshold: f64,
    /// The voltage at the drain from which on the current hardly grows.
    pub saturation: f64,
}

/// A transistor with its sizes, at its temperature. The source is at the lower voltage.
pub struct Channel {
    /// 1 for n, -1 for p.
    pub sign: f64,
    pub length: f64,
    pub width: f64,
    /// The threshold at rest, for the start of the iteration.
    pub threshold: f64,
    pub potential: f64,
    /// The capacitance of the gate's oxide by area.
    pub oxide: f64,
    vt: f64,
    beta: f64,
    flat: f64,
    gamma: f64,
    level: Level,
}

enum Level {
    One { lambda: f64 },
    Two(Two),
    Three(Three),
}

/// What only level 2 has.
struct Two {
    lambda: f64,
    mobility: f64,
    is_doped: bool,
    /// The width of the depletion layer at one volt.
    layer: f64,
    /// Its width at the potential of the junctions.
    least: f64,
    depth: f64,
    /// How much a narrow channel raises the threshold.
    narrow: f64,
    surface: f64,
    critical: f64,
    exponent: f64,
    velocity: f64,
    crowd: f64,
}

/// What only level 3 has.
struct Three {
    mobility: f64,
    alpha: f64,
    depth: f64,
    spread: f64,
    narrow: f64,
    surface: f64,
    feedback: f64,
    theta: f64,
    kappa: f64,
    velocity: f64,
}

/// The square root of the potential below the channel, where a voltage lowers it. Above zero it is
/// continued so that it never ends.
fn root(potential: f64, voltage: Number) -> Number {
    if voltage.value <= 0.0 {
        (potential - voltage).sqrt()
    } else {
        potential.sqrt() / (1.0 + 0.5 * voltage / potential)
    }
}

/// The slope of this root by the voltage.
fn root_slope(potential: f64, voltage: Number, root: Number) -> Number {
    if voltage.value <= 0.0 {
        -0.5 / root
    } else {
        -0.5 * root * root / (potential * potential.sqrt())
    }
}

fn cube(x: Number) -> Number {
    x * x * x
}

impl Channel {
    /// `bulk` is the potential of the junctions at this temperature.
    pub fn new(
        level: i64,
        sign: f64,
        model: &Settings,
        [length, width]: [f64; 2],
        warmth: Warmth,
        bulk: f64,
    ) -> Result<Channel, String> {
        let any = |names: &[&str], default: f64| model.any(names).unwrap_or(default);
        let default_oxide = if level == 1 { 0.0 } else { 1e-7 };
        let oxide = match model.or("tox", default_oxide) {
            0.0 => 0.0,
            thickness => OXIDE / thickness,
        };
        let given_mobility = any(&["u0", "uo"], 600.0);
        let mut slope = model.get("kp");
        if oxide != 0.0 {
            slope = slope.or(Some(given_mobility * 1e-4 * oxide));
        }
        let vt = BOLTZMANN / CHARGE * warmth.nominal;
        let nominal_gap = gap(warmth.nominal);

        // What the doping says where the model does not.
        let doping = model.or("nsub", 0.0) * 1e6;
        let mut phi = model.or("phi", 0.6);
        let mut gamma = model.or("gamma", 0.0);
        let mut threshold = any(&["vto", "vt0"], 0.0);
        if phi <= 0.0 {
            return Err("phi must be above zero".to_string());
        }
        let is_doped = model.get("nsub").is_some() && oxide != 0.0;
        if is_doped {
            let mut free = 1.45e16;
            if level == 3 {
                let warm = warmth.nominal / 300.0;
                let part = 0.5 * nominal_gap * (1.0 / 300.0 - 1.0 / warmth.nominal);
                free *= warm * warm.sqrt() * (part * CHARGE / BOLTZMANN).exp();
            }
            if doping <= free {
                return Err("nsub is too low".to_string());
            }
            if model.get("phi").is_none() {
                phi = (2.0 * vt * (doping / free).ln()).max(0.1);
            }
            if model.get("gamma").is_none() {
                gamma = (2.0 * SILICON * CHARGE * doping).sqrt() / oxide;
            }
            if model.any(&["vto", "vt0"]).is_none() {
                let gate = match model.or("tpg", 1.0) {
                    0.0 => 3.2,
                    kind => 3.25 + 0.5 * nominal_gap - sign * kind * 0.5 * nominal_gap,
                };
                let work = gate - (3.25 + 0.5 * nominal_gap + sign * 0.5 * phi);
                let flat = work - model.or("nss", 0.0) * 1e4 * CHARGE / oxide;
                threshold = flat + sign * (gamma * phi.sqrt() + phi);
            }
        }

        let ratio = warmth.temperature / warmth.nominal;
        let ratio = ratio * ratio.sqrt();
        let potential = warmth.potential(phi);
        let flat = any(&["delvto", "delvt0"], 0.0) * if level == 3 { 1.0 } else { 0.0 } + threshold
            - sign * gamma * phi.sqrt()
            + 0.5 * (nominal_gap - gap(warmth.temperature))
            + sign * 0.5 * (potential - phi);

        let mut length = length - 2.0 * model.or("ld", 0.0);
        let mut width = width;
        if level == 3 {
            length += model.or("xl", 0.0);
            width += model.or("xw", 0.0) - 2.0 * model.or("wd", 0.0);
        }
        if length <= 0.0 || width <= 0.0 {
            return Err("the channel has no size left".to_string());
        }

        let depletion = if is_doped { 2.0 * SILICON / (CHARGE * doping) } else { 0.0 };
        let (depth, velocity) = (model.or("xj", 0.0), model.or("vmax", 0.0));
        let narrow = 0.25 * PI * SILICON * model.or("delta", 0.0);
        let surface = CHARGE * model.or("nfs", 0.0) * 1e4;
        let level = match level {
            1 => Level::One { lambda: model.or("lambda", 0.0) },
            2 => Level::Two(Two {
                lambda: model.or("lambda", 0.0),
                mobility: given_mobility * 1e-4,
                is_doped,
                layer: depletion.sqrt(),
                least: (depletion * bulk).sqrt(),
                depth,
                narrow: narrow / (oxide * width),
                surface: surface / oxide,
                critical: model.or("ucrit", 1e4) * 100.0 * SILICON / oxide,
                exponent: model.or("uexp", 0.0),
                velocity,
                crowd: model.or("neff", 1.0).sqrt(),
            }),
            3 => Level::Three(Three {
                mobility: given_mobility * 1e-4 / ratio,
                alpha: depletion,
                depth,
                spread: model.or("ld", 0.0),
                narrow: 2.0 * narrow / (oxide * width),
                surface: surface / oxide,
                feedback: model.or("eta", 0.0) * 8.15e-22 / (oxide * length * length * length),
                theta: model.or("theta", 0.0),
                kappa: model.or("kappa", 0.2),
                velocity,
            }),
            _ => return Err(format!("MOSFET models of level {level} are not supported yet")),
        };
        Ok(Channel {
            sign,
            length,
            width,
            threshold: sign * (flat + sign * gamma * potential.sqrt()),
            potential,
            oxide,
            vt: warmth.vt,
            beta: slope.unwrap_or(2e-5) / ratio * width / length,
            flat: sign * flat,
            gamma,
            level,
        })
    }

    /// The current at voltages from the source, where the one at the drain is not negative.
    pub fn at(&self, gate: f64, drain: f64, body: f64) -> Flow {
        let voltages =
            [Dual::variable(gate, 0), Dual::variable(drain, 1), Dual::variable(body, 2)];
        match &self.level {
            Level::One { lambda } => self.one(*lambda, voltages),
            Level::Two(two) => self.two(two, voltages),
            Level::Three(three) => self.three(three, voltages),
        }
    }

    /// Shichman and Hodges: a parabola.
    fn one(&self, lambda: f64, [gate, drain, body]: [Number; 3]) -> Flow {
        let root = if body.value <= 0.0 {
            (self.potential - body).sqrt()
        } else {
            let still = self.potential.sqrt();
            (still - body / (2.0 * still)).max(0.0)
        };
        let threshold = self.flat + self.gamma * root;
        let over = gate - threshold;
        let saturation = over.value.max(0.0);
        let current = if over.value <= 0.0 {
            0.0.into()
        } else {
            let beta = self.beta * (1.0 + lambda * drain);
            let across = drain.min(over);
            beta * across * (over - 0.5 * across)
        };
        Flow { current, threshold: threshold.value, saturation }
    }

    /// Meyer: with the charge below the channel, for sizes from about 10 µm.
    fn two(&self, two: &Two, [gate, drain, body]: [Number; 3]) -> Flow {
        let (phi, length) = (self.potential, self.length);
        let at_source = root(phi, body);
        let at_drain = root(phi, body - drain);
        let slope_source = root_slope(phi, body, at_source);
        let slope_drain = root_slope(phi, body - drain, at_drain);

        // Short channels share the charge with source and drain, narrow ones have more of it.
        let eta = 1.0 + two.narrow;
        let base = self.flat + two.narrow * (phi - body);
        let (mut gamma, mut gamma_slope): (Number, Number) = (self.gamma.into(), 0.0.into());
        if two.depth > 0.0 && (self.gamma > 0.0 || two.is_doped) {
            let share = |root: Number| (1.0 + 2.0 * two.layer / two.depth * root).sqrt();
            let (source, drain) = (share(at_source), share(at_drain));
            gamma = self.gamma * (1.0 - 0.5 * two.depth / length * (source + drain - 2.0));
            gamma_slope = -0.5 * self.gamma / length
                * two.layer
                * (slope_source / source + slope_drain / drain);
        }
        let mut threshold = base + gamma * at_source;
        let has_weak = two.surface != 0.0;
        let mut spread = 1.0.into();
        if has_weak {
            // Below the threshold the current falls exponentially.
            spread = 1.0 + two.surface + two.narrow
                - (gamma * slope_source + gamma_slope * at_source);
            threshold = threshold + self.vt * spread;
        }
        let off = Flow { current: 0.0.into(), threshold: threshold.value, saturation: 0.0 };
        if !has_weak && gate.value <= base.value {
            return off;
        }

        let over = gate - threshold;
        let slower = if over.value > two.critical {
            (two.critical / over).powf(two.exponent)
        } else {
            1.0.into()
        };
        let gate_on = if has_weak { gate.max(threshold) } else { gate };
        let part = gamma / eta;
        let above = (gate_on - base) / eta;
        let mut saturation = above;
        if part.value > 0.0 {
            let square = part * part;
            let arg = above + phi - body;
            saturation = if arg.value <= 0.0 {
                0.0.into()
            } else {
                above + 0.5 * square * (1.0 - (1.0 + 4.0 * arg / square).sqrt())
            };
        }
        saturation = saturation.max(0.0);
        let mobility = two.mobility * slower;
        if two.velocity > 0.0 {
            let limit = two.velocity * length / mobility;
            if let Some(found) = baum(above + phi - body, phi - body, limit, part, at_source) {
                saturation = found;
            }
        }

        // The channel gets shorter where the drain takes a part of it.
        let mut shorter = two.lambda * drain;
        if two.is_doped && two.lambda <= 0.0 {
            shorter = if two.velocity <= 0.0 {
                let arg = 0.25 * (drain - saturation);
                two.layer / length * (arg + (1.0 + arg * arg).sqrt()).sqrt()
            } else {
                let layer = two.layer / two.crowd;
                let first = 0.5 * two.velocity * layer / mobility;
                let arg = (drain - saturation).max(0.0);
                layer / length * ((first * first + arg).sqrt() - first)
            };
        }
        let least = if two.is_doped { two.least } else { 0.25e-6 };
        let mut left = 1.0 - shorter;
        if left.value * length < least {
            let beyond = shorter * length - (length - two.least);
            left = least / length / (1.0 + beyond / least);
        }

        let beta = self.beta * slower / left;
        let across = drain.min(saturation);
        let charge = |over: Number| {
            let end = cube(root(phi, body - across)) - cube(at_source);
            (over - 0.5 * eta * across) * across - gamma * end / 1.5
        };
        let current = if !has_weak || gate.value > threshold.value {
            beta * charge(gate - base)
        } else if saturation.value <= 0.0 {
            return off;
        } else {
            beta * charge(threshold - base) * (over / (self.vt * spread)).exp()
        };
        Flow { current, threshold: threshold.value, saturation: saturation.value }
    }

    /// Dang: mostly fitted, for sizes from about 2 µm.
    fn three(&self, three: &Three, [gate, drain, body]: [Number; 3]) -> Flow {
        let length = self.length;
        let root = root(self.potential, body);
        let below = root * root;
        let mut short: Number = 1.0.into();
        if three.depth != 0.0 && three.alpha != 0.0 {
            let spread = three.spread / three.depth;
            let layer = three.alpha.sqrt() / three.depth * root;
            let width = 0.0631353 + 0.8013292 * layer - 0.01110777 * layer * layer;
            let part = layer / (1.0 + layer);
            let edge = (width + spread) * (1.0 - part * part).sqrt() - spread;
            short = 1.0 - three.depth / length * edge;
        }
        let gamma = self.gamma * short;
        let slope = 1.0 + 0.25 * gamma / root + three.narrow;
        let charge = gamma * root + three.narrow * below;
        let strong = self.flat - three.feedback * drain + charge;
        let has_weak = three.surface != 0.0;
        let (mut threshold, mut spread) = (strong, 1.0.into());
        if has_weak {
            spread = 1.0 + three.surface + charge / (2.0 * below);
            threshold = strong + self.vt * spread;
        } else if gate.value <= threshold.value {
            return Flow { current: 0.0.into(), threshold: threshold.value, saturation: 0.0 };
        }

        let over = gate.max(threshold) - strong;
        let slower = 1.0 / (1.0 + three.theta * over);
        let mut saturation = over / slope;
        // The voltage along the channel at which carriers reach their highest speed.
        let limit = length * three.velocity / (three.mobility * slower);
        if three.velocity > 0.0 {
            saturation = saturation + limit - (saturation * saturation + limit * limit).sqrt();
        }
        let across = drain.min(saturation);
        let mut current = self.beta * slower * across * (over - 0.5 * slope * across);
        let mut slowed: Number = 1.0.into();
        if three.velocity > 0.0 {
            slowed = 1.0 / (1.0 + across / limit);
            current = current * slowed;
        }

        // The channel gets shorter.
        let field = three.kappa * three.alpha;
        let mut shorter: Number = 0.0.into();
        if field > 0.0 && saturation.value > 0.0 {
            let is_saturated = drain.value > saturation.value;
            if three.velocity <= 0.0 {
                shorter = if is_saturated {
                    (field * (drain - 0.875 * saturation)).sqrt()
                } else {
                    let part = drain / saturation;
                    let square = part * part;
                    (field * 0.125 * saturation).sqrt() * square * square
                };
            } else if is_saturated {
                let slope = (current * (1.0 - slowed) / limit).max(1e-12);
                let part = 0.5 * three.kappa * current / length / slope * three.alpha;
                shorter = (part * part + field * (drain - saturation)).sqrt() - part;
            }
            if shorter.value > 0.5 * length {
                shorter = length - length * length / (4.0 * shorter);
            }
        }
        current = current / (1.0 - shorter / length);
        if gate.value < threshold.value {
            current = current * ((gate - threshold) / (self.vt * spread)).exp();
        }
        Flow { current, threshold: threshold.value, saturation: saturation.value }
    }
}

/// The voltage at which the current saturates because carriers reach their highest speed.
///
/// With `x` as the root of the potential at the drain this is an equation of fourth degree. The
/// smallest positive solution counts.
fn baum(
    v1: Number,
    v2: Number,
    limit: Number,
    gamma: Number,
    at_source: Number,
) -> Option<Number> {
    let a = gamma / 0.75;
    let b = -2.0 * (v1 + limit);
    let c = -2.0 * gamma * limit;
    let d = 2.0 * v1 * (v2 + limit) - v2 * v2 - 4.0 / 3.0 * gamma * cube(at_source);
    let x = quartic([a, b, c, d].map(|number| number.value))
        .into_iter()
        .filter(|&x| x > 0.0)
        .min_by(f64::total_cmp)?;
    // The solution moves with the factors so that the equation still holds.
    let error = (((a + x) * x + b) * x + c) * x + d;
    let slope = ((4.0 * x + 3.0 * a.value) * x + 2.0 * b.value) * x + c.value;
    let x = Dual { value: x, by: error.by.map(|by| -by / slope) };
    Some(x * x - v2)
}

/// The real solutions of `x⁴ + a x³ + b x² + c x + d = 0`, after Ferrari.
fn quartic([a, b, c, d]: [f64; 4]) -> Vec<f64> {
    // A solution of the cubic equation that splits it into two quadratic ones.
    let (p, q, r) = (-b, a * c - 4.0 * d, -d * (a * a - 4.0 * b) - c * c);
    let slope = q - p * p / 3.0;
    let rest = 2.0 * p * p * p / 27.0 - p * q / 3.0 + r;
    let under = rest * rest / 4.0 + slope * slope * slope / 27.0;
    let y = if under < 0.0 {
        let size = (rest * rest / 4.0 - under).sqrt().cbrt();
        2.0 * size * ((-2.0 * (-under).sqrt() / rest).atan() / 3.0).cos()
    } else {
        (under.sqrt() - rest / 2.0).cbrt() + (-under.sqrt() - rest / 2.0).cbrt()
    } - p / 3.0;
    let split = (a * a / 4.0 - b + y).sqrt();
    let last = (y * y / 4.0 - d).sqrt();
    let mut found = Vec::new();
    for (side, end) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        let (half, end) = (a / 4.0 + side * split / 2.0, y / 2.0 + end * last);
        let root = (half * half - end).sqrt();
        for x in [root - half, -root - half] {
            let error = (((x + a) * x + b) * x + c) * x + d;
            if error.abs() <= 1e-6 {
                found.push(x);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::junction::REFERENCE;

    fn channel(level: i64, settings: &[(&str, f64)]) -> Channel {
        let mut model = Settings::default();
        for (name, value) in settings {
            model.set(name, *value);
        }
        let warmth = Warmth::new(REFERENCE + 10.0, REFERENCE);
        Channel::new(level, 1.0, &model, [5e-6, 20e-6], warmth, 0.8).unwrap()
    }

    fn channels() -> Vec<Channel> {
        let two = [
            ("vto", 0.8),
            ("tox", 5e-8),
            ("nsub", 1e16),
            ("xj", 5e-7),
            ("ld", 2e-7),
            ("delta", 1.0),
            ("uo", 550.0),
            ("ucrit", 1e4),
            ("uexp", 0.1),
        ];
        let three = [
            ("vto", 0.8),
            ("tox", 5e-8),
            ("nsub", 1e16),
            ("xj", 5e-7),
            ("ld", 2e-7),
            ("delta", 1.0),
            ("theta", 0.05),
            ("eta", 0.2),
            ("kappa", 0.4),
        ];
        let with = |list: &[(&'static str, f64)], more: &[(&'static str, f64)]| {
            [list, more].concat()
        };
        vec![
            channel(1, &[("vto", 1.0), ("kp", 5e-5), ("gamma", 0.5), ("lambda", 0.03)]),
            channel(2, &two),
            channel(2, &with(&two, &[("nfs", 1e11)])),
            channel(2, &with(&two, &[("nfs", 1e11), ("vmax", 5e4), ("neff", 2.0)])),
            channel(3, &three),
            channel(3, &with(&three, &[("nfs", 1e11)])),
            channel(3, &with(&three, &[("nfs", 1e11), ("vmax", 1.5e5)])),
        ]
    }

    #[test]
    fn slopes_belong_to_the_current() {
        for (at, channel) in channels().iter().enumerate() {
            for gate in [0.53, 1.07, 2.31, 5.02] {
                for drain in [0.013, 0.52, 1.51, 4.9, 12.0] {
                    for body in [-3.1, -0.4, 0.21] {
                        let place = [gate, drain, body];
                        let flow = channel.at(gate, drain, body).current;
                        for by in 0..3 {
                            let step = 1e-6;
                            let moved = |step: f64| {
                                let mut place = place;
                                place[by] += step;
                                channel.at(place[0], place[1], place[2]).current.value
                            };
                            let slope = (moved(step) - moved(-step)) / (2.0 * step);
                            let error = (slope - flow.by[by]).abs();
                            let limit = 1e-4 * flow.by[by].abs() + 1e-9;
                            assert!(error < limit, "{at} {place:?} {by}: {slope} {flow:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn currents_have_no_steps() {
        for (at, channel) in channels().iter().enumerate() {
            let largest = channel.at(5.0, 5.0, 0.0).current.value;
            let mut last = 0.0;
            for step in 0..5000 {
                let current = channel.at(3.0, 0.001 * step as f64, -1.0).current.value;
                assert!((current - last).abs() < 1e-2 * largest, "{at} at {step}");
                last = current;
            }
        }
    }

    #[test]
    fn solves_equations_of_fourth_degree() {
        // (x - 1) (x - 2) (x + 3) (x + 4)
        let mut found = quartic([4.0, -7.0, -22.0, 24.0]);
        found.sort_by(f64::total_cmp);
        found.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        assert_eq!(found.len(), 4);
        assert!(found.iter().zip([-4.0, -3.0, 1.0, 2.0]).all(|(a, b)| (a - b).abs() < 1e-9));
    }
}
