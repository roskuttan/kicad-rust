//! Keeps parts that mind warmth away from those that make it, and hot parts away from each other.
//!
//! The simulation of the whole board says how much heat each part makes, without tracks and without
//! any setup. How much that warms a place further away follows from how a thin sheet that loses heat
//! to the air on both sides passes it on. This leaves out the edges of the board and that its copper
//! has gaps, which is good enough to tell a better place from a worse one.

use crate::problem::Part;
use ecad_bench::{Bench, Settings, Work};
use ecad_board::{Board, Footprint};
use ecad_intent::Intent;
use ecad_roles::{Kind, Roles};
use std::collections::HashSet;

/// Two parts of which one warms the other, or each the other.
#[derive(Clone, Copy, Debug)]
pub struct Warming {
    pub parts: [u32; 2],
    /// Whether the second one is a part that minds it, rather than one that gets hot itself.
    pub is_minded: bool,
    /// What it costs, in millimetres of track, for each time that [`falloff`] is 1.
    weight: f64,
    /// They do not get closer than this for the estimate, in millimetres.
    least: f64,
    /// How far heat gets, in millimetres.
    reach: f64,
}

impl Warming {
    /// What it costs with so many millimetres between their middles.
    pub fn cost(&self, away: f64) -> f64 {
        self.weight * falloff(away.max(self.least) / self.reach)
    }
}

/// Parts that make less than this, in watts, are never the reason why others are warm.
const LEAST_WATTS: f64 = 0.05;
/// What a degree costs a part that makes heat itself, in millimetres of track.
const HOT: f64 = 0.1;
/// Pairs that cost less than this even side by side are left out.
const LEAST_COST: f64 = 0.3;
/// What air takes away from both sides together, in W/m²K, by its flow and by radiation.
const AIR: f64 = 20.0;
/// How well a copper layer passes heat on along the board, in W/K: outer ones of 35 µm that are half
/// full, and inner ones of 17.5 µm that are mostly planes. Then the board itself.
const OUTER: f64 = 390.0 * 35e-6 * 0.5;
const INNER: f64 = 390.0 * 17.5e-6 * 0.8;
const PLAIN: f64 = 0.3 * 1.6e-3;

/// What a degree more costs a part that minds warmth, in millimetres of track, and nothing for others.
pub fn minds(f: &Footprint, kind: Kind) -> Option<f64> {
    let (library, value) = (f.lib_id.to_uppercase(), f.value().to_uppercase());
    let begins = |names: &[&str]| names.iter().any(|n| value.starts_with(n));
    let holds = |names: &[&str]| names.iter().any(|n| library.contains(n));
    match kind {
        // They measure the air, and would measure the regulator.
        Kind::Chip if begins(&SENSORS) || holds(&["SENSOR_TEMPERATURE", "SENSOR_HUMIDITY", "SENSOR_PRESSURE"]) => Some(2.0),
        Kind::Chip | Kind::Regulator | Kind::Diode if begins(&REFERENCES) => Some(0.5),
        Kind::Battery => Some(0.5),
        Kind::Crystal => Some(0.3),
        // Those with a liquid live half as long for each 10 degrees.
        Kind::Capacitor if holds(&["CP_RADIAL", "CP_ELEC", "CP_AXIAL", "CAPACITORS_ELECTROLYTIC", "ELKO"]) => Some(0.3),
        _ => None,
    }
}

const SENSORS: [&str; 23] = [
    "LM75", "LM35", "TMP1", "TMP2", "TMP3", "TMP4", "DS18B", "DS18S", "DS1820", "DS1822", "SHT", "HDC", "SI70", "BME", "BMP", "AHT", "MCP980",
    "STTS", "HTU", "DHT", "ADT74", "MAX3187", "LPS2",
];
const REFERENCES: [&str; 9] = ["REF30", "REF31", "REF50", "LM4040", "LM4041", "LT1009", "ADR", "LT6656", "MAX60"];

/// The heat that each part makes when all chips take their most, in watts. Nothing is known about a
/// board that cannot be simulated.
fn watts(board: &Board, roles: &Roles, intent: &Intent) -> Vec<f64> {
    let state = Bench::new(board, roles, intent, &Settings::default()).run(Work::Most);
    state.map_or_else(|_| vec![0.0; roles.parts.len()], |s| s.watts)
}

/// How the copper of a board passes heat on.
#[derive(Clone, Copy, Debug)]
pub struct Spread {
    /// Of heat along the board, in W/K.
    passes: f64,
    /// How far heat gets, in millimetres.
    reach: f64,
}

impl Spread {
    pub fn of(board: &Board) -> Spread {
        let copper = board.layers.iter().filter(|l| l.layer.is_copper()).count();
        let passes = PLAIN + OUTER * copper.min(2) as f64 + INNER * copper.saturating_sub(2) as f64;
        Spread { passes, reach: (passes / AIR).sqrt() * 1000.0 }
    }

    /// How many degrees so much heat warms a place so many millimetres away.
    pub fn degrees(&self, watts: f64, away: f64) -> f64 {
        watts / (std::f64::consts::TAU * self.passes) * falloff(away.max(1.0) / self.reach)
    }
}

/// All pairs that matter. Those in `bonds` belong together, however warm that is. `matters` is 1 for
/// usual boards.
pub fn warmings(board: &Board, roles: &Roles, intent: &Intent, parts: &[Part], bonds: &HashSet<[u32; 2]>, matters: f64) -> Vec<Warming> {
    let watts = watts(board, roles, intent);
    let is_there = |i: &usize| parts[*i].ride.is_none() && !parts[*i].shapes[0].extent.is_empty();
    let all: Vec<usize> = (0..parts.len()).filter(is_there).collect();
    let mind: Vec<f64> = board.footprints.iter().zip(&roles.parts).zip(&watts).map(|((f, r), &w)| {
        minds(f, r.kind).unwrap_or(0.0).max(if w >= LEAST_WATTS { HOT } else { 0.0 })
    }).collect();
    let Spread { passes, reach } = Spread::of(board);
    let half = |i: usize| {
        let (w, h) = parts[i].shapes[0].extent.size();
        (w + h) as f64 / 4e6
    };
    let mut out = Vec::new();
    for &hot in all.iter().filter(|&&i| watts[i] >= LEAST_WATTS) {
        // Each pair once, also if both are hot.
        for &other in all.iter().filter(|&&o| o != hot && mind[o] > 0.0 && (watts[o] < LEAST_WATTS || o > hot)) {
            let pair = [hot as u32, other as u32];
            let is_known = bonds.contains(&pair) || bonds.contains(&[pair[1], pair[0]]);
            if is_known || parts[hot].is_fixed && parts[other].is_fixed {
                continue;
            }
            let back = if watts[other] >= LEAST_WATTS { watts[other] * mind[hot] } else { 0.0 };
            let weight = matters * (watts[hot] * mind[other] + back) / (std::f64::consts::TAU * passes);
            let is_minded = minds(&board.footprints[other], roles.parts[other].kind).is_some();
            let w = Warming { parts: pair, is_minded, weight, least: half(hot).max(1.0), reach };
            if w.cost(half(hot) + half(other)) >= LEAST_COST {
                out.push(w);
            }
        }
    }
    out
}

/// How the warmth of a thin sheet falls with the distance from a point that is heated: the Bessel
/// function K0, by the formulas 9.8.5 and 9.8.6 of Abramowitz and Stegun.
fn falloff(x: f64) -> f64 {
    let sum = |t: f64, all: &[f64]| all.iter().rev().fold(0.0, |s, c| s * t + c);
    if x <= 2.0 {
        let i0 = sum((x / 3.75).powi(2), &[1.0, 3.5156229, 3.0899424, 1.2067492, 0.2659732, 0.0360768, 0.0045813]);
        let rest = [-0.57721566, 0.42278420, 0.23069756, 0.03488590, 0.00262698, 0.00010750, 0.00000740];
        return -(x / 2.0).ln() * i0 + sum(x * x / 4.0, &rest);
    }
    let rest = [1.25331414, -0.07832358, 0.02189568, -0.01062446, 0.00587872, -0.00251540, 0.00053208];
    (-x).exp() / x.sqrt() * sum(2.0 / x, &rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warmth_falls_as_in_the_tables() {
        for (x, k0) in [(0.1, 2.4271), (1.0, 0.4210), (2.0, 0.11389), (3.0, 0.03474)] {
            assert!((falloff(x) / k0 - 1.0).abs() < 1e-3, "{x}: {}", falloff(x));
        }
    }
}
