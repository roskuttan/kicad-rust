//! Whether holes can be made in the stack of the board: laser holes through one soft layer, on top
//! of each other only if they are filled, and no hole too deep for its width.

use crate::Kind;
use crate::report::Report;
use crate::site::Site;
use crate::sizes::is_ignored;
use ecad_board::{Layer, PadKind, Via, ViaKind};
use ecad_finding::Finding;
use ecad_geom::{Nm, Rect, parse_mm};
use ecad_rules::{self as rules, Item};
use ecad_sexpr::NodeId;
use ecad_shape::{Level, Stack, Tree};
use std::collections::HashSet;

pub(crate) fn microvias(site: &Site) -> Vec<Finding<Kind>> {
    let mut report = Report::new(site);
    let stack = Stack::new(site.board);
    for via in site.board.vias.iter().filter(|v| v.kind == ViaKind::Micro) {
        let Some(span) = span(&stack, via) else { continue };
        let between = || stack.levels[span.0 + 1..span.1].iter().filter(|l| l.layer.is_none());
        let [top, bottom] = [via.top, via.bottom].map(Layer::name);
        let mut tell = |kind, message: String| {
            if let Some(f) = report.add(kind, None, "", via.position, Some(first_layer(via)), &[Item::Via(via)]) {
                f.message = message;
            }
        };
        if between().any(|l| l.is_core) {
            let message = format!("The stackup gives the dielectric between {top} and {bottom} as core");
            tell(Kind::MicroviaCrossesCore, message);
        }
        let count = between().count();
        if count > 1 {
            let message = format!("The stackup gives {count} dielectrics between {top} and {bottom}");
            tell(Kind::MicroviaSpansDielectrics, message);
        }
    }
    columns(site, &mut report);
    generators(site, &mut report);
    report.found
}

/// The layer that stands for a via.
fn first_layer(via: &Via) -> Layer {
    if via.kind == ViaKind::Through { Layer::F_CU } else { via.top }
}

/// The first and the last copper of a via in the stack.
fn span(stack: &Stack, via: &Via) -> Option<(usize, usize)> {
    let is_end = |l: &Level| l.layer.is_some_and(|l| l == via.top || l == via.bottom);
    let (first, last) = (stack.levels.iter().position(is_end)?, stack.levels.iter().rposition(is_end)?);
    (first < last).then_some((first, last))
}

/// Laser holes that stand on others.
fn columns<'a>(site: &Site<'a>, report: &mut Report<'_, 'a>) {
    let depth = |l: Layer| if site.copper.contains(l) { l.copper_depth() } else { None };
    let ends = |v: &Via| {
        let (a, b) = (depth(v.top)?, depth(v.bottom)?);
        (a != b).then_some((a.min(b), a.max(b)))
    };
    let vias = site.board.vias.iter().filter(|v| v.kind == ViaKind::Micro);
    let vias: Vec<(&Via, (u32, u32), Nm)> =
        vias.filter_map(|v| Some((v, ends(v)?, v.drill))).collect();
    let boxes: Vec<Rect> = vias.iter().map(|v| Rect::of([v.0.position]).grown(v.2 / 2 + 1)).collect();
    let tree = Tree::new(&boxes);
    let below = |i: usize| {
        let (via, (_, lower), drill) = vias[i];
        let lands_on = |&j: &usize| {
            let (other, (upper, _), other_drill) = vias[j];
            let reach = (drill as f64 + other_drill as f64) / 2.0;
            j != i && upper == lower && (other.position - via.position).vec().length() <= reach
        };
        tree.find(&boxes[i]).into_iter().find(lands_on)
    };
    let under: Vec<Option<usize>> = (0..vias.len()).map(below).collect();
    let carried: HashSet<usize> = under.iter().flatten().copied().collect();
    let mut taken = HashSet::new();
    for i in (0..vias.len()).filter(|i| !carried.contains(i)) {
        let steps = std::iter::successors(Some(i), |&i| under[i]);
        let mut column: Vec<&Via> = Vec::new();
        let mut is_stacked = false;
        for step in steps {
            if !taken.insert(step) {
                is_stacked = true;
                break;
            }
            column.push(vias[step].0);
        }
        if column.len() > 1 || is_stacked {
            self::column(site, report, &column);
        }
    }
}

fn column<'a>(site: &Site<'a>, report: &mut Report<'_, 'a>, column: &[&'a Via]) {
    let (top, count) = (column[0], column.len());
    let item = Item::Via(top);
    let limit = site.check.eval(rules::Kind::MicroviaStackDepth, item, None, Some(first_layer(top)));
    if let Some(limit) = limit
        && let Some(most) = limit.range.max.filter(|&m| count as Nm > m)
        && let Some(f) = report.add(
            Kind::MicroviaStackDepth,
            Some(&limit),
            "",
            top.position,
            Some(first_layer(top)),
            &[item],
        )
    {
        f.message = format!("Stack is {count} hops deep, limit is {most}");
    }
    for via in column.iter().filter(|v| !is_filled(site, v)) {
        let layer = Some(first_layer(via));
        report.add(Kind::MicroviaStackNotFilled, None, "", via.position, layer, &[Item::Via(via)]);
    }
}

/// Whether a via's hole is filled. It can say so itself, else the board does.
fn is_filled(site: &Site, via: &Via) -> bool {
    let doc = &site.board.doc;
    let filling = |n: NodeId| {
        let value = doc.arg(doc.find(n, "filling")?, 0)?;
        match doc.raw(value) {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        }
    };
    // Older boards knew nothing about it.
    let old = (site.board.version < 20250228).then_some(false);
    let of_board = || doc.find(doc.root(), "setup").and_then(filling).unwrap_or(false);
    filling(via.node).or(old).unwrap_or_else(of_board)
}

/// Stacks of laser holes that were made in one go, but do not reach from their first to their last
/// layer in single steps any more.
fn generators<'a>(site: &Site<'a>, report: &mut Report<'_, 'a>) {
    let doc = &site.board.doc;
    for (kind, node) in &site.board.others {
        let word = |name| Some(doc.text(doc.arg(doc.find(*node, name)?, 0)?).into_owned());
        if kind != "generated" || word("type").as_deref() != Some("via_stack") {
            continue;
        }
        let members: HashSet<String> = doc
            .find(*node, "members")
            .map(|m| doc.args(m).map(|a| doc.text(a).to_ascii_lowercase()).collect())
            .unwrap_or_default();
        let vias = site.board.vias.iter().filter(|v| v.kind == ViaKind::Micro);
        let vias: Vec<&Via> = vias.filter(|v| members.contains(&site.id(Item::Via(v)))).collect();
        if vias.is_empty() {
            continue;
        }
        let end = |name, other| word(name).and_then(|l| Layer::from_name(&l)).unwrap_or(other);
        let ends = (end("start_layer", Layer::F_CU), end("end_layer", Layer::B_CU));
        let is_whole = || {
            let step = |l: Layer| site.copper_place(l);
            let (a, b) = (step(ends.0)?, step(ends.1)?);
            let (first, last) = (a.min(b), a.max(b));
            let mut covered = HashSet::new();
            for v in &vias {
                let (a, b) = (step(v.top)?, step(v.bottom)?);
                let upper = a.min(b);
                let is_step = a.abs_diff(b) == 1 && upper >= first && a.max(b) <= last;
                if !is_step || !covered.insert(upper) {
                    return None;
                }
            }
            (first < last && covered.len() == last - first).then_some(())
        };
        if is_whole().is_none() {
            let numbers = |n: NodeId| {
                let number = |i| parse_mm(doc.raw(doc.arg(n, i)?));
                Some(ecad_geom::pt(number(0)?, number(1)?))
            };
            let origin = doc.find(*node, "origin").and_then(|o| numbers(doc.find(o, "xy")?));
            let layer = word("layer").and_then(|l| Layer::from_name(&l));
            let item = Item::Other(None, kind, *node);
            report.add(Kind::MalformedMicroviaStackSpan, None, "", origin.unwrap_or_default(), layer, &[item]);
        }
    }
}

/// Holes that are too deep for their width to be plated well.
pub(crate) fn aspect_ratios(site: &Site) -> Vec<Finding<Kind>> {
    if !site.rules.has(rules::Kind::HoleAspectRatio) {
        return Vec::new();
    }
    let stack = Stack::new(site.board);
    let depth = |levels: &[Level]| levels.iter().map(|l| l.thickness as i64).sum::<i64>();
    let mut holes = Vec::new();
    for via in &site.board.vias {
        let drill = via.drill;
        let Some((first, last)) = span(&stack, via).filter(|_| drill > 0) else { continue };
        let is_outer = |i: usize| stack.levels[i].layer.is_some_and(Layer::is_outer_copper);
        let from_back = is_outer(last) && !is_outer(first);
        let (near, far) = if from_back { (last, first) } else { (first, last) };
        // A laser stops at the copper it meets, and so does a drill that starts on one side only.
        let is_blind = via.kind == ViaKind::Micro || is_outer(first) != is_outer(last);
        let thickness = |i: usize| stack.levels[i].thickness as i64;
        let depth = depth(&stack.levels[first + 1..last]) + thickness(near) + if is_blind { 0 } else { thickness(far) };
        holes.push((Item::Via(via), depth, drill, via.position, first_layer(via)));
    }
    let depth = depth(&stack.levels);
    for item in site.pads() {
        let Item::Pad(_, p) = item else { continue };
        let Some(drill) = p.drill.as_ref().filter(|_| p.kind == PadKind::ThroughHole) else { continue };
        let drill = drill.size.x.min(drill.size.y);
        if drill > 0 {
            let layer = p.layers.iter().next().unwrap_or(Layer::F_CU);
            holes.push((item, depth, drill, p.position, layer));
        }
    }
    site.each(&holes, |report, &(item, depth, drill, at, layer)| {
        let Some(limit) = site.check.eval(rules::Kind::HoleAspectRatio, item, None, None) else { return };
        let Some(most) = limit.range.max.filter(|&m| m > 0 && !is_ignored(&limit)) else { return };
        let (ratio, most) = (depth as f64 / drill as f64, most as f64 / 1000.0);
        if ratio <= most {
            return;
        }
        if let Some(f) = report.add(Kind::HoleAspectRatio, Some(&limit), "", at, Some(layer), &[item]) {
            f.message = format!("Aspect ratio {ratio:.2} exceeds the {most:.2} limit");
        }
    })
}
