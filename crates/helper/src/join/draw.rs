//! Draws an interface: with wires where that stays clear, else with names on both ends.

use super::{End, Link, NEAR, Wire};
use crate::place::{Plan, Thing, Tip, carry_out, tip_box};
use crate::room::{Room, STEP, Shape};
use ecad_edit::EditError;
use ecad_geom::{Pt, pt};
use ecad_schematic::{Design, Item, LabelKind, Nets};
use std::collections::{BTreeMap, BTreeSet};

/// The end of a pin.
#[derive(Clone, Copy)]
struct Spot {
    part: usize,
    index: usize,
    sheet: usize,
    net: Option<usize>,
    at: Pt,
    /// Away from the chip.
    out: Pt,
}

fn spot(design: &Design, nets: &Nets, end: &End) -> Option<Spot> {
    let part = design.parts.get(end.part)?;
    let placed = design.pin(part, end.index)?;
    let (x, y) = [(-1, 0), (0, 1), (1, 0), (0, -1)][usize::from(placed.pin.angle / 90 % 4)];
    let own = Item::Pin { part: end.part as u32, pin: end.index as u32 };
    Some(Spot {
        part: end.part,
        index: end.index,
        sheet: part.sheet,
        net: nets.all.iter().position(|n| n.items.iter().any(|(_, i)| *i == own)),
        at: placed.at,
        out: design.symbol(part).turn.apply(pt(x, y)),
    })
}

/// The labels of a net: the sheet, the kind and the name.
fn labels(design: &Design, nets: &Nets, net: Option<usize>) -> Vec<(usize, LabelKind, String)> {
    let items = net.into_iter().flat_map(|n| &nets.all[n].items);
    let found = items.filter_map(|(sheet, i)| match i {
        Item::Label(l) => {
            let l = &design.page(*sheet).labels[*l as usize];
            Some((*sheet, l.kind, l.text.clone()))
        }
        _ => None,
    });
    found.filter(|l| matches!(l.1, LabelKind::Local | LabelKind::Global)).collect()
}

/// The ways from one pin to another with at most two corners.
fn ways(a: Spot, b: Spot) -> Vec<Vec<Pt>> {
    let mut out = Vec::new();
    let level = |s: &Spot| s.out.y == 0;
    if a.at.x == b.at.x || a.at.y == b.at.y {
        out.push(vec![a.at, b.at]);
    }
    let steps = |from: i32, to: i32| {
        let (low, high) = (from.min(to), from.max(to));
        (1..).map(move |k| low + k * STEP).take_while(move |v| *v < high)
    };
    match (level(&a), level(&b)) {
        (true, true) => {
            for x in steps(a.at.x, b.at.x) {
                out.push(vec![a.at, pt(x, a.at.y), pt(x, b.at.y), b.at]);
            }
        }
        (false, false) => {
            for y in steps(a.at.y, b.at.y) {
                out.push(vec![a.at, pt(a.at.x, y), pt(b.at.x, y), b.at]);
            }
        }
        (true, false) => out.push(vec![a.at, pt(b.at.x, a.at.y), b.at]),
        (false, true) => out.push(vec![a.at, pt(a.at.x, b.at.y), b.at]),
    }
    // Wires leave a pin away from the chip.
    let leaves = |s: &Spot, to: Pt| {
        let d = to - s.at;
        d.x.signum() == s.out.x && d.y.signum() == s.out.y
    };
    out.retain(|w| leaves(&a, w[1]) && leaves(&b, w[w.len() - 2]));
    out
}

/// Wires for all of them, or nothing if that would be a tangle.
fn wired(design: &Design, all: &[(Spot, Spot)]) -> Option<Vec<Vec<Pt>>> {
    let sheet = all.first()?.0.sheet;
    let far = |a: Pt, b: Pt| (a.x - b.x).abs() + (a.y - b.y).abs();
    if all.iter().any(|(a, b)| a.sheet != sheet || b.sheet != sheet || far(a.at, b.at) > NEAR) {
        return None;
    }
    let mut room = Room::new(design, sheet);
    let mut out = Vec::new();
    let mut sum = 0;
    // From the shortest to the longest.
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by_key(|&i| (all[i].0.at.y - all[i].1.at.y).abs());
    for i in order {
        let (a, b) = all[i];
        let tried = ways(a, b).into_iter().filter_map(|w| {
            let lines = w.windows(2).map(|l| [l[0], l[1]]).collect();
            let shape = Shape { boxes: Vec::new(), lines, anchors: vec![a.at, b.at] };
            let cost = room.cost(&shape)? + 2 * w.len() as u32;
            Some((cost, w, shape))
        });
        let (cost, way, shape) = tried.min_by_key(|t| t.0)?;
        sum += cost;
        room.take(&shape);
        out.push(way);
    }
    (sum <= 12 * all.len() as u32).then_some(out)
}

/// What a net between two chips is called.
fn name(
    design: &Design,
    nets: &Nets,
    link: &Link,
    wire: &Wire,
    taken: &BTreeSet<String>,
) -> String {
    let base = format!("{}_{}", link.name, wire.signal);
    let base = if wire.signal == "CS" { format!("{base}_{}", wire.to.reference) } else { base };
    let is_free = |n: &String| {
        !taken.contains(n)
            && !nets.all.iter().any(|o| o.name.rsplit('/').next() == Some(n))
            && !design.pages.iter().any(|(_, p)| p.labels.iter().any(|l| l.text == *n))
    };
    let more = (2..).map(|k| format!("{base}_{k}"));
    std::iter::once(base.clone()).chain(more).find(is_free).unwrap_or_default()
}

/// Connects two chips as a link says, in one step that can be undone. Nothing else changes: if other
/// nets would, nothing is drawn.
pub fn connect(design: &mut Design, link: &Link) -> Result<(), EditError> {
    let nets = Nets::new(design);
    let new: Vec<&Wire> = link.wires.iter().filter(|w| !w.is_there).collect();
    let spots: Vec<(Spot, Spot)> = new
        .iter()
        .filter_map(|w| Some((spot(design, &nets, &w.from)?, spot(design, &nets, &w.to)?)))
        .collect();
    if spots.len() != new.len() {
        return Err(EditError::Stopped);
    }
    if new.is_empty() {
        return Ok(());
    }
    let joins: Vec<Vec<(usize, usize)>> =
        spots.iter().map(|(a, b)| vec![(a.part, a.index), (b.part, b.index)]).collect();
    let mut things: BTreeMap<usize, Vec<Thing>> = BTreeMap::new();
    // Pins with wires or names on them go on with those.
    let is_bare = |s: &Spot| s.net.is_none_or(|n| nets.all[n].items.len() == 1);
    let ways = if spots.iter().all(|(a, b)| is_bare(a) && is_bare(b)) {
        wired(design, &spots)
    } else {
        None
    };
    if let Some(ways) = ways {
        things.entry(spots[0].0.sheet).or_default().extend(ways.into_iter().map(Thing::Wire));
    } else {
        let mut taken = BTreeSet::new();
        // Both rows of a socket for USB-C go to one pin, so they get one name.
        let mut given: BTreeMap<(usize, usize), Tip> = BTreeMap::new();
        for (wire, (a, b)) in new.iter().zip(&spots) {
            let mut known = labels(design, &nets, a.net);
            known.extend(labels(design, &nets, b.net));
            let apart = a.sheet != b.sheet;
            let global = known.iter().find(|l| l.1 == LabelKind::Global);
            let local = known.iter().find(|l| l.1 == LabelKind::Local);
            let same = [a, b].iter().find_map(|s| given.get(&(s.part, s.index)).cloned());
            let tip = same.unwrap_or_else(|| match (global, local) {
                (Some(l), _) => Tip::Label(LabelKind::Global, l.2.clone()),
                (None, Some(l)) if !apart => Tip::Label(LabelKind::Local, l.2.clone()),
                _ => {
                    let new = name(design, &nets, link, wire, &taken);
                    Tip::Label(if apart { LabelKind::Global } else { LabelKind::Local }, new)
                }
            });
            let Tip::Label(kind, text) = &tip else { continue };
            taken.insert(text.clone());
            for s in [a, b] {
                if given.insert((s.part, s.index), tip.clone()).is_some() {
                    continue;
                }
                let there = labels(design, &nets, s.net);
                if there.iter().any(|l| {
                    l.1 == *kind && l.2 == *text && (l.0 == s.sheet || *kind == LabelKind::Global)
                }) {
                    continue;
                }
                things.entry(s.sheet).or_default().push(Thing::Tip {
                    tip: tip.clone(),
                    at: s.at,
                    out: s.out,
                    ground: false,
                });
            }
        }
        spread(design, &mut things);
    }
    let mut plans: Vec<Plan> = things
        .into_iter()
        .map(|(sheet, things)| Plan { sheet, things, joins: Vec::new() })
        .collect();
    if let Some(first) = plans.first_mut() {
        first.joins = joins;
    }
    carry_out(design, &format!("Connect {}", link.name), &nets, &plans).map(|_| ())
}

/// Moves labels out on a short wire where they would cover something at the pin.
fn spread(design: &Design, things: &mut BTreeMap<usize, Vec<Thing>>) {
    for (sheet, all) in things {
        let mut room = Room::new(design, *sheet);
        let mut wires = Vec::new();
        for t in all.iter_mut() {
            let Thing::Tip { tip, at, out, .. } = t else { continue };
            let from = *at;
            let shape = |k: i32| {
                let end = from + pt(out.x * k * STEP, out.y * k * STEP);
                let lines = if k == 0 { Vec::new() } else { vec![[from, end]] };
                Shape { boxes: vec![tip_box(tip, end, *out)], lines, anchors: vec![from] }
            };
            let best = (0..=12).filter_map(|k| Some((room.cost(&shape(k))? + k as u32, k))).min();
            let k = best.map_or(0, |b| b.1);
            room.take(&shape(k));
            if k > 0 {
                *at = from + pt(out.x * k * STEP, out.y * k * STEP);
                wires.push(Thing::Wire(vec![from, *at]));
            }
        }
        all.extend(wires);
    }
}
