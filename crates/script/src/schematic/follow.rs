//! Parts move and turn with what is connected to them.

use super::*;
use ecad_schematic::{Mirror, Nets};

/// How a part goes from where it is to where it is wanted.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Go {
    pub by: Pt,
    /// Quarters to the left, around its own place, once it is there.
    pub quarters: u32,
    /// Before the turn.
    pub mirror: bool,
}

/// A wire to be drawn anew: from a pin to a place that stays, or to another pin of the part.
struct Line {
    pin: usize,
    to: Result<Pt, usize>,
}

/// Which pins and labels are connected: for each, the first one on the same net.
fn joints(nets: &Nets) -> HashMap<(usize, Item), (usize, Item)> {
    let mut all = HashMap::new();
    let key = |i: &(usize, Item)| match i.1 {
        Item::Pin { part, pin } => (0, i.0, part, pin),
        Item::SheetPin { sheet, pin } => (1, i.0, sheet, pin),
        Item::Label(l) => (2, i.0, l, 0),
        _ => (3, 0, 0, 0),
    };
    for n in &nets.all {
        let mine = || n.items.iter().filter(|i| key(i).0 < 3);
        let Some(first) = mine().min_by_key(|i| key(i)) else { continue };
        all.extend(mine().map(|i| (*i, *first)));
    }
    all
}

fn inside(l: [Pt; 2], p: Pt) -> bool {
    p != l[0] && p != l[1] && way::on(l, p)
}

impl SheetWorld<'_, '_> {
    /// Moves a part, and keeps what it is connected to.
    pub(super) fn go(&mut self, i: usize, go: Go) -> Result<(), Refusal> {
        if go == (Go { by: pt(0, 0), quarters: 0, mirror: false }) {
            return Ok(());
        }
        let before = joints(&self.joined()?.nets);
        let design = self.edit.design();
        let p = &design.parts[i];
        let (page, node, sheet) = (design.sheets[p.sheet].page, design.symbol(p).node, p.sheet);
        let name = p.reference.clone();
        self.untidy.insert(page);
        if go.quarters == 0 && !go.mirror {
            // As people drag it, if that joins nothing new.
            let mut trial = design.clone();
            let done = trial.edit(page, "", |e| {
                e.drag(&[node], go.by)?;
                e.tidy()
            });
            if done.is_ok() && joints(&Nets::new(&trial)) == before {
                return self.change(page).drag(&[node], go.by).map_err(failed);
            }
        }
        self.draw_again(i, sheet, go)?;
        if joints(&self.joined()?.nets) == before {
            return Ok(());
        }
        refuse(
            format!("{name} would be connected to something else there"),
            "choose another place, or delete its wires first and connect it again",
        )
    }

    /// Moves a part and draws its wires anew, each from its pin to the next pin, label or fork.
    fn draw_again(&mut self, i: usize, sheet: usize, go: Go) -> Result<(), Refusal> {
        let pins = self.pins_of(i);
        let design = self.edit.design();
        let (index, content) = (design.sheets[sheet].page, design.page(sheet));
        let part = &design.parts[i];
        let (node, at) = (design.symbol(part).node, design.symbol(part).at);
        let own = |p: Pt| pins.iter().position(|q| q.at == p);

        // What else is there, and what sits on the pins.
        let mut held: Vec<Pt> =
            content.junctions.iter().map(|j| j.at).filter(|&p| own(p).is_none()).collect();
        held.extend(content.sheets.iter().flat_map(|s| &s.pins).map(|p| p.at));
        held.extend(content.bus_entries.iter().flat_map(|e| [e.from, e.to]));
        let mut riders: Vec<(NodeId, usize, bool)> = Vec::new();
        for l in &content.labels {
            match own(l.at) {
                Some(k) => riders.push((l.node, k, true)),
                None => held.push(l.at),
            }
        }
        let marks = content.no_connects.iter().filter_map(|m| Some((m.node, own(m.at)?, false)));
        riders.extend(marks);
        let mut lines: Vec<Line> = Vec::new();
        for k in design.sheets[sheet].parts.clone().filter(|&k| k != i) {
            let theirs: Vec<Pt> = self.pins_of(k).iter().map(|p| p.at).collect();
            let other = &design.parts[k];
            match (other.reference.starts_with('#'), theirs.as_slice()) {
                (true, &[p]) if own(p).is_some() => {
                    riders.push((design.symbol(other).node, own(p).unwrap_or(0), true));
                }
                _ => {
                    // Pins that touch get a wire between them.
                    lines.extend(theirs.iter().filter_map(|&p| Some(Line { pin: own(p)?, to: Ok(p) })));
                    held.extend(theirs);
                }
            }
        }

        let wires: Vec<(NodeId, [Pt; 2])> =
            content.lines.iter().filter(|l| !l.is_bus).map(|l| (l.node, [l.from, l.to])).collect();
        let mut gone: Vec<NodeId> = Vec::new();
        let mut rest: Vec<[Pt; 2]> = Vec::new();
        for (k, pin) in pins.iter().enumerate() {
            // Pins that stand on each other have one wire between them.
            if own(pin.at) != Some(k) {
                continue;
            }
            for (first, ends) in wires.iter().filter(|(_, l)| l.contains(&pin.at)) {
                if gone.contains(first) {
                    continue;
                }
                let (mut wire, mut ends, mut from) = (*first, *ends, pin.at);
                let to = loop {
                    gone.push(wire);
                    let to = if ends[0] == from { ends[1] } else { ends[0] };
                    let stop = held.iter().copied().filter(|&p| inside(ends, p));
                    if let Some(stop) = stop.min_by_key(|&p| (p - from).vec().length() as i64) {
                        rest.push([stop, to]);
                        break Ok(stop);
                    }
                    if let Some(other) = own(to) {
                        break Err(other);
                    }
                    let next: Vec<_> = wires.iter().filter(|(n, l)| *n != wire && l.contains(&to)).collect();
                    match next.as_slice() {
                        [(n, l)] if !held.contains(&to) && !gone.contains(n) => {
                            (wire, ends, from) = (*n, *l, to);
                        }
                        _ => break Ok(to),
                    }
                };
                lines.push(Line { pin: k, to });
            }
        }

        // Everything goes to its new place.
        let old: Vec<Pt> = pins.iter().map(|p| p.at).collect();
        let mut e = self.change(index);
        e.delete(&gone).map_err(failed)?;
        for [a, b] in rest {
            e.add_wire(&[a, b], false).map_err(failed)?;
        }
        e.translate(&[node], go.by).map_err(failed)?;
        if go.mirror {
            e.mirror(&[node], at + go.by, Mirror::LeftRight).map_err(failed)?;
        }
        for _ in 0..go.quarters {
            e.rotate(&[node], at + go.by, true).map_err(failed)?;
        }
        let ways: Vec<Pt> = pins.iter().map(|p| p.out).collect();
        if go.mirror || go.quarters != 0 {
            let turned = riders.iter().filter(|r| r.2).map(|r| r.0).chain([node]);
            self.turned.entry(index).or_default().extend(turned);
        }
        self.design();
        let pins = self.pins_of(i);
        let turns = |k: usize| {
            let left = |p: Pt| pt(p.y, -p.x);
            let mut way = ways[k];
            (0..4).find(|_| {
                let done = way == pins[k].out;
                way = left(way);
                done
            })
        };
        for (rider, k, turning) in riders {
            let mut e = self.change(index);
            e.translate(&[rider], pins[k].at - old[k]).map_err(failed)?;
            for _ in 0..if turning { turns(k).unwrap_or(0) } else { 0 } {
                e.rotate(&[rider], pins[k].at, true).map_err(failed)?;
            }
        }

        // Short ones first, as they have the least choice.
        let end = |l: &Line| match l.to {
            Ok(p) => p,
            Err(k) => pins[k].at,
        };
        lines.sort_by_key(|l| (pins[l.pin].at - end(l)).vec().length() as i64);
        for l in lines {
            let to = end(&l);
            if to == pins[l.pin].at {
                continue;
            }
            self.design();
            let there = self.edit.design().sheets[sheet].parts.clone();
            let out = there.flat_map(|k| self.pins_of(k)).find(|p| p.at == to).map(|p| p.out);
            let start = (pins[l.pin].at, Some(pins[l.pin].out));
            let Some(way) = way::find(self.edit.design(), sheet, start, (to, out)) else {
                let grid = self.grid(sheet);
                return refuse(
                    format!(
                        "there is no free way for the wire from {} to {}",
                        grid.shown(start.0),
                        grid.shown(to)
                    ),
                    "choose another place",
                );
            };
            self.change(index).add_wire(&way, false).map_err(failed)?;
        }
        Ok(())
    }
}
