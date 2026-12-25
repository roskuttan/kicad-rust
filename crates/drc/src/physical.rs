//! Rules about physical distance. They count for all that takes up room, whether it conducts or
//! not, even for things of the same net, and also within one piece of copper.

use crate::Kind;
use crate::numbers::pair;
use crate::report::{Broken, Report};
use crate::sheet::{Id, Pour, id_of, with_cells};
use crate::site::{EPSILON, Site};
use crate::sizes::wide_hole;
use ecad_board::{Layer, LayerSet};
use ecad_finding::Finding;
use ecad_geom::{Arc, Geometry, Nm, Pt, Rect, pt, round};
use ecad_poly::{PolySet, Polygon, Segment, angle, arc_center, arc_sweep, edges, segments_for};
use ecad_rules::{self as rules, Item, Limit};
use ecad_sexpr::NodeId;
use ecad_shape::closed::courtyard;
use ecad_shape::item::{drawing, poured, ring_of};
use ecad_shape::polygon::outline;
use ecad_shape::{Area, Hit, Shape, Tree, nearest_points};
use rayon::prelude::*;
use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::atomic::Ordering::Relaxed;

/// More pairs of things that are too close are only counted. A rule that is wider than meant
/// finds millions of them.
const MOST: usize = 100_000;
/// Neighbours in a line may be close to each other until it turns back by more than this.
const SHARPEST_TURN: f64 = 160.0 * PI / 180.0;

pub(crate) fn physical(site: &Site) -> Vec<Finding<Kind>> {
    let kinds = [rules::Kind::PhysicalClearance, rules::Kind::PhysicalHoleClearance];
    let reach = kinds.iter().filter_map(|&k| site.rules.worst(k)).max().unwrap_or(0);
    // Barcodes always need some room.
    let only_barcodes = !kinds.iter().any(|&k| site.rules.has_custom(k));
    let has_barcodes = Item::all(site.board).any(is_barcode);
    if reach <= 0 || only_barcodes && !has_barcodes {
        return Vec::new();
    }
    let bodies = bodies(site);
    let used = bodies.iter().fold(LayerSet::EMPTY, |all, b| all | b.own | b.pierced);
    let layers: Vec<Layer> = used.iter().filter(|l| !l.is_copper() || site.copper.contains(*l)).collect();
    let levels: Vec<Level> = layers.into_par_iter().map(|layer| Level::new(site, &bodies, layer)).collect();
    // Two things that are too close on one layer need no more findings on others.
    let mut first: HashMap<[u32; 2], (Turn, usize)> = HashMap::new();
    for (i, level) in levels.iter().enumerate() {
        for (both, turn) in level.pairs(site, reach, only_barcodes) {
            let here = (turn, i);
            first.entry(both).and_modify(|f| *f = (*f).min(here)).or_insert(here);
        }
    }
    let mut pairs: Vec<_> = first.into_iter().collect();
    if pairs.len() > MOST {
        pairs.sort_unstable_by_key(|&(both, (_, level))| (level, both));
        site.left_out.fetch_add(pairs.len() - MOST, Relaxed);
        pairs.truncate(MOST);
    }
    let mut found = site.each(&pairs, |report, &(both, (turn, level))| levels[level].report(report, both, turn));
    for level in &levels {
        found.extend(site.each(&level.slices, |report, one| {
            if one.body.own.contains(level.layer) && (!only_barcodes || is_barcode(one.body.item)) {
                level.zones(report, one, reach);
            }
        }));
    }
    if !only_barcodes {
        let items: Vec<Item> = Item::all(site.board).collect();
        found.extend(site.each(&items, |report, item| within(report, *item)));
    }
    found
}

fn is_barcode(item: Item) -> bool {
    matches!(item, Item::Barcode(..))
}

/// Something that takes up room.
struct Body<'a> {
    item: Item<'a>,
    id: Id,
    /// The table that it is a cell of.
    table: Option<NodeId>,
    own: LayerSet,
    /// Layers that it only goes through.
    pierced: LayerSet,
}

/// In the order in which KiCad gets to them.
fn bodies<'a>(site: &Site<'a>) -> Vec<Body<'a>> {
    let board = site.board;
    let front = LayerSet::of(&[Layer::F_SILK, Layer::F_MASK, Layer::F_ADHES, Layer::F_PASTE]);
    let back = LayerSet::of(&[Layer::B_SILK, Layer::B_MASK, Layer::B_ADHES, Layer::B_PASTE]);
    let courtyards = [LayerSet::of(&[Layer::F_COURTYARD]), LayerSet::of(&[Layer::B_COURTYARD])];
    let (front, back) = (front | courtyards[0], back | courtyards[1]);
    let body = |(item, table): (Item<'a>, Option<NodeId>)| {
        let own = match item {
            Item::Text(Some(_), t) if !t.visible => return None,
            Item::Zone(..) | Item::Target(_) | Item::Other(..) | Item::Board => return None,
            Item::Footprint(_) => courtyards[0] | courtyards[1],
            _ => item.layers(board),
        };
        let has = |l: Layer| own.contains(l) || matches!(item, Item::Pad(..));
        let ends = [has(Layer::F_CU), has(Layer::B_CU)];
        let mut pierced = LayerSet::EMPTY;
        if item.has_hole() {
            for (_, layers) in ends.into_iter().zip([front, back]).filter(|e| e.0) {
                pierced = pierced | layers;
            }
            if ends == [true; 2] {
                pierced = pierced | site.copper;
            }
        } else if own.contains(Layer::EDGE) {
            pierced = front | back | site.copper;
        }
        Some(Body { item, id: id_of(board, item), table, own, pierced })
    };
    let others = Item::all(board).filter(|i| !matches!(i, Item::Track(_) | Item::Via(_)));
    let all = site.tracks.iter().copied().chain(others);
    let all = all.flat_map(|i| with_cells(i).map(move |(part, is_cell)| (part, i.node().filter(|_| is_cell))));
    all.filter_map(body).collect()
}

/// Which of two bodies looks at the other one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Turn {
    First,
    Second,
}

/// A rule that two things break.
type TooClose<'a> = (Kind, Limit<'a>, Hit);

/// A body on one layer.
struct Slice<'s, 'a> {
    /// The place in the list of all bodies.
    number: u32,
    body: &'s Body<'a>,
    shape: Shape,
    hole: Option<Shape>,
    bounds: Rect,
}

/// One layer.
struct Level<'s, 'a> {
    layer: Layer,
    slices: Vec<Slice<'s, 'a>>,
    tree: Tree,
    /// Zones that are not on copper, as drawn.
    drawn: Vec<Pour<'a>>,
}

impl<'s, 'a> Level<'s, 'a> {
    fn new(site: &Site<'a>, bodies: &'s [Body<'a>], layer: Layer) -> Level<'s, 'a> {
        let there = bodies.par_iter().enumerate().filter(|(_, b)| (b.own | b.pierced).contains(layer));
        let slices = there.map(|(number, body)| {
            let item = body.item;
            let shape = match item {
                Item::Footprint(f) => {
                    let area = courtyard(f, layer).area;
                    Shape::Group(area.polygons.into_iter().take(1).map(|p| Shape::Polygon(p.outline)).collect())
                }
                _ => site.outlines.shape(item, layer),
            };
            let hole = wide_hole(site, item, Some(layer)).map(|(line, width)| Shape::Track { line, width });
            let bounds = shape.bounds().union(hole.as_ref().map_or(Rect::EMPTY, Shape::bounds));
            Slice { number: number as u32, body, shape, hole, bounds }
        });
        let slices: Vec<Slice> = slices.collect();
        let boxes: Vec<Rect> = slices.iter().map(|s| s.bounds).collect();
        let drawn = Item::all(site.board).filter_map(|i| {
            let Item::Zone(_, z) = i else { return None };
            let is_here = z.layers.contains(layer) && !layer.is_copper();
            is_here.then(|| Pour::new(i, vec![Area::from(outline(&z.outline)).into()])).flatten()
        });
        Level { layer, tree: Tree::new(&boxes), slices, drawn: drawn.collect() }
    }

    /// The bodies that are too close to each other here.
    fn pairs(&self, site: &Site<'a>, reach: Nm, only_barcodes: bool) -> Vec<([u32; 2], Turn)> {
        let one = |i: usize| {
            let one = &self.slices[i];
            let is_wanted = |s: &Slice| !only_barcodes || is_barcode(s.body.item);
            let is_own = |s: &Slice| s.body.own.contains(self.layer);
            let mut found = Vec::new();
            for j in self.tree.find(&one.bounds.grown(reach)).into_iter().filter(|&j| j > i) {
                let other = &self.slices[j];
                if !is_wanted(one) && !is_wanted(other) {
                    continue;
                }
                // It is the turn of the first that is really on this layer. Cells are only looked at
                // when it is theirs, and not with their own table.
                let is_first = other.body.table.is_none() && (one.body.table.is_some() || is_own(one));
                let (item, other, turn) = if is_first { (one, other, Turn::First) } else { (other, one, Turn::Second) };
                let is_in_table = item.body.table.is_some_and(|t| other.body.item.node() == Some(t));
                if other.body.table.is_some() || is_in_table || !is_own(item) {
                    continue;
                }
                if self.compare(site, item, other).0.next().is_some() {
                    found.push(([one.number, self.slices[j].number], turn));
                }
            }
            found
        };
        (0..self.slices.len()).into_par_iter().with_min_len(16).flat_map_iter(one).collect()
    }

    fn report(&self, report: &mut Report<'_, 'a>, both: [u32; 2], turn: Turn) {
        let [one, other] = both.map(|n| self.slices.binary_search_by_key(&n, |s| s.number).map(|i| &self.slices[i]));
        let (Ok(one), Ok(other)) = (one, other) else { return };
        let (item, other) = if turn == Turn::First { (one, other) } else { (other, one) };
        let (found, items) = self.compare(report.site, item, other);
        for (kind, limit, hit) in found {
            too_close(report, kind, &limit, hit, self.layer, &items);
        }
    }

    /// What is wrong between two things that lie near each other, and in which order to name them.
    fn compare(
        &self,
        site: &Site<'a>,
        item: &Slice<'s, 'a>,
        other: &Slice<'s, 'a>,
    ) -> (impl Iterator<Item = TooClose<'a>>, [Item<'a>; 2]) {
        let layer = self.layer;
        let [mut a, mut b] = [item, other];
        let mut room = None;
        if let Some(limit) = asked(site, rules::Kind::PhysicalClearance, a.body.item, Some(b.body.item), layer) {
            if a.body.id > b.body.id {
                std::mem::swap(&mut a, &mut b);
            }
            room = a.shape.hit(&b.shape, limit.min()).map(|hit| (Kind::Clearance, limit, hit));
        }
        let mut holes = [None, None];
        if (a.hole.is_some() || b.hole.is_some())
            && let kind = rules::Kind::PhysicalHoleClearance
            && let Some(limit) = asked(site, kind, b.body.item, Some(a.body.item), layer)
        {
            holes = [(a, b), (b, a)].map(|(one, other)| {
                let hit = one.hole.as_ref()?.hit(&other.shape, limit.min())?;
                Some((Kind::HoleClearance, limit.clone(), hit))
            });
        }
        (room.into_iter().chain(holes.into_iter().flatten()), [a.body.item, b.body.item])
    }

    /// A thing and the zones around it.
    fn zones(&self, report: &mut Report<'_, 'a>, one: &Slice<'s, 'a>, reach: Nm) {
        let (site, layer, item) = (report.site, self.layer, one.body.item);
        let has_copper = !matches!(item, Item::Pad(..)) || site.outlines.has_copper(item, layer);
        let shape = if has_copper { Some(&one.shape) } else { one.hole.as_ref() };
        let Some(shape) = shape else { return };
        let poured = site.sheets.iter().find(|s| s.layer == layer).map(|s| &s.pours[..]);
        let near = one.bounds.grown(reach);
        for pour in poured.unwrap_or(&self.drawn).iter().filter(|p| p.bounds.touches(&near)) {
            let both = [
                (rules::Kind::PhysicalClearance, Kind::Clearance, Some(shape)),
                (rules::Kind::PhysicalHoleClearance, Kind::HoleClearance, one.hole.as_ref()),
            ];
            for (rule, kind, shape) in both {
                if let Some(shape) = shape.filter(|s| pour.touches(s, reach))
                    && let Some(limit) = asked(site, rule, item, Some(pour.zone), layer)
                    && let Some(hit) = pour.hit(shape, limit.min())
                {
                    too_close(report, kind, &limit, hit, layer, &[item, pour.zone]);
                }
            }
        }
    }
}

/// What the rules ask for, if they do and somebody wants to know.
fn asked<'a>(
    site: &Site<'a>,
    kind: rules::Kind,
    a: Item<'a>,
    b: Option<Item<'a>>,
    layer: Layer,
) -> Option<Limit<'a>> {
    let limit = site.check.eval(kind, a, b, Some(layer))?;
    (limit.severity() != rules::Severity::Ignore && limit.min() > 0).then_some(limit)
}

fn too_close<'a>(report: &mut Report<'_, 'a>, kind: Kind, limit: &Limit, hit: Hit, layer: Layer, items: &[Item<'a>]) {
    let (wanted, actual) = (limit.min(), hit.distance);
    let size = Broken { source: &limit.title(), name: "clearance", wanted, actual, more: "" };
    report.add_size(kind, limit, size, hit.at, Some(layer), items);
}

/// Drawings and zones that come too close to themselves.
fn within<'a>(report: &mut Report<'_, 'a>, item: Item<'a>) {
    let site = report.site;
    if !matches!(item, Item::Shape(..)) && !matches!(item, Item::Zone(_, z) if z.keepout.is_none()) {
        return;
    }
    for layer in (item.layers(site.board) & site.copper).iter() {
        let limit = asked(site, rules::Kind::PhysicalClearance, item, None, layer);
        let Some(limit) = limit.filter(|l| l.min() > EPSILON) else { continue };
        let folds = match item {
            Item::Shape(_, s) => {
                let (lines, is_closed) = lines(&s.geometry, site.setup.max_error);
                folds(&lines, is_closed, s.width, limit.min())
            }
            Item::Zone(_, z) => {
                let mut copper = poured(z, layer);
                copper.simplify();
                let solid = copper.polygons.iter().map(|p| PolySet::from(Polygon::new(p.outline.clone())));
                let parts: Vec<Area> = solid.map(Area::from).collect();
                for (i, part) in parts.iter().enumerate() {
                    let near = |p: &&Area| p.bounds().touches(&part.bounds().grown(limit.min()));
                    for hit in parts[i + 1..].iter().filter(near).filter_map(|p| between(part, p, limit.min())) {
                        too_close(report, Kind::Clearance, &limit, hit, layer, &[item]);
                    }
                }
                let holes = copper.polygons.iter().flat_map(|p| &p.holes);
                holes.flat_map(|h| folds(&edges(h).collect::<Vec<_>>(), true, 0, limit.min())).collect()
            }
            _ => continue,
        };
        for hit in folds {
            let [to_have, is] = pair(limit.min(), hit.distance);
            if let Some(f) = report.add(Kind::Clearance, Some(&limit), "", hit.at, Some(layer), &[item]) {
                let source = limit.title();
                f.message = format!("Internal clearance violation ({source} clearance {to_have}; actual {is})");
                (f.wanted, f.actual) = (Some(limit.min()), Some(hit.distance));
            }
        }
    }
}

/// The sides of a drawing that may come close to itself, and whether they are closed.
fn lines(g: &Geometry, max_error: Nm) -> (Vec<Segment>, bool) {
    match g {
        Geometry::Polygon(chain) => (edges(&ring_of(chain)).collect(), true),
        Geometry::Bezier(_) => {
            let parts = drawing(g, 0, false, max_error).into_iter();
            let lines = parts.filter_map(|s| if let Shape::Track { line, .. } = s { Some(line) } else { None });
            (lines.collect(), false)
        }
        Geometry::Arc(arc) => {
            let Arc { start, mid, end } = *arc;
            let (center, sweep) = (arc_center(start, mid, end), arc_sweep(arc));
            let steps = segments_for(ecad_poly::length(start - center), max_error, sweep);
            let point = |i: i32| angle::rotated(start - center, -sweep * f64::from(i) / f64::from(steps)) + center;
            let points: Vec<Pt> = (0..=steps).map(point).collect();
            (points.windows(2).map(|w| Segment { a: w[0], b: w[1] }).collect(), false)
        }
        _ => (Vec::new(), false),
    }
}

/// Where a line comes back to within `clearance` of itself. Places next to each other count once.
fn folds(lines: &[Segment], is_closed: bool, width: Nm, clearance: Nm) -> Vec<Hit> {
    // Very short sides may point anywhere, so they take the direction of the one before.
    let is_long = |s: &Segment| ecad_poly::length(s.b - s.a) > 2 * EPSILON;
    let turn = |s: &Segment| angle::of((s.b - s.a).vec()).to_radians();
    let Some(last) = lines.last() else { return Vec::new() };
    let mut before = turn(lines.iter().find(|s| is_long(s)).unwrap_or(last));
    let mut turns = Vec::with_capacity(lines.len());
    for s in lines {
        if is_long(s) {
            before = turn(s);
        }
        turns.push(before);
    }
    let turns_back = |i: usize, j: usize| {
        let d = (turns[i] - turns[j]).abs();
        (if d > PI { 2.0 * PI - d } else { d }) >= SHARPEST_TURN
    };
    let count = lines.len();
    let mut found: Vec<Hit> = Vec::new();
    for i in 0..count {
        let first = (i + 1..count).find(|&j| turns_back(i, j)).unwrap_or(count);
        let mut last = count - 1;
        if is_closed {
            last = i.checked_sub(1).unwrap_or(last);
            while last != first.min(count - 1) && !turns_back(i, last) {
                last = last.checked_sub(1).unwrap_or(count - 1);
            }
        }
        if last < i {
            last = count - 1;
        }
        for j in first..=last {
            let (p, q, distance) = nearest_points(&lines[i], &lines[j]);
            if distance > 0 && distance >= i64::from(clearance + width - EPSILON).pow(2) {
                continue;
            }
            let half = |a: Nm, b: Nm| round((f64::from(a) + f64::from(b)) / 2.0);
            let at = pt(half(p.x, q.x), half(p.y, q.y));
            // KiCad forgets the width here.
            let hit = Hit { distance: ((distance as f64).sqrt() as Nm - width).max(0), at };
            match found.last_mut().filter(|f| ecad_poly::length(at - f.at) < clearance * 2) {
                Some(f) if hit.distance < f.distance => *f = hit,
                Some(_) => {}
                None => found.push(hit),
            }
        }
    }
    found
}

/// Where two islands of a zone are closest.
fn between(a: &Area, b: &Area, clearance: Nm) -> Option<Hit> {
    let sides = b.polygons().rings().flat_map(|r| edges(r));
    let hits = sides.filter_map(|s| a.hit(&Shape::Track { line: s, width: 0 }, clearance - EPSILON));
    hits.min_by_key(|h| h.distance)
}
