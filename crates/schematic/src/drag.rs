//! Moves items together with the wires at their ends.

use crate::bends::{Nets, Taken};
use crate::design::PlacedPin;
use crate::edit::Edit;
use crate::model::*;
use crate::motion::{Motion, set_ends};
use ecad_edit::{EditError, renew_ids};
use ecad_geom::{Pt, format_mm, pt};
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
        on_inside(self.ends, p)
    }

    /// The end that moves, if the other one does not.
    fn one_moved(&self) -> Option<usize> {
        match self.moved {
            [true, false] => Some(0),
            [false, true] => Some(1),
            _ => None,
        }
    }
}

/// Whether `p` is on a line, but not at an end.
pub(crate) fn on_inside(line: [Pt; 2], p: Pt) -> bool {
    on_segment(line, p) && !line.contains(&p)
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
    /// ones stay straight: they push the corner at their other end along, or get new corners
    /// where they touch no other net. Short wires from a pin to a label go along whole.
    pub fn drag(&mut self, nodes: &[NodeId], by: Pt) -> Result<(), EditError> {
        self.page.read();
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
        let mut pins: HashSet<Pt> = moving_pins.keys().copied().collect();
        let holders = page.symbols.iter().map(|s| s.node).chain(page.sheets.iter().map(|s| s.node));
        for n in holders.chain(page.bus_entries.iter().map(|e| e.node)) {
            let to = if moving.contains(&n) { &mut pins } else { &mut held };
            to.extend(points.get(&n).into_iter().flatten());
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
        let mut kept: Vec<(Option<NodeId>, [Pt; 2])> = Vec::new();
        let mut new_dots: Vec<Pt> = Vec::new();
        let going: Vec<([Pt; 2], NodeId)> = page
            .lines
            .iter()
            .filter(|l| moving.contains(&l.node))
            .map(|l| ([l.from, l.to], l.node))
            .collect();
        let mut from_in_order: Vec<Pt> = from.iter().copied().collect();
        from_in_order.sort_unstable_by_key(|p| (p.y * by.y.signum(), p.x * by.x.signum()));
        for p in from_in_order {
            for &(i, e) in ends_at.get(&p).into_iter().flatten() {
                wires[i].new[e] = target(p);
                wires[i].moved[e] = true;
            }
            let crossing = wires.iter().find(|w| w.passes(p));
            // A label joins crossing wires as a junction does.
            let dots = page.junctions.iter().map(|j| (j.node, j.at));
            let has_dot = dots
                .chain(page.labels.iter().map(|l| (l.node, l.at)))
                .any(|(n, at)| at == p && !moving.contains(&n));
            let stays = held.contains(&p) || (has_dot && crossing.is_some());
            if stays {
                // A new wire looks like the one it goes on from.
                let model = crossing
                    .or_else(|| ends_at.get(&p).map(|e| &wires[e[0].0]))
                    .map(|w| w.node)
                    .or_else(|| going.iter().find(|(l, _)| on_segment(*l, p)).map(|(_, n)| *n));
                kept.push((model, [p, target(p)]));
                // The piece may lie on the wire that stays, and only cross the one that moves.
                if has_dot && going.iter().any(|(l, _)| on_inside(*l, p)) {
                    new_dots.push(target(p));
                }
            }
            loose.retain(|&(n, at)| {
                let goes = at == p && !stays;
                if goes {
                    shifts.push((n, target(p) - p));
                }
                !goes
            });
        }

        // A wire from a pin to a free end goes along whole, with its labels. So does a corner
        // between two wires that both go along.
        let is_free = |w: &Wire| {
            !held.iter().any(|&p| on_segment(w.ends, p)) && !ends_at.keys().any(|&p| w.passes(p))
        };
        let mut whole: Vec<(Vec<usize>, Pt)> = Vec::new();
        for (i, w) in wires.iter().enumerate() {
            let Some(e) = w.one_moved() else { continue };
            let (start, fixed, by) = (w.ends[e], w.ends[1 - e], w.new[e] - w.ends[e]);
            let crossed = || page.lines.iter().any(|l| on_inside([l.from, l.to], fixed));
            if start == fixed || from.contains(&fixed) || !is_free(w) || crossed() {
                continue;
            }
            match ends_at[&fixed][..] {
                [_] if pins.contains(&start) => whole.push((vec![i], by)),
                [(a, _), (b, be)] if a == i => {
                    let o = &wires[b];
                    let same = o.one_moved() == Some(1 - be)
                        && o.new[1 - be] - o.ends[1 - be] == by
                        && is_free(o);
                    if same {
                        whole.push((vec![a, b], by));
                    }
                }
                _ => {}
            }
        }
        // They have to bend if they would come to lie on something that stays.
        loop {
            let lines = || whole.iter().flat_map(|(all, _)| all).map(|&i| &wires[i]);
            let go: HashSet<Pt> = lines().flat_map(|w| w.ends).collect();
            let stay: Vec<Pt> =
                ends_at.keys().filter(|p| !from.contains(p)).chain(&held).copied().collect();
            let blocked = |w: &Wire, by: Pt| {
                let new = w.ends.map(|p| p + by);
                // A label connects where wires would only cross.
                let marks = loose.iter().filter(|(_, at)| on_segment(w.ends, *at));
                let joins: Vec<Pt> = marks.map(|(_, at)| *at + by).chain(new).collect();
                let ends = |o: &Wire| joins.iter().any(|&p| on_segment(o.new, p));
                stay.iter().any(|&p| !go.contains(&p) && on_segment(new, p))
                    || wires.iter().any(|o| !o.ends.iter().any(|p| go.contains(p)) && ends(o))
            };
            let before = whole.len();
            let clear: Vec<bool> = whole
                .iter()
                .map(|(all, by)| !all.iter().any(|&i| blocked(&wires[i], *by)))
                .collect();
            let mut clear = clear.into_iter();
            whole.retain(|_| clear.next().unwrap());
            if whole.len() == before {
                break;
            }
        }
        for (i, by) in whole.into_iter().flat_map(|(all, by)| all.into_iter().map(move |i| (i, by)))
        {
            let line = wires[i].ends;
            wires[i].new = line.map(|p| p + by);
            wires[i].moved = [true; 2];
            let going = loose.extract_if(.., |(_, at)| on_segment(line, *at));
            shifts.extend(going.map(|(n, _)| (n, by)));
        }

        // What has its place already, so that the wires with new corners can keep away from it.
        let places = held.iter().chain(&from).copied().chain(loose.iter().map(|(_, p)| *p));
        let lines: Vec<[Pt; 2]> = page.lines.iter().map(|l| [l.from, l.to]).collect();
        let bends = |w: &Wire| {
            let Some(e) = w.one_moved() else { return false };
            let ([a, b], end) = (w.ends, w.new[e]);
            (a.y == b.y && end.y != a.y) || (a.x == b.x && end.x != a.x)
        };
        let mut order: Vec<usize> = (0..wires.len()).filter(|&i| bends(&wires[i])).collect();
        let longer = wires.iter().any(|w| w.one_moved().is_some() && !bends(w));
        // The first ones have their corner closest to what moves, the others behind them.
        order.sort_by_key(|&i| {
            let ([a, b], by) = (wires[i].ends, by);
            if a.y == b.y { a.y * by.y.signum() } else { a.x * by.x.signum() }
        });
        let mut taken = Taken::default();
        let is_easy = order.is_empty() && kept.is_empty() && !longer;
        let mut nets = match is_easy {
            true => Nets::new(&[], [].into_iter()),
            false => Nets::new(&lines, places),
        };
        // Straight wires that would run into something when they get longer.
        let mut blocked: HashSet<usize> = HashSet::new();
        if !is_easy {
            for &[a, b] in going.iter().map(|(l, _)| l) {
                taken.line(nets.of(a), [a + by, b + by]);
            }
            for w in wires.iter().filter(|w| !bends(w)) {
                taken.line(nets.of(w.ends[0]), w.new);
            }
            for &p in &held {
                taken.place(nets.of(p), p);
            }
            for &p in &from {
                taken.place(nets.of(p), target(p));
            }
            // A label connects all wires that cross where it is.
            let marks = page.junctions.iter().chain(&page.no_connects).map(|m| (m.node, m.at));
            let at: HashMap<NodeId, Pt> =
                page.labels.iter().map(|l| (l.node, l.at)).chain(marks).collect();
            for (n, by) in &shifts {
                taken.place(nets.of(at[n]), at[n] + *by);
            }
            for &(_, at) in &loose {
                if !order.iter().any(|&i| on_segment(wires[i].ends, at)) {
                    taken.place(nets.of(at), at);
                }
            }
        }

        if longer {
            for (i, w) in wires.iter().enumerate() {
                if w.one_moved().is_some()
                    && !bends(w)
                    && !taken.is_free(nets.of(w.ends[0]), &w.new)
                {
                    blocked.insert(i);
                }
            }
            for &i in &blocked {
                taken.forget(wires[i].new);
            }
            let mut first: Vec<usize> = blocked.iter().copied().collect();
            first.sort_unstable();
            order.splice(0..0, first);
        }

        // Labels stay on wires that get shorter.
        let straight = wires.iter().enumerate().filter(|(i, w)| !bends(w) && !blocked.contains(i));
        for (_, w) in straight {
            let Some(e) = w.one_moved() else { continue };
            for (n, at) in loose.extract_if(.., |(_, p)| w.passes(*p) && !on_segment(w.new, *p)) {
                shifts.push((n, w.new[e] - at));
            }
        }

        for &i in &order {
            let w = &wires[i];
            // Another wire may have pushed this one already.
            let Some(e) = w.one_moved() else { continue };
            let (start, end, fixed) = (w.ends[e], w.new[e], w.ends[1 - e]);
            let level = start.y == fixed.y;
            let upright = start.x == fixed.x;
            let across = match (level, upright) {
                (true, false) => pt(0, end.y - start.y),
                (false, true) => pt(end.x - start.x, 0),
                _ => continue,
            };
            if across == Pt::default() && !blocked.contains(&i) {
                continue;
            }
            let net = nets.of(start);
            // The whole wire can go along if all that hangs on it is one that runs across.
            let at_corner: Vec<(usize, usize)> =
                ends_at[&fixed].iter().copied().filter(|&(k, _)| k != i).collect();
            let free = across != Pt::default()
                && !held.contains(&fixed)
                && !from.contains(&fixed)
                && !held.iter().any(|&p| w.passes(p))
                && !ends_at.keys().any(|&p| w.passes(p))
                && !wires.iter().any(|o| o.passes(fixed));
            let push = match at_corner[..] {
                [(k, ke)]
                    if free
                        && wires[k].is_bus == w.is_bus
                        && !wires[k].moved[ke]
                        && !order.contains(&k) =>
                {
                    let far = wires[k].ends[1 - ke];
                    let runs_across = if level { far.x == fixed.x } else { far.y == fixed.y };
                    let to = fixed + across;
                    let new = [to, wires[k].new[1 - ke]];
                    let clear = taken.is_free(net, &[end, to, new[1]])
                        && !ends_at.keys().any(|&p| wires[k].passes(p) && !on_segment(new, p));
                    (runs_across && far != fixed && clear).then_some((k, ke))
                }
                _ => None,
            };
            if let Some((k, ke)) = push {
                let (line, to) = (w.ends, fixed + across);
                wires[i].new[1 - e] = to;
                wires[i].moved[1 - e] = true;
                wires[k].new[ke] = to;
                wires[k].moved[ke] = true;
                taken.line(net, wires[i].new);
                taken.line(net, wires[k].new);
                loose.retain(|&(n, at)| {
                    let lost = || on_segment(wires[k].ends, at) && !on_segment(wires[k].new, at);
                    let by = match on_segment(line, at) {
                        true if on_segment(wires[i].new, at + across) => across,
                        true => end - at,
                        false if lost() => to - at,
                        false => return true,
                    };
                    taken.place(net, at + by);
                    shifts.push((n, by));
                    false
                });
            } else {
                // Wires that end on this one do not move, but labels can.
                let line = w.ends;
                let node = w.node;
                let stay: Vec<Pt> =
                    ends_at.keys().chain(&held).copied().filter(|&p| w.passes(p)).collect();
                let on = |way: &[Pt], p: Pt| way.windows(2).any(|w| on_segment([w[0], w[1]], p));
                let place = |way: &[Pt], at: Pt| match on(way, at) {
                    true => at,
                    false if on(way, at + across) => at + across,
                    false => end,
                };
                let labels: Vec<(NodeId, Pt)> =
                    loose.extract_if(.., |(_, at)| on_segment(line, *at)).collect();
                let way = taken.way(net, [fixed, end], level, false, |taken, way| {
                    stay.iter().all(|&p| on(way, p))
                        && labels.iter().all(|&(_, at)| taken.is_free(net, &[place(way, at); 2]))
                });
                // Or it stays where it is, and a new one goes on from its end.
                if way.is_none()
                    && let Some(more) = taken.way(net, [start, end], level, true, |_, _| true)
                {
                    wires[i].new = line;
                    taken.line(net, line);
                    added.extend(more.windows(2).map(|w| (Some(node), [w[0], w[1]])));
                    loose.extend(labels);
                    continue;
                }
                let way = way.unwrap_or_else(|| taken.bend(net, [fixed, end], level));
                wires[i].new[e] = way[1];
                added.extend(way.windows(2).skip(1).map(|w| (Some(node), [w[0], w[1]])));
                for (n, at) in labels {
                    let to = place(&way, at);
                    taken.place(net, to);
                    match to == at {
                        true => loose.push((n, at)),
                        false => shifts.push((n, to - at)),
                    }
                }
            }
        }
        for (model, [a, b]) in kept {
            let net = nets.of(a);
            let way = taken.way(net, [a, b], true, true, |_, _| true);
            let way = way.unwrap_or_else(|| taken.bend(net, [a, b], true));
            added.extend(way.windows(2).map(|w| (model, [w[0], w[1]])));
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
                Some(model) => self.copy_wire(model, a, b),
                None => {
                    self.add_wire(&[a, b], false)?;
                }
            }
        }
        for at in new_dots {
            let at = format!("(at {} {})", format_mm(at.x), format_mm(at.y));
            self.add(&format!("(junction {at} (diameter 0) (color 0 0 0 0))"))?;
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

    /// Adds a wire that looks like another one.
    pub(crate) fn copy_wire(&mut self, model: NodeId, from: Pt, to: Pt) {
        let doc = &mut self.page.doc;
        let copy = doc.copy(model);
        renew_ids(doc, copy, &mut HashMap::new());
        doc.insert_after(model, copy);
        set_ends(doc, copy, from, to);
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
