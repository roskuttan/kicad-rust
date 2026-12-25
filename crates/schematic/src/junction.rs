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
        let here = self.meetings();
        let lines = Lines::new(&self.lines);
        let missing = |(p, h): &(&Pt, &Here)| {
            !h.dot && self.meet(&lines, **p, h, false).is_some_and(|m| m.takes_dot)
        };
        let mut found: Vec<Pt> = here.iter().filter(missing).map(|(p, _)| *p).collect();
        found.sort_by_key(|p| (p.x, p.y));
        found
    }

    /// Junctions where nothing meets or crosses.
    pub(crate) fn useless_junctions(&self) -> HashSet<Pt> {
        let here = self.meetings();
        let lines = Lines::new(&self.lines);
        let useless = |p: &Pt| !self.meet(&lines, *p, &here[p], true).is_some_and(|m| m.takes_dot);
        self.junctions.iter().map(|j| j.at).filter(useless).collect()
    }

    /// Those of these places where at least three wires, or wires and pins, meet, and whether
    /// a junction belongs there.
    pub(crate) fn junctions_at(&self, places: HashSet<Pt>) -> HashMap<Pt, bool> {
        let here = self.meetings();
        let lines = Lines::new(&self.lines);
        let meet = |p: Pt| {
            let h = here.get(&p)?;
            // A corner that lies on two crossing wires joins them. KiCad drops it with the wires
            // it belongs to, and so parts what was connected.
            let corner = self.lines.iter().filter(|l| l.from == p || l.to == p);
            let mut ways = Ways::default();
            corner.filter(|l| !l.is_bus && l.from != l.to).for_each(|l| ways.add(l, p));
            ways.join_straight();
            Some((p, self.meet(&lines, p, h, ways.ends.len() == 2)?.takes_dot))
        };
        places.into_iter().filter_map(meet).collect()
    }

    /// Every place where something ends.
    fn meetings(&self) -> HashMap<Pt, Here> {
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
        here
    }

    /// Whether three or more ways meet at a point. With `crossings`, wires that cross count too.
    fn meet(&self, lines: &Lines, p: Pt, h: &Here, crossings: bool) -> Option<Meeting> {
        let (mut wires, mut buses) = (Ways::default(), Ways::default());
        for l in lines.through(p) {
            let ways = if l.is_bus { &mut buses } else { &mut wires };
            ways.add(l, p);
        }
        if !h.dot && !crossings && wires.ends.len() < 3 && buses.ends.len() < 3 {
            wires.join_straight();
            buses.join_straight();
        }
        let ending_buses = buses.ends.len();
        wires.others = h.parts + h.entries;
        buses.others = h.entries;
        wires.stops = crossings || h.parts > 0 || h.labels || h.entries > 0;
        buses.stops = crossings || h.bus_labels || h.entries > 0;
        let (w, b) = (wires.count(), buses.count());
        if w < 3 && b < 3 {
            return None;
        }
        let beside_entry = h.entries > 0 || self.bus_entries.iter().any(|e| near(e, p));
        // An entry with one wire is no junction, nor is the place where it leaves its bus.
        let takes_dot =
            !beside_entry || (w > 2 && b == 1) || (b - h.entries.min(b) >= 3 && ending_buses >= 1);
        Some(Meeting { takes_dot })
    }
}

/// A place where three or more ways meet.
struct Meeting {
    /// Whether a junction belongs there.
    takes_dot: bool,
}

fn near(e: &BusEntry, p: Pt) -> bool {
    let grow = pt(HALF_WIRE, HALF_WIRE);
    let r = ecad_geom::Rect::of([e.from, e.to]);
    let (a, b) = (r.min - grow, r.max + grow);
    (a.x..=b.x).contains(&p.x) && (a.y..=b.y).contains(&p.y)
}
