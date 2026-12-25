//! Moves items together with the wires at their ends.

use crate::design::PlacedPin;
use crate::edit::Edit;
use crate::model::*;
use crate::motion::{Motion, set_ends};
use ecad_edit::{EditError, renew_ids};
use ecad_geom::{Pt, pt};
use ecad_sexpr::NodeId;
use std::collections::{HashMap, HashSet};

/// A wire while things move.
struct Wire {
    node: NodeId,
    is_bus: bool,
    ends: [Pt; 2],
    /// Where the ends go.
    new: [Pt; 2],
    /// Which ends have been moved.
    moved: [bool; 2],
}

impl Wire {
    /// Whether `p` is on the wire, but not at an end.
    fn passes(&self, p: Pt) -> bool {
        on_segment(self.ends, p) && !self.ends.contains(&p)
    }
}

pub(crate) fn on_segment([a, b]: [Pt; 2], p: Pt) -> bool {
    let (d, e) = (b - a, p - a);
    let cross = d.x as i64 * e.y as i64 - d.y as i64 * e.x as i64;
    cross == 0
        && (a.x.min(b.x)..=a.x.max(b.x)).contains(&p.x)
        && (a.y.min(b.y)..=a.y.max(b.y)).contains(&p.y)
}

impl Page {
    /// The pins of all units that a symbol is on some sheet.
    pub(crate) fn pins<'a>(&'a self, s: &'a Symbol) -> impl Iterator<Item = PlacedPin<'a>> {
        let units: HashSet<u32> = s.instances.iter().map(|i| i.unit).chain([s.unit]).collect();
        let pins = self.lib(s).map_or(&[][..], |l| &l.pins).iter().enumerate();
        let mine = pins.filter(move |(_, p)| {
            (p.unit == 0 || units.contains(&p.unit)) && (p.body == 0 || p.body == s.body)
        });
        mine.map(|(i, p)| s.place(i, p))
    }

    /// Where wires can connect to an item, other than the pins of symbols that are hidden.
    pub fn connection_points(&self) -> HashMap<NodeId, Vec<Pt>> {
        let mut all: HashMap<NodeId, Vec<Pt>> = HashMap::new();
        for s in &self.symbols {
            all.insert(s.node, self.pins(s).map(|p| p.at).collect());
        }
        for s in &self.sheets {
            all.insert(s.node, s.pins.iter().map(|p| p.at).collect());
        }
        for l in &self.lines {
            all.insert(l.node, vec![l.from, l.to]);
        }
        for e in &self.bus_entries {
            all.insert(e.node, vec![e.from, e.to]);
        }
        for m in self.junctions.iter().chain(&self.no_connects) {
            all.insert(m.node, vec![m.at]);
        }
        for l in &self.labels {
            all.insert(l.node, vec![l.at]);
        }
        all
    }
}

impl Edit<'_> {
    /// Moves items and keeps what they are connected to connected. Wires follow, and straight
    /// ones stay straight: they push the corner at their other end along, or get a new corner.
    pub fn drag(&mut self, nodes: &[NodeId], by: Pt) -> Result<(), EditError> {
        self.page.read(false);
        let found = self.find(nodes)?;
        let mut moving: HashSet<NodeId> =
            found.iter().filter(|f| f.owner.is_none()).map(|f| f.node).collect();
        let points = self.page.connection_points();
        let moving_pins = self.moving_sheet_pins(nodes, by);
        // The entries of a bus go along with it.
        let buses: Vec<[Pt; 2]> = self
            .page
            .lines
            .iter()
            .filter(|l| l.is_bus && moving.contains(&l.node))
            .map(|l| [l.from, l.to])
            .collect();
        let entries: Vec<NodeId> = self
            .page
            .bus_entries
            .iter()
            .filter(|e| !moving.contains(&e.node))
            .filter(|e| buses.iter().any(|&b| on_segment(b, e.from) || on_segment(b, e.to)))
            .map(|e| e.node)
            .collect();
        moving.extend(&entries);
        // The places that move, and what stays there.
        let mut from: HashSet<Pt> = moving_pins.keys().copied().collect();
        from.extend(moving.iter().filter_map(|n| points.get(n)).flatten());
        let page = &*self.page;
        let mut wires: Vec<Wire> = page
            .lines
            .iter()
            .filter(|l| !moving.contains(&l.node))
            .map(|l| {
                let ends = [l.from, l.to];
                Wire { node: l.node, is_bus: l.is_bus, ends, new: ends, moved: [false; 2] }
            })
            .collect();
        let mut ends_at: HashMap<Pt, Vec<(usize, usize)>> = HashMap::new();
        for (i, w) in wires.iter().enumerate() {
            for e in 0..2 {
                ends_at.entry(w.ends[e]).or_default().push((i, e));
            }
        }
        // Pins and bus entries hold a place. Labels, junctions and crosses go with the wires.
        let mut held: HashSet<Pt> = HashSet::new();
        let holders = page.symbols.iter().map(|s| s.node).chain(page.sheets.iter().map(|s| s.node));
        for n in holders.chain(page.bus_entries.iter().map(|e| e.node)) {
            if !moving.contains(&n) {
                held.extend(points.get(&n).into_iter().flatten());
            }
        }
        for pin in moving_pins.keys() {
            held.remove(pin);
        }
        let labels = page.labels.iter().map(|l| (l.node, l.at));
        let marks = page.junctions.iter().chain(&page.no_connects).map(|m| (m.node, m.at));
        let mut loose: Vec<(NodeId, Pt)> =
            labels.chain(marks).filter(|(n, _)| !moving.contains(n)).collect();

        // What touches a wire that moves goes along with it.
        let ends = ends_at.keys().chain(&held).copied();
        let touching: Vec<Pt> = ends.chain(loose.iter().map(|(_, p)| *p)).collect();
        for l in page.lines.iter().filter(|l| moving.contains(&l.node)) {
            from.extend(touching.iter().filter(|&&p| on_segment([l.from, l.to], p)));
        }

        let target = |p: Pt| moving_pins.get(&p).copied().unwrap_or(p + by);
        let mut shifts: Vec<(NodeId, Pt)> = Vec::new();
        let mut added: Vec<(Option<NodeId>, [Pt; 2])> = Vec::new();
        let going: Vec<([Pt; 2], NodeId)> = page
            .lines
            .iter()
            .filter(|l| moving.contains(&l.node))
            .map(|l| ([l.from, l.to], l.node))
            .collect();
        for &p in &from {
            for &(i, e) in ends_at.get(&p).into_iter().flatten() {
                wires[i].new[e] = target(p);
                wires[i].moved[e] = true;
            }
            let crossing = wires.iter().find(|w| w.passes(p));
            let has_dot = page.junctions.iter().any(|j| j.at == p && !moving.contains(&j.node));
            let stays = held.contains(&p) || (has_dot && crossing.is_some());
            if stays {
                let (a, b) = (p, target(p));
                // A new wire looks like the one it goes on from.
                let model = crossing
                    .or_else(|| ends_at.get(&p).map(|e| &wires[e[0].0]))
                    .map(|w| w.node)
                    .or_else(|| going.iter().find(|(l, _)| on_segment(*l, p)).map(|(_, n)| *n));
                let corner = pt(b.x, a.y);
                added.extend([[a, corner], [corner, b]].map(|ends| (model, ends)));
            }
            loose.retain(|&(n, at)| {
                let goes = at == p && !stays;
                if goes {
                    shifts.push((n, target(p) - p));
                }
                !goes
            });
        }

        for i in 0..wires.len() {
            let w = &wires[i];
            let e = match w.moved {
                [true, false] => 0,
                [false, true] => 1,
                _ => continue,
            };
            let (start, end, fixed) = (w.ends[e], w.new[e], w.ends[1 - e]);
            let level = start.y == fixed.y;
            let upright = start.x == fixed.x;
            let across = match (level, upright) {
                (true, false) => pt(0, end.y - start.y),
                (false, true) => pt(end.x - start.x, 0),
                _ => continue,
            };
            if across == Pt::default() {
                continue;
            }
            // The whole wire can go along if all that hangs on it is one that runs across.
            let at_corner: Vec<(usize, usize)> =
                ends_at[&fixed].iter().copied().filter(|&(k, _)| k != i).collect();
            let free = !held.contains(&fixed)
                && !from.contains(&fixed)
                && !held.iter().any(|&p| w.passes(p))
                && !ends_at.keys().any(|&p| w.passes(p))
                && !wires.iter().any(|o| o.passes(fixed));
            let push = match at_corner[..] {
                [(k, ke)] if free && wires[k].is_bus == w.is_bus && !wires[k].moved[ke] => {
                    let far = wires[k].ends[1 - ke];
                    let runs_across = if level { far.x == fixed.x } else { far.y == fixed.y };
                    (runs_across && far != fixed).then_some((k, ke))
                }
                _ => None,
            };
            if let Some((k, ke)) = push {
                let line = w.ends;
                wires[i].new[1 - e] = fixed + across;
                wires[i].moved[1 - e] = true;
                wires[k].new[ke] = fixed + across;
                wires[k].moved[ke] = true;
                loose.retain(|&(n, at)| {
                    let goes = on_segment(line, at);
                    if goes {
                        shifts.push((n, across));
                    }
                    !goes
                });
            } else {
                let corner = if level { pt(end.x, fixed.y) } else { pt(fixed.x, end.y) };
                let node = w.node;
                if corner != fixed {
                    wires[i].new[e] = corner;
                    added.push((Some(node), [corner, end]));
                }
            }
        }

        let motion = Motion::slide(by);
        for f in found {
            match f.owner {
                Some(owner) => self.move_part(f.node, owner, &motion)?,
                None => self.move_item(f.node, &motion)?,
            }
        }
        for n in entries {
            self.move_item(n, &motion)?;
        }
        for (n, by) in shifts {
            self.move_item(n, &Motion::slide(by))?;
        }
        for (model, [a, b]) in added {
            if a == b {
                continue;
            }
            match model {
                Some(model) => {
                    let doc = &mut self.page.doc;
                    let copy = doc.copy(model);
                    renew_ids(doc, copy, &mut HashMap::new());
                    doc.insert_after(model, copy);
                    set_ends(doc, copy, a, b);
                }
                None => {
                    self.add_wire(&[a, b], false)?;
                }
            }
        }
        for w in &wires {
            if w.new[0] == w.new[1] && w.moved != [false; 2] {
                self.delete(&[w.node])?;
            } else if w.new != w.ends {
                set_ends(&mut self.page.doc, w.node, w.new[0], w.new[1]);
            }
        }
        Ok(())
    }

    /// Sheet pins that move by themselves, and where they end up.
    fn moving_sheet_pins(&mut self, nodes: &[NodeId], by: Pt) -> HashMap<Pt, Pt> {
        let mut all = HashMap::new();
        for sheet in self.page.sheets.clone() {
            if nodes.contains(&sheet.node) {
                continue;
            }
            for pin in sheet.pins.iter().filter(|p| nodes.contains(&p.node)) {
                let to = self.pin_target(pin.node, sheet.node, by).unwrap_or(pin.at + by);
                all.insert(pin.at, to);
            }
        }
        all
    }
}
