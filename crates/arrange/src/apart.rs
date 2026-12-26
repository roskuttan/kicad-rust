//! Parts whose nets have to stay far from each other, as with the mains and isolated circuits.
//!
//! What the rules of a board ask for between all copper is part of the boxes of the parts. What some of
//! them want beyond that is not, as it depends on both nets: it is looked at here, pin by pin.

use crate::problem::{Part, Place, shifted};
use crate::state::common;
use ecad_board::{Board, Footprint, Layer, NetId, Pad};
use ecad_geom::{MM, Nm, Rect, pt};
use ecad_roles::Kind as PartKind;
use ecad_rules::{Item, Kind, NoShapes, Rules};
use std::collections::BTreeMap;

/// Gaps that are only this much wider than the usual one are left to the router.
const MORE: Nm = MM / 2;
/// Parts with more pins of a group count as one box.
const FEW: usize = 12;

/// Pins that no rule tells apart, in one pose.
#[derive(Clone, Debug)]
struct Pins {
    at: Rect,
    /// The layers for tracks that they are on.
    layers: u32,
    group: usize,
    /// If they are all on one.
    net: Option<u32>,
}

/// The parts of a board with nets that need a wide gap.
#[derive(Clone, Debug, Default)]
pub struct Apart {
    /// Between each group of nets and each other one, and between two nets of one group.
    needs: Vec<Vec<Nm>>,
    /// For each part and each of its poses.
    pins: Vec<Vec<Vec<Pins>>>,
    /// The parts with any.
    all: Vec<u32>,
}

impl Apart {
    /// `None` if no rule asks for a wide gap. `usual` is what all copper keeps.
    pub fn new(board: &Board, rules: &Rules, parts: &[Part], usual: Nm) -> Option<Apart> {
        if rules.worst(Kind::Clearance)? <= usual + MORE {
            return None;
        }
        // Rules mostly go by the classes of nets, so one or two nets speak for all with the same ones.
        let mut groups: BTreeMap<Vec<&str>, Vec<(&Footprint, &Pad)>> = BTreeMap::new();
        for (f, p) in board.footprints.iter().flat_map(|f| f.pads.iter().map(move |p| (f, p))) {
            let known = groups.entry(classes(rules, p.net)).or_default();
            if known.len() < 2 && known.iter().all(|k| k.1.net != p.net) {
                known.push((f, p));
            }
        }
        let checker = rules.on(board, &NoShapes);
        let need = |a: &[(&Footprint, &Pad)], b: &[(&Footprint, &Pad)]| -> Nm {
            let pairs = a.iter().flat_map(|a| b.iter().map(move |b| (*a, *b))).filter(|(a, b)| a.1.net != b.1.net);
            // In whichever order the rule names them.
            let of = |((f, p), (g, q)): ((&Footprint, &Pad), (&Footprint, &Pad))| {
                let limit = checker.eval(Kind::Clearance, Item::Pad(f, p), Some(Item::Pad(g, q)), Some(Layer::F_CU));
                limit.map_or(0, |l| l.min())
            };
            let most = pairs.map(of).max().unwrap_or(0);
            if most > usual + MORE { most } else { 0 }
        };
        let list: Vec<&Vec<(&Footprint, &Pad)>> = groups.values().collect();
        let needs: Vec<Vec<Nm>> = list.iter().map(|a| list.iter().map(|b| need(a, b)).collect()).collect();
        if needs.iter().flatten().all(|n| *n == 0) {
            return None;
        }
        let number: BTreeMap<&Vec<&str>, usize> = groups.keys().zip(0..).collect();
        let nothing = number.get(&classes(rules, NetId::NONE)).copied();
        let of_part = |(f, p): (&Footprint, &Part)| -> Vec<Vec<Pins>> {
            // Those of a part that rides on it are left to that one, which is a connector as a rule.
            let own: Vec<(usize, u32)> = p.pads.iter().filter_map(|&i| f.pads.get(i as usize)).map(|p| (number[&classes(rules, p.net)], p.net.0)).collect();
            let pose = |shape: &crate::problem::Shape| {
                let one = |(pin, &(group, net)): (&crate::problem::PinShape, &(usize, u32))| {
                    let half = pt(pin.half.0, pin.half.1);
                    Pins { at: Rect { min: pin.at - half, max: pin.at + half }, layers: pin.layers, group, net: Some(net) }
                };
                let mut pins: Vec<Pins> = shape.pins.iter().zip(&own).map(one).collect();
                pins.retain(|p| needs[p.group].iter().any(|n| *n > 0));
                if pins.len() > FEW {
                    pins = merged(pins);
                }
                // The head of a screw is metal that people touch.
                let holes = shape.boxes.iter().flatten().filter(|_| p.kind == PartKind::MountingHole);
                pins.extend(holes.filter_map(|b| Some(Pins { at: *b, layers: u32::MAX, group: nothing?, net: None })));
                pins
            };
            p.shapes.iter().map(pose).collect()
        };
        let pins: Vec<Vec<Vec<Pins>>> = board.footprints.iter().zip(parts).map(of_part).collect();
        let all = (0..).zip(&pins).filter(|(_, p)| p.iter().any(|p| !p.is_empty())).map(|p| p.0).collect();
        Some(Apart { needs, pins, all })
    }

    /// How much two parts are in each other's way, as [`common`] counts it.
    pub fn between(&self, i: usize, a: Place, j: usize, b: Place) -> f64 {
        let (own, others) = (&self.pins[i][usize::from(a.pose)], &self.pins[j][usize::from(b.pose)]);
        let by = a.at - b.at;
        let mut sum = 0.0;
        for x in own {
            let at = shifted(&x.at, by);
            for y in others {
                let need = self.needs[x.group][y.group];
                let is_one = x.net.is_some() && x.net == y.net;
                if need > 0 && !is_one && x.layers & y.layers != 0 {
                    sum += common(&at.grown(need), &y.at);
                }
            }
        }
        sum
    }

    /// The other parts that a part may be too close to.
    pub fn others(&self, i: usize) -> impl Iterator<Item = usize> {
        let is_one = self.pins[i].iter().any(|p| !p.is_empty());
        self.all.iter().map(|&j| j as usize).filter(move |&j| is_one && j != i)
    }

    /// The square millimetres that a board needs for the gaps, roughly: each group of parts gets a strip
    /// along two of its sides.
    pub fn room(&self, parts: &[Part]) -> f64 {
        let strip = |(group, needs): (usize, &Vec<Nm>)| {
            let widest = needs.iter().enumerate().filter(|n| n.0 != group).map(|n| *n.1).max().unwrap_or(0);
            let is_in = |i: &usize| self.pins[*i].first().is_some_and(|p| p.iter().any(|p| p.group == group));
            let area: f64 = (0..parts.len()).filter(is_in).map(|i| parts[i].area).sum();
            f64::from(widest) / f64::from(MM) * area.sqrt() * 2.0
        };
        // The gap between two groups counts once.
        self.needs.iter().enumerate().map(strip).sum::<f64>() / 2.0
    }
}

fn classes<'a>(rules: &'a Rules, net: NetId) -> Vec<&'a str> {
    rules.net_class(net).parts.iter().map(|p| &**p).collect()
}

/// One box for each group on each side.
fn merged(pins: Vec<Pins>) -> Vec<Pins> {
    let mut all: BTreeMap<(usize, u32), Pins> = BTreeMap::new();
    for p in pins {
        match all.get_mut(&(p.group, p.layers)) {
            Some(old) => {
                old.at = old.at.union(p.at);
                old.net = old.net.filter(|_| old.net == p.net);
            }
            None => drop(all.insert((p.group, p.layers), p)),
        }
    }
    all.into_values().collect()
}
