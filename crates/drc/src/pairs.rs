//! Differential pairs: whether both tracks keep the right distance, and how far they run alone.

use crate::Kind;
use crate::describe::place;
use crate::numbers::Unit;
use crate::report::Report;
use crate::site::{EPSILON, Site, halfway};
use crate::sizes::is_ignored;
use ecad_board::{NetId, Track};
use ecad_finding::Finding;
use ecad_geom::Nm;
use ecad_poly::{Segment, length};
use ecad_rules::{self as rules, Item, Limit, Rule};
use ecad_shape::{ArcLine, Shape, nearest_points, side_by_side};
use std::collections::{BTreeMap, HashSet};

/// The tracks and vias of the positive and the negative net, in an order that does not change.
type Sides<'a> = [Vec<Item<'a>>; 2];

/// Two tracks of a pair that run side by side.
struct Couple<'a> {
    tracks: [&'a Track; 2],
    gap: i64,
    /// How far they do so.
    length: i64,
}

pub(crate) fn pairs(site: &Site) -> Vec<Finding<Kind>> {
    let has_gaps = site.rules.has(rules::Kind::PairGap);
    let has_lengths = site.rules.has(rules::Kind::MaxUncoupled);
    if !has_gaps && !has_lengths {
        return Vec::new();
    }
    let pairs = sides(site);
    let tuned = tuned(site);
    site.each(&pairs, |report, sides| {
        for (limit, items, alone) in alone(report, sides, &tuned) {
            uncoupled(report, &limit, alone, &items);
        }
    })
}

/// How far the tracks of a pair may run alone, and how far they do. None if no rule says so.
pub(crate) fn runs_alone(site: &Site, wanted: &[[NetId; 2]]) -> Vec<Option<(Nm, i64)>> {
    if wanted.is_empty() || !site.rules.has(rules::Kind::MaxUncoupled) {
        return vec![None; wanted.len()];
    }
    let (all, tuned) = (sides(site), tuned(site));
    let one = |nets: &[NetId; 2]| {
        let own = |s: &&Sides| s.iter().flatten().any(|i| i.net().is_some_and(|n| nets.contains(&n)));
        let found = alone(&mut Report::new(site), all.iter().find(own)?, &tuned);
        let limits = found.into_iter().filter_map(|(limit, _, alone)| Some((limit.range.max?, alone)));
        limits.min_by_key(|(max, alone)| i64::from(*max) - alone)
    };
    wanted.iter().map(one).collect()
}

fn sides<'a>(site: &Site<'a>) -> Vec<Sides<'a>> {
    let mut pairs: BTreeMap<[NetId; 2], Sides> = BTreeMap::new();
    for &item in &site.tracks {
        let Some(net) = item.net() else { continue };
        if let Some(nets) = site.rules.pair(net) {
            pairs.entry(nets).or_default()[usize::from(net == nets[1])].push(item);
        }
    }
    let mut pairs: Vec<Sides> = pairs.into_values().collect();
    pairs.iter_mut().flatten().for_each(|side| side.sort_by_cached_key(|i| site.id(*i)));
    pairs
}

/// The ids of everything in tuning patterns. How far apart those are says nothing.
fn tuned(site: &Site) -> HashSet<String> {
    let doc = &site.board.doc;
    let kind = |n| doc.find(n, "type").and_then(|t| doc.arg(t, 0)).map(|t| doc.text(t));
    let is_tuning = |n| kind(n).is_some_and(|k| k == "tuning_pattern");
    let made = site.board.others.iter().filter(|(kind, _)| matches!(&**kind, "generated" | "generator"));
    let members = made.filter(|m| is_tuning(m.1)).filter_map(|m| doc.find(m.1, "members"));
    members.flat_map(|m| doc.args(m)).map(|id| doc.text(id).to_ascii_lowercase()).collect()
}

/// Looks at the gaps of a pair. Gives how far its tracks run alone, for each rule about that and
/// what it is for.
fn alone<'a>(
    report: &mut Report<'_, 'a>,
    sides: &Sides<'a>,
    tuned: &HashSet<String>,
) -> Vec<(Limit<'a>, Sides<'a>, i64)> {
    let site = report.site;
    let plain = |side: &[Item<'a>]| -> Vec<&'a Track> {
        let tracks = side.iter().filter(|i| tuned.is_empty() || !tuned.contains(&site.id(**i)));
        tracks.filter_map(|i| if let Item::Track(t) = i { Some(*t) } else { None }).collect()
    };
    let plain = [plain(&sides[0]), plain(&sides[1])];
    let couples = couples(site, &plain);
    let is_good: Vec<bool> = couples.iter().map(|c| gap(report, c)).collect();

    // Each rule about lengths only counts the tracks that it applies to.
    let mut ruled: Vec<(Limit, Sides)> = Vec::new();
    let is_same = |a: &Limit, b: &Limit| a.rule.map(std::ptr::from_ref) == b.rule.map(std::ptr::from_ref::<Rule>);
    for (side, item) in sides.iter().enumerate().flat_map(|(i, side)| side.iter().map(move |item| (i, *item))) {
        let limit = site.check.eval(rules::Kind::MaxUncoupled, item, None, item.main_layer(site.board));
        let Some(limit) = limit.filter(|l| !is_ignored(l)) else { continue };
        match ruled.iter_mut().find(|r| is_same(&r.0, &limit)) {
            Some(known) => known.1[side].push(item),
            None => {
                let mut items = Sides::default();
                items[side].push(item);
                ruled.push((limit, items));
            }
        }
    }
    let alone = |(limit, items): (Limit<'a>, Sides<'a>)| {
        let has = |side: usize, t: &Track| items[side].iter().any(|i| i.node() == Some(t.node));
        let total = |side: usize| {
            let lengths = plain[side].iter().filter(|t| has(side, t)).map(|t| track_length(t) as i64);
            lengths.sum::<i64>()
        };
        let together = couples.iter().zip(&is_good).filter(|(c, good)| **good && (0..2).all(|i| has(i, c.tracks[i])));
        let alone = total(0).max(total(1)) - together.map(|(c, _)| c.length).sum::<i64>();
        (limit, items, alone)
    };
    ruled.into_iter().map(alone).collect()
}

fn track_length(t: &Track) -> f64 {
    t.arc().map_or_else(|| t.start.distance(t.end), |a| ArcLine::new(a, t.width).length())
}

/// What a gap breaks: the word for it and the limit.
fn broken(limit: &Limit, gap: i64) -> Option<(&'static str, Nm)> {
    let is_low = |min: &Nm| *min >= 0 && gap < i64::from(min - EPSILON);
    let is_high = |max: &Nm| *max >= 0 && gap > i64::from(*max) + i64::from(EPSILON);
    let min = limit.range.min.filter(is_low).map(|min| ("minimum", min));
    min.or_else(|| Some(("maximum", limit.range.max.filter(is_high)?)))
}

/// Tells whether two tracks have the right distance, and reports it if not.
fn gap<'a>(report: &mut Report<'_, 'a>, c: &Couple<'a>) -> bool {
    let n = c.tracks[1];
    let items = c.tracks.map(Item::Track);
    let ask = |a, b| report.site.check.eval(rules::Kind::PairGap, a, b, Some(n.layer)).filter(|l| !is_ignored(l));
    // For two items, the general clearance is a part of the answer. If only that is broken, the
    // check of clearances tells.
    let is_broken = items.iter().any(|i| ask(*i, None).is_some_and(|l| broken(&l, c.gap).is_some()));
    if !is_broken {
        return true;
    }
    let Some(limit) = ask(items[0], Some(items[1])) else { return true };
    let Some((name, wanted)) = broken(&limit, c.gap) else { return true };
    let [to_have, is] = Unit::Mm.pair(f64::from(wanted), c.gap as f64);
    let detail = format!("({} {name} gap {to_have}; actual {is})", rule_name(&limit));
    let at = n.mid.unwrap_or_else(|| halfway(n));
    let found = report.add(Kind::DiffPairGapOutOfRange, Some(&limit), &detail, at, Some(n.layer), &items);
    if let Some(f) = found {
        (f.wanted, f.actual) = (Some(wanted), Nm::try_from(c.gap).ok());
    }
    false
}

/// These messages name rules without saying that they are rules.
fn rule_name(limit: &Limit) -> String {
    limit.rule.map_or_else(|| limit.title(), |r| r.name.clone())
}

fn uncoupled<'a>(report: &mut Report<'_, 'a>, limit: &Limit<'a>, alone: i64, [p, n]: &Sides<'a>) {
    let Some(max) = limit.range.max.filter(|&m| m >= 0 && alone > i64::from(m)) else { return };
    let [to_have, is] = Unit::Mm.pair(f64::from(max), alone as f64);
    let detail = format!("({} maximum uncoupled length {to_have}; actual {is})", rule_name(limit));
    let Some(&first) = n.first().or(p.first()) else { return };
    let ends = p.iter().take(1).chain(n.iter().take(1));
    let items: Vec<Item> = ends.chain(p.iter().skip(1)).chain(n.iter().skip(1)).copied().collect();
    let layer = first.main_layer(report.site.board);
    let kind = Kind::DiffPairUncoupledLengthTooLong;
    if let Some(f) = report.add(kind, Some(limit), &detail, place(first), layer, &items) {
        (f.wanted, f.actual) = (Some(max), Nm::try_from(alone).ok());
    }
}

/// The tracks of both nets that run side by side with nothing between them.
fn couples<'a>(site: &Site<'a>, [all_p, all_n]: &[Vec<&'a Track>; 2]) -> Vec<Couple<'a>> {
    let mut found = Vec::new();
    for &p in all_p {
        for &n in all_n.iter().filter(|n| n.layer == p.layer && n.mid.is_some() == p.mid.is_some()) {
            found.extend(match (p.arc(), n.arc()) {
                (Some(_), Some(_)) => arcs(site, p, n),
                _ => straights(site, p, n),
            });
        }
    }
    found
}

fn straights<'a>(site: &Site<'a>, p: &'a Track, n: &'a Track) -> Option<Couple<'a>> {
    let line = |t: &Track| Segment { a: t.start, b: t.end };
    let [own, other] = side_by_side(&line(p), &line(n))?;
    let (a, b, distance_sq) = nearest_points(&own, &other);
    let ends = [own.a, own.b, other.a, other.b];
    // What is joined to them there does not count.
    let is_joined = |_: NetId, copper: &Shape| ends.iter().any(|e| copper.contains(*e));
    let is_free = is_free(site, [p, n], Segment { a, b }, is_joined);
    is_free.then(|| Couple { tracks: [p, n], gap: gap_of(p, n, distance_sq), length: length(other.b - other.a).into() })
}

fn arcs<'a>(site: &Site<'a>, p: &'a Track, n: &'a Track) -> Option<Couple<'a>> {
    let line = |t: &Track| t.arc().map(|a| ArcLine::new(a, 0));
    let (own, other) = (line(p)?, line(n)?);
    let is_near = own.center.distance_sq(other.center) < i128::from(p.width).pow(2);
    if !is_near || own.length() <= 2.0 || other.length() <= 2.0 {
        return None;
    }
    let [own, other] = own.side_by_side(&other)?;
    let (_, _, distance_sq) = own.nearest_to_arc(&other);
    let is_joined = |net: NetId, _: &Shape| net == p.net || net == n.net;
    let is_free = is_free(site, [p, n], Segment { a: other.arc.mid, b: own.arc.mid }, is_joined);
    is_free.then(|| Couple { tracks: [p, n], gap: gap_of(p, n, distance_sq), length: other.length() as i64 })
}

fn gap_of(p: &Track, n: &Track, distance_sq: i64) -> i64 {
    distance_sq.isqrt() - i64::from((p.width + n.width) / 2)
}

/// Whether nothing lies between two tracks. `is_joined` tells which tracks and vias do not count,
/// by their net and their copper.
fn is_free(site: &Site, tracks: [&Track; 2], way: Segment, is_joined: impl Fn(NetId, &Shape) -> bool) -> bool {
    let layer = tracks[0].layer;
    let Some(sheet) = site.sheets.iter().find(|s| s.layer == layer) else { return true };
    let way = Shape::Track { line: way, width: 0 };
    let leaves = |copper: &Shape, t: &Track| copper.contains(t.start) != copper.contains(t.end);
    !sheet.within(&way.bounds()).any(|thing| {
        let copper = &thing.shape;
        let is_out = match thing.item {
            Item::Track(t) if tracks.iter().any(|own| own.node == t.node) => true,
            Item::Track(_) | Item::Via(_) => is_joined(thing.net.unwrap_or(NetId::NONE), copper),
            // They come together at pads.
            Item::Pad(..) => tracks.iter().any(|t| leaves(copper, t)),
            _ => false,
        };
        !is_out && copper.touches(&way, 0)
    })
}
