//! A board that runs, for tests.
#![allow(dead_code)]

use super::common::{board, two};
use ecad_bench::{Bench, Live, Settings, Touch, Work};
use ecad_board::{Board, NetId};
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_rules::{NoShapes, Rules};

/// A board that is plugged in, and the way to its nets.
pub struct Table {
    pub live: Live,
    pub nets: Vec<String>,
}

impl Table {
    pub fn new(parts: &[String]) -> Table {
        let board: Board = board(parts);
        let roles = Roles::of(&board);
        let intent = Intent::of(&board, &roles, &Rules::load(&board, &NoShapes));
        let bench = Bench::new(&board, &roles, &intent, &Settings::default());
        let (rest, most) = (bench.run(Work::Normal).unwrap(), bench.run(Work::Most).unwrap());
        let story = bench.story(&rest, &most).ok();
        let live = bench.live(&rest, &most, story.as_ref());
        let live = live.unwrap_or_else(|e| {
            panic!("{e}\n{}", bench.live_as_spice(&rest, &most, story.as_ref()))
        });
        Table { live, nets: board.nets.iter().map(|n| n.to_string()).collect() }
    }

    pub fn net(&self, name: &str) -> NetId {
        NetId(self.nets.iter().position(|n| n == name).unwrap() as u32)
    }

    pub fn volts(&self, name: &str) -> f64 {
        self.live.volts(self.net(name)).unwrap()
    }

    pub fn run(&mut self, seconds: f64) {
        self.live.run(seconds).unwrap();
    }

    /// When a net rises through and falls through a voltage, from now on.
    pub fn edges(&mut self, name: &str, level: f64, seconds: f64) -> [Vec<f64>; 2] {
        self.live.watch(&[self.net(name)]);
        self.run(seconds);
        let seen = self.live.seen();
        let volts = &seen.volts[0];
        let mut out = [Vec::new(), Vec::new()];
        for i in 1..volts.len() {
            let (a, b) = (volts[i - 1], volts[i]);
            if (a < level) != (b < level) {
                let at =
                    seen.times[i - 1] + (seen.times[i] - seen.times[i - 1]) * (level - a) / (b - a);
                out[usize::from(b < a)].push(at);
            }
        }
        out
    }

    pub fn hand(&self, touch: Touch) -> usize {
        self.live.hands().iter().position(|h| h.touch == touch).unwrap()
    }
}

/// The time from the first to the last of them, for each one.
pub fn period(edges: &[f64]) -> f64 {
    assert!(edges.len() > 2, "{edges:?}");
    (edges[edges.len() - 1] - edges[0]) / (edges.len() - 1) as f64
}

pub fn plug(volts: &str) -> String {
    two("Connector_BarrelJack:BarrelJack", "J1", volts, &format!("+{volts}"), "GND")
}

pub fn resistor(name: &str, value: &str, a: &str, b: &str) -> String {
    two("Resistor_SMD:R_0603", name, value, a, b)
}

pub fn capacitor(name: &str, value: &str, a: &str) -> String {
    two("Capacitor_SMD:C_0603", name, value, a, "GND")
}

pub fn close(is: f64, wanted: f64, part: f64) {
    assert!((is / wanted - 1.0).abs() < part, "{is} instead of {wanted}");
}
