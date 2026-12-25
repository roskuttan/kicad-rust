//! Places where the copper of a net gets too narrow. All that is joined on a layer counts as one
//! piece, so that a zone may be as thin as it likes next to a track.

use crate::Kind;
use crate::numbers::pair;
use crate::sheet::{Id, Pour, Sheet, Thing};
use crate::site::{EPSILON, Site, between};
use ecad_board::NetId;
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::{Fit, PolySet, Ring, length};
use ecad_rules::{self as rules, Item};
use ecad_shape::Shape;
use ecad_shape::item::hole;
use ecad_shape::polygon::Curves;
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// How exactly curves are followed here.
const FINE: Nm = 5_000;
/// What a zone keeps in addition to each clearance.
const EXTRA_CLEARANCE: Nm = 500;

/// Everything of a net on a layer.
#[derive(Default)]
struct Copper<'s, 'a> {
    pours: Vec<&'s Pour<'a>>,
    items: Vec<Item<'a>>,
}

struct Neck {
    /// The place of the layer among the board's.
    sheet: usize,
    wanted: Nm,
    ends: [Pt; 2],
}

pub(crate) fn necks(site: &Site) -> Vec<Finding<Kind>> {
    // Zones follow curves only roughly, on both sides of a neck.
    let room = 2 * (EPSILON + site.setup.max_error + EXTRA_CLEARANCE);
    let widths = site.rules.minimums(rules::Kind::ConnectionWidth).into_iter().filter(|w| w - room > 0);
    let widths: Vec<Nm> = widths.collect();
    if widths.is_empty() {
        return Vec::new();
    }
    let nets = site.sheets.iter().enumerate().flat_map(|(i, s)| {
        let nets = by_net(site, s);
        nets.into_values().map(move |copper| (i, copper))
    });
    let nets: Vec<(usize, Copper)> = nets.collect();
    let necks_of = |(sheet, copper): &(usize, Copper)| {
        let polygons = joined(&site.sheets[*sheet], copper).polygons;
        let mut found = Vec::new();
        for &wanted in &widths {
            for p in &polygons {
                let pairs = Outline::new(&p.outline).map_or_else(BTreeSet::new, |o| o.necks(wanted - room));
                let ends = pairs.into_iter().map(|(a, b)| [p.outline[a], p.outline[b]]);
                found.extend(ends.map(|ends| Neck { sheet: *sheet, wanted, ends }));
            }
        }
        found
    };
    let necks: Vec<Neck> = nets.par_iter().with_max_len(1).flat_map_iter(necks_of).collect();
    site.each(&necks, |report, neck| {
        let sheet = &site.sheets[neck.sheet];
        let [a, b] = neck.ends;
        let at = between(a, b);
        let items = around(site, sheet, at, neck.wanted);
        let Some(&first) = items.first() else { return };
        let layer = Some(sheet.layer);
        let limit = site.check.eval(rules::Kind::ConnectionWidth, first, items.get(1).copied(), layer);
        let Some(limit) = limit.filter(|l| l.range.min == Some(neck.wanted)) else { return };
        let actual = length(b - a);
        let [to_have, is] = pair(neck.wanted, actual);
        let (source, on) = (limit.title(), site.rules.layer_name(sheet.layer));
        let detail = format!("({source} minimum connection width {to_have}; actual {is}) ({on})");
        if let Some(f) = report.add(Kind::ConnectionWidth, Some(&limit), &detail, at, layer, &items) {
            (f.wanted, f.actual) = (Some(neck.wanted), Some(actual));
        }
    })
}

fn by_net<'s, 'a>(site: &'s Site<'a>, sheet: &'s Sheet<'a>) -> BTreeMap<NetId, Copper<'s, 'a>> {
    let mut nets: BTreeMap<NetId, Copper> = BTreeMap::new();
    for pour in &sheet.pours {
        nets.entry(pour.net).or_default().pours.push(pour);
    }
    let tracks = site.tracks.iter().copied().filter(|t| match t {
        Item::Track(t) => t.layer == sheet.layer,
        _ => site.outlines.has_copper(*t, sheet.layer),
    });
    let pads = site.pads().into_iter().filter(|p| site.outlines.has_copper(*p, sheet.layer));
    for item in tracks.chain(pads) {
        nets.entry(item.net().unwrap_or(NetId::NONE)).or_default().items.push(item);
    }
    nets
}

/// One polygon for each connected piece, with its holes cut open.
fn joined(sheet: &Sheet, copper: &Copper) -> PolySet {
    let curves = Curves { max_error: FINE, fit: Fit::Outside };
    let mut all = PolySet::new();
    for pour in &copper.pours {
        pour.parts.iter().for_each(|p| all.append(p.polygons().clone()));
    }
    for item in &copper.items {
        all.append(match item {
            Item::Track(t) => {
                t.arc().map_or_else(|| curves.track(t.start, t.end, t.width), |a| curves.arc(&a, t.width))
            }
            Item::Via(v) => curves.circle(v.position, v.size_on(sheet.layer) / 2),
            Item::Pad(_, p) => curves.pad(p, p.stack.on(sheet.layer), 0),
            _ => continue,
        });
    }
    all.fracture();
    all
}

/// Everything near a point, zones last. Holes without copper here can be what makes it narrow. They
/// count as wide as their copper on other layers, because zones keep away from it.
fn around<'a>(site: &Site<'a>, sheet: &Sheet<'a>, at: Pt, reach: Nm) -> Vec<Item<'a>> {
    let point = Shape::Circle { center: at, radius: 0 };
    let is_near = |t: &&Thing| match t.item {
        Item::Via(v) => length(at - v.position) <= v.largest_size() / 2 + reach,
        Item::Pad(..) => {
            let on = |l| site.outlines.shape_with(t.item, l, true).touches(&point, reach + 1);
            let hole = hole(t.item).map(|(line, width)| Shape::Track { line, width });
            site.copper.iter().any(on) || hole.is_some_and(|h| h.touches(&point, reach + 1))
        }
        _ => t.shape.touches(&point, reach + 1),
    };
    let further = site.rules.worst_clearance(site.board);
    let mut things: Vec<&Thing> = sheet.at(at, reach + further).filter(is_near).collect();
    things.sort_by_key(|t| -> Id { t.id });
    let near = Rect::of([at]).grown(reach);
    let pours = sheet.pours.iter().filter(|p| p.bounds.touches(&near) && p.touches(&point, reach + 1));
    things.into_iter().map(|t| t.item).chain(pours.map(|p| p.zone)).collect()
}

/// The corners of an outline whose holes are cut open. Next to the cuts, corners exist twice.
struct Outline {
    corners: Vec<Corner>,
    /// The corners along a curve that keeps near ones together.
    order: Vec<u32>,
    bounds: Rect,
}

struct Corner {
    x: f64,
    y: f64,
    /// Its place in the ring.
    index: usize,
    next: usize,
    before: usize,
    z: u32,
    /// Its place in `order`.
    rank: usize,
}

impl Outline {
    fn new(ring: &Ring) -> Option<Outline> {
        let bounds = Rect::of(ring.iter().copied());
        let next = ring.iter().cycle().skip(1);
        let sides = ring.iter().zip(next);
        let sum: f64 =
            sides.map(|(a, b)| (b.x as f64 - a.x as f64) * (b.y as f64 + a.y as f64)).sum();
        let mut places: Vec<usize> = (0..ring.len()).collect();
        if sum > 0.0 {
            places.reverse();
        }
        places.dedup_by_key(|i| ring[*i]);
        while places.len() > 1 && ring[places[0]] == ring[places[places.len() - 1]] {
            places.pop();
        }
        let count = places.len();
        if count < 3 {
            return None;
        }
        let corner = |(place, index): (usize, usize)| {
            let (x, y) = (ring[index].x as f64, ring[index].y as f64);
            let (next, before) = ((place + 1) % count, (place + count - 1) % count);
            Corner { x, y, index, next, before, z: morton(&bounds, x, y), rank: 0 }
        };
        let mut corners: Vec<Corner> = places.into_iter().enumerate().map(corner).collect();
        let mut order: Vec<u32> = (0..count as u32).collect();
        order.sort_by(|&a, &b| {
            let [a, b] = [a, b].map(|i| &corners[i as usize]);
            let place = a.z.cmp(&b.z).then(a.x.total_cmp(&b.x)).then(a.y.total_cmp(&b.y));
            place.then(a.index.cmp(&b.index))
        });
        for (rank, &i) in order.iter().enumerate() {
            corners[i as usize].rank = rank;
        }
        Some(Outline { corners, order, bounds })
    }

    /// Pairs of corners that are closer to each other than `limit`, with more copper on both sides.
    fn necks(&self, limit: Nm) -> BTreeSet<(usize, usize)> {
        let mut found = BTreeSet::new();
        let mut done: HashSet<usize> = HashSet::new();
        for i in 1..self.corners.len() {
            if done.contains(&i) {
                continue;
            }
            let Some(j) = self.opposite(i, limit as f64) else { continue };
            let [a, b] = [i, j].map(|i| &self.corners[i]);
            if !done.contains(&j) && found.insert((a.index, b.index)) {
                done.extend([i, j, a.next, a.before, b.next, b.before]);
            }
        }
        found
    }

    /// The nearest corner on the other side of a neck.
    fn opposite(&self, i: usize, limit: f64) -> Option<usize> {
        let own = &self.corners[i];
        // Only corners that point into the copper make it narrow.
        if self.leads_in(own.before, own.next) {
            return None;
        }
        let last = morton(&self.bounds, own.x + limit, own.y + limit);
        let first = morton(&self.bounds, own.x - limit, own.y - limit);
        let rank = own.rank;
        let after = self.order[rank + 1..].iter().take_while(|&&j| self.corners[j as usize].z <= last);
        let before = self.order[..rank].iter().rev().take_while(|&&j| self.corners[j as usize].z >= first);
        let mut best = (f64::MAX, None);
        for j in after.chain(before).map(|&j| j as usize) {
            let other = &self.corners[j];
            let (dx, dy) = (other.x - own.x, other.y - own.y);
            let distance = dx * dx + dy * dy;
            if own.index.abs_diff(other.index) > 1
                && distance < limit * limit
                && distance < best.0
                && distance > 0.0
                && self.leads_in(j, i)
                && self.is_wider(j, i, limit)
                && self.is_wider(i, j, limit)
            {
                best = (distance, Some(j));
            }
        }
        best.1
    }

    fn is_same(&self, a: usize, b: usize) -> bool {
        let [a, b] = [a, b].map(|i| &self.corners[i]);
        a.x == b.x && a.y == b.y
    }

    /// The corners next to it along the curve.
    fn beside(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let rank = self.corners[i].rank;
        let after = self.order.get(rank + 1);
        let before = rank.checked_sub(1).and_then(|r| self.order.get(r));
        after.into_iter().chain(before).map(|&j| j as usize)
    }

    /// The next corner along the true outline, across a cut if there is one.
    fn next(&self, i: usize) -> usize {
        let own = &self.corners[i];
        let is_level = own.y == self.corners[own.next].y;
        let twin = |&j: &usize| self.is_same(i, j) && self.is_same(own.next, self.corners[j].before);
        let twin = if is_level { self.beside(i).find(twin) } else { None };
        twin.map_or(own.next, |j| self.corners[j].next)
    }

    fn before(&self, i: usize) -> usize {
        let own = &self.corners[i];
        let is_level = own.y == self.corners[own.before].y;
        let twin = if is_level { self.beside(i).find(|&j| self.is_same(i, j)) } else { None };
        twin.map_or(own.before, |j| self.corners[j].before)
    }

    /// Twice the area of a triangle, negative if it turns the other way.
    fn area(&self, a: usize, b: usize, c: usize) -> f64 {
        let [p, q, r] = [a, b, c].map(|i| &self.corners[i]);
        (q.y - p.y) * (r.x - q.x) - (q.x - p.x) * (r.y - q.y)
    }

    /// Whether a line from one corner to another starts inside the copper.
    fn leads_in(&self, a: usize, b: usize) -> bool {
        let (next, before) = (self.next(a), self.before(a));
        if self.area(before, a, next) < 0.0 {
            self.area(a, b, next) >= 0.0 && self.area(a, before, b) >= 0.0
        } else {
            self.area(a, b, before) < 0.0 || self.area(a, next, b) < 0.0
        }
    }

    /// Whether the copper reaches further than `limit` both ways on each side of a cut from `a`
    /// to `b`.
    fn is_wider(&self, a: usize, b: usize, limit: f64) -> bool {
        let reaches = |step: &dyn Fn(usize) -> usize| {
            let (mut wide, mut high) = (false, false);
            let mut p = step(a);
            for _ in 0..self.corners.len() {
                if self.is_same(p, b) || self.is_same(p, a) || wide && high {
                    return self.is_same(p, a) || wide && high;
                }
                wide |= (self.corners[p].x - self.corners[a].x).abs() > limit;
                high |= (self.corners[p].y - self.corners[a].y).abs() > limit;
                p = step(p);
            }
            false
        };
        reaches(&|i| self.next(i)) && reaches(&|i| self.before(i))
    }
}

/// The place of a point on a curve that fills a box.
fn morton(bounds: &Rect, x: f64, y: f64) -> u32 {
    let spread = |v: f64, min: Nm, max: Nm| {
        let part = ((v - min as f64) / (max as f64 - min as f64)).clamp(0.0, 1.0);
        let mut n = (part * 32767.0) as u32;
        for (shift, mask) in [(8, 0x00FF00FF), (4, 0x0F0F0F0F), (2, 0x33333333), (1, 0x55555555)] {
            n = (n | (n << shift)) & mask;
        }
        n
    };
    spread(x, bounds.min.x, bounds.max.x) | spread(y, bounds.min.y, bounds.max.y) << 1
}
