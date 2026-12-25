//! Finds the places where wires meet and need a dot. Port of KiCad's `JUNCTION_HELPERS`.

use crate::model::*;
use ecad_geom::{Nm, Pt, pt};
use ecad_project::bus::is_bus;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Half of the usual width of a wire.
const HALF_WIRE: Nm = 76_200;

/// The ways that lines of one kind leave a point.
#[derive(Default)]
struct Ways {
    /// From the lines that end here.
    ends: BTreeSet<i32>,
    /// From the lines that pass, both ways each.
    passing: Vec<[i32; 2]>,
    /// How many other things meet here.
    others: usize,
    /// Whether anything ends here, so that the lines that pass count too.
    stops: bool,
}

impl Ways {
    fn add(&mut self, l: &Line, p: Pt) {
        let way = |to: Pt| {
            let d = (to - p).vec();
            d.y.atan2(d.x).to_degrees().round() as i32
        };
        if p == l.from || p == l.to {
            self.ends.insert(way(if p == l.from { l.to } else { l.from }));
        } else {
            self.passing.push([way(l.from), way(l.to)]);
        }
    }

    /// Two lines that go on straight count as one that passes.
    fn join_straight(&mut self) {
        let opposite = |a: i32| if a > 0 { a - 180 } else { a + 180 };
        for &a in &self.ends.clone() {
            let b = opposite(a);
            if a < b && self.ends.contains(&b) {
                self.passing.push([a, b]);
            }
        }
        self.ends.retain(|a| !self.passing.iter().any(|w| w.contains(a)));
    }

    fn count(&self) -> usize {
        let mut all = self.ends.clone();
        if self.stops || !self.ends.is_empty() {
            all.extend(self.passing.iter().flatten());
        }
        all.len() + self.others
    }
}

/// The lines of a page by where they are.
struct Lines<'a> {
    level: HashMap<Nm, Vec<&'a Line>>,
    upright: HashMap<Nm, Vec<&'a Line>>,
    slanted: Vec<&'a Line>,
}

impl<'a> Lines<'a> {
    fn new(all: &'a [Line]) -> Lines<'a> {
        let mut s = Lines { level: HashMap::new(), upright: HashMap::new(), slanted: Vec::new() };
        for l in all.iter().filter(|l| l.from != l.to) {
            if l.from.y == l.to.y {
                s.level.entry(l.from.y).or_default().push(l);
            } else if l.from.x == l.to.x {
                s.upright.entry(l.from.x).or_default().push(l);
            } else {
                s.slanted.push(l);
            }
        }
        s
    }

    fn through(&self, p: Pt) -> impl Iterator<Item = &'a Line> {
        let level = self.level.get(&p.y).into_iter().flatten();
        let upright = self.upright.get(&p.x).into_iter().flatten();
        let all = level.chain(upright).chain(&self.slanted).copied();
        all.filter(move |l| crate::drag::on_segment([l.from, l.to], p))
    }
}

/// What else is at a point.
#[derive(Default)]
struct Here {
    parts: usize,
    bus_labels: bool,
    labels: bool,
    dot: bool,
    entries: usize,
}

impl Page {
    /// Where three wires or buses meet without a junction. Older files leave these out, and new
    /// wires can make them.
    pub fn missing_junctions(&self) -> Vec<Pt> {
        let mut here: HashMap<Pt, Here> = HashMap::new();
        // Pins that stay open connect to nothing.
        let pins =
            |s| self.pins(s).filter(|p| p.kind != PinKind::NoConnect).map(|p| p.at).collect();
        let parts = self.symbols.iter().map(pins);
        let sheets = self.sheets.iter().map(|s| s.pins.iter().map(|p| p.at).collect());
        for places in parts.chain(sheets) {
            let places: HashSet<Pt> = places;
            for p in places {
                here.entry(p).or_default().parts += 1;
            }
        }
        for l in &self.labels {
            let h = here.entry(l.at).or_default();
            match l.kind == LabelKind::Local && is_bus(&l.text) {
                true => h.bus_labels = true,
                false => h.labels = true,
            }
        }
        for e in &self.bus_entries {
            here.entry(e.from).or_default().entries += 1;
            here.entry(e.to).or_default().entries += 1;
        }
        for l in &self.lines {
            here.entry(l.from).or_default();
            here.entry(l.to).or_default();
        }
        for j in &self.junctions {
            here.entry(j.at).or_default().dot = true;
        }
        let lines = Lines::new(&self.lines);
        let mut found: Vec<Pt> = here
            .iter()
            .filter(|(p, h)| self.needs_junction(&lines, **p, h))
            .map(|(p, _)| *p)
            .collect();
        found.sort_by_key(|p| (p.x, p.y));
        found
    }

    fn needs_junction(&self, lines: &Lines, p: Pt, h: &Here) -> bool {
        if h.dot {
            return false;
        }
        let (mut wires, mut buses) = (Ways::default(), Ways::default());
        for l in lines.through(p) {
            let ways = if l.is_bus { &mut buses } else { &mut wires };
            ways.add(l, p);
        }
        if wires.ends.len() < 3 && buses.ends.len() < 3 {
            wires.join_straight();
            buses.join_straight();
        }
        let ending_buses = buses.ends.len();
        wires.others = h.parts + h.entries;
        buses.others = h.entries;
        wires.stops = h.parts > 0 || h.labels || h.entries > 0;
        buses.stops = h.bus_labels || h.entries > 0;
        let (w, b) = (wires.count(), buses.count());
        if w < 3 && b < 3 {
            return false;
        }
        let beside_entry = h.entries > 0 || self.bus_entries.iter().any(|e| near(e, p));
        // An entry with one wire is no junction, nor is the place where it leaves its bus.
        !beside_entry || (w > 2 && b == 1) || (b - h.entries.min(b) >= 3 && ending_buses >= 1)
    }
}

fn near(e: &BusEntry, p: Pt) -> bool {
    let grow = pt(HALF_WIRE, HALF_WIRE);
    let r = ecad_geom::Rect::of([e.from, e.to]);
    let (a, b) = (r.min - grow, r.max + grow);
    (a.x..=b.x).contains(&p.x) && (a.y..=b.y).contains(&p.y)
}
