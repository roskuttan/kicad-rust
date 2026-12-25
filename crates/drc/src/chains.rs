//! Net chains: signals that go on in another net behind a resistor or another small part. Their
//! length, what branches off from them, and whether there is copper for the current to return.

use crate::Kind;
use crate::describe::place;
use crate::lengths::{Connection, Ruled, length};
use crate::numbers::Unit;
use crate::report::Report;
use crate::site::Site;
use ecad_board::{Layer, LayerSet, Track, Zone};
use ecad_connect::{Lengths, track_delay};
use ecad_finding::Finding;
use ecad_geom::{Pt, pt};
use ecad_poly::{Fit, PolySet, Polygon};
use ecad_rules::{self as rules, Item, Limit, Range, matches_ignoring_case};
use ecad_shape::item::{poured, ring_of};
use ecad_shape::{ArcLine, Shape};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What several rules may ask for.
#[derive(Default)]
pub(crate) struct Known<'a> {
    chains: HashMap<&'a str, Chain<'a>>,
    /// The copper of a layer and net, unless there is no such layer.
    returning: HashMap<(&'a str, &'a str), Option<PolySet>>,
}

/// Everything on the board that belongs to one chain.
pub(crate) struct Chain<'a> {
    pub name: &'a str,
    items: Vec<Item<'a>>,
    /// The two pads at which the signal starts and ends, if the file tells.
    ends: Option<[Item<'a>; 2]>,
    /// The way of the signal, if there is exactly one from end to end.
    way: Option<Way<'a>>,
    /// From pad to pad through parts that lie in between, in case there is no clear way.
    through_parts: f64,
    /// The delay of a nanometre there, in attoseconds.
    part_delay: f64,
}

#[derive(Default)]
struct Way<'a> {
    length: f64,
    delay: f64,
    stubs: Vec<Stub<'a>>,
}

/// Copper that leads nowhere.
struct Stub<'a> {
    at: Pt,
    layer: Layer,
    items: Vec<Item<'a>>,
    length: f64,
    delay: f64,
}

/// Chains whose nets have different tuning profiles.
pub(crate) fn tuning_profiles(site: &Site) -> Vec<Finding<Kind>> {
    let mut profiles: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for net in (0..site.board.nets.len() as u32).map(ecad_board::NetId) {
        let Some(chain) = site.rules.net_chain(net) else { continue };
        let profile = site.rules.net_class(net).tuning_profile().unwrap_or_default();
        profiles.entry(chain).or_default().insert(profile);
    }
    let mut report = Report::new(site);
    for (chain, _) in profiles.iter().filter(|(_, p)| p.len() > 1) {
        let found = report.add(Kind::NetChainTuningProfiles, None, "", Pt::default(), None, &[]);
        if let Some(found) = found {
            found.message = format!("Net chain {chain} nets have multiple tuning profiles assigned");
        }
    }
    report.found
}

/// Checks what one rule says about chains. `known` holds the chains that others have asked for.
pub(crate) fn check<'a>(
    report: &mut Report<'_, 'a>,
    lengths: &Lengths,
    ruled: &Ruled<'a>,
    known: &mut Known<'a>,
) {
    let site = report.site;
    let whole = ruled.limit(rules::Kind::NetChainLength);
    let stubs = ruled.limit(rules::Kind::StubLength);
    let returns = ruled.limit(rules::Kind::ReturnPath);
    if whole.is_none() && stubs.is_none() && returns.is_none() {
        return;
    }
    let mut parts: BTreeMap<&str, Vec<&Connection>> = BTreeMap::new();
    for c in &ruled.connections {
        parts.entry(report.site.rules.net_chain(c.net).unwrap_or_default()).or_default().push(c);
    }
    parts.remove("");
    for (name, connections) in parts {
        let chain = known.chains.entry(name).or_insert_with(|| Chain::new(site, lengths, name));
        let mut items: Vec<Item> = connections.iter().flat_map(|c| &c.items).copied().collect();
        items.sort_by_cached_key(|i| site.id(*i));
        if let Some((limit, _)) = &whole {
            let is_time = limit.options.is_time;
            length(report, limit, chain.length(&connections, is_time), &items);
        }
        if let Some((limit, _)) = &stubs {
            chain.check_stubs(report, limit, &connections);
        }
        if let Some((limit, constraint)) = &returns {
            let Some((layer, net)) = constraint.return_path.as_ref().map(|(l, n)| (&**l, &**n)) else { continue };
            let reference = known.returning.entry((layer, net)).or_insert_with(|| returning(site, layer, net));
            if let Some(reference) = reference {
                chain.check_return(report, limit, &items, (layer, net), reference);
            }
        }
    }
}

impl<'a> Chain<'a> {
    fn new(site: &Site<'a>, lengths: &Lengths, name: &'a str) -> Chain<'a> {
        let is_in = |i: &Item| i.net().and_then(|n| site.rules.net_chain(n)) == Some(name);
        let items: Vec<Item> = site.tracks.iter().copied().chain(site.pads()).filter(is_in).collect();
        let nets = items.iter().filter(|i| !matches!(i, Item::Pad(..))).filter_map(|i| i.net());
        let profile = nets.filter_map(|n| site.rules.tuning_profile(n)).next();
        let part_delay = profile.map_or(0.0, |p| f64::from(p.bridge_delay) / 1e6);
        let ends = ends(site, name);
        let mut chain =
            Chain { name, items, ends, way: None, through_parts: 0.0, part_delay };
        chain.through_parts = chain.bridges().values().map(|b| b.iter().map(|b| b.2).fold(0.0, f64::max)).sum();
        chain.way = chain.ends.and_then(|ends| Graph::of(site, lengths, &chain).way(ends));
        chain
    }

    /// The pads of each part that joins nets of the chain, two by two, with their distance.
    fn bridges(&self) -> BTreeMap<ecad_sexpr::NodeId, Vec<(Item<'a>, Item<'a>, f64)>> {
        let mut parts: BTreeMap<_, Vec<Item<'a>>> = BTreeMap::new();
        for &pad in &self.items {
            if let Item::Pad(f, _) = pad {
                parts.entry(f.node).or_default().push(pad);
            }
        }
        let pairs = |pads: Vec<Item<'a>>| {
            let later = |i: usize| pads[i + 1..].iter().map(move |b| (i, *b));
            let all = (0..pads.len()).flat_map(later).map(|(i, b)| (pads[i], b));
            let across = all.filter(|(a, b)| a.net() != b.net());
            across.map(|(a, b)| (a, b, place(a).distance(place(b)))).collect()
        };
        parts.into_iter().map(|(f, pads)| (f, pairs(pads))).collect()
    }

    /// From end to end, or everything together if there is no clear way.
    fn length(&self, connections: &[&Connection], is_time: bool) -> f64 {
        match &self.way {
            Some(way) if is_time => way.delay,
            Some(way) => way.length,
            None if is_time => {
                let sum: i64 = connections.iter().map(|c| c.length.delay.total()).sum();
                sum as f64 + self.through_parts * self.part_delay
            }
            None => connections.iter().map(|c| c.length.total()).sum::<i64>() as f64 + self.through_parts,
        }
    }

    fn check_stubs(&self, report: &mut Report<'_, 'a>, limit: &Limit<'a>, connections: &[&Connection<'a>]) {
        let board = report.site.board;
        let Range { min, max, .. } = limit.range;
        let is_broken =
            |v: f64| min.is_some_and(|m| v < f64::from(m)) || max.is_some_and(|m| v > f64::from(m));
        let is_time = limit.options.is_time;
        let unit = if is_time { Unit::Ps } else { Unit::Mm };
        let mut add = |v: f64, more: &str, at: Pt, layer: Option<Layer>, items: &[Item<'a>]| {
            let found = report.add(Kind::NetChainStubLength, Some(limit), "", at, layer, items);
            if let Some(found) = found {
                let v = unit.write(v);
                found.message = format!("Stub length ({v}) out of range for net chain '{}'{more}.", self.name);
            }
        };
        if let Some(way) = &self.way {
            for stub in &way.stubs {
                let measured = if is_time { stub.delay } else { stub.length };
                if is_broken(measured) {
                    add(measured, "", stub.at, Some(stub.layer), &stub.items);
                }
            }
            return;
        }
        // Without a clear way, nets that do not reach an end count as stubs.
        let is_end = |c: &Connection| self.ends.is_some_and(|e| e.iter().any(|e| e.net() == Some(c.net)));
        for c in connections.iter().filter(|c| !is_end(c)) {
            let measured = if is_time { c.length.delay.total() } else { c.length.total() } as f64;
            if let Some(&first) = c.items.first().filter(|_| is_broken(measured)) {
                let more = format!(" on net '{}'", c.name);
                add(measured, &more, place(first), first.main_layer(board), &c.items);
            }
        }
    }

    /// Finds the tracks that do not have copper of the right net next to them on another layer.
    fn check_return(
        &self,
        report: &mut Report<'_, 'a>,
        limit: &Limit<'a>,
        items: &[Item<'a>],
        (layer, net): (&str, &str),
        reference: &PolySet,
    ) {
        let site = report.site;
        let copper = |t: &'a Track| (Item::Track(t), site.outlines.polygons(Item::Track(t), t.layer, 0, Fit::Inside));
        let tracks = items.iter().filter_map(|i| if let Item::Track(t) = i { Some(copper(t)) } else { None });
        let tracks: Vec<(Item, PolySet)> = tracks.collect();
        let mut alone = PolySet::new();
        tracks.iter().for_each(|t| alone.append(t.1.clone()));
        alone.subtract(reference);
        for piece in alone.polygons {
            let piece = PolySet::from(piece);
            let bounds = piece.bounds();
            let is_in = |copper: &PolySet| {
                let mut shared = copper.clone();
                shared.intersect(&piece);
                !shared.is_empty()
            };
            let items = tracks.iter().filter(|t| t.1.bounds().touches(&bounds) && is_in(&t.1));
            let items: Vec<Item> = items.map(|t| t.0).collect();
            let on = items.first().and_then(|i| i.main_layer(site.board));
            let (at, size) = (bounds.min, bounds.max - bounds.min);
            let at = pt(at.x + size.x / 2, at.y + size.y / 2);
            if let Some(found) = report.add(Kind::NetChainReturnPath, Some(limit), "", at, on, &items) {
                let name = self.name;
                found.message = format!("Net chain '{name}' has no copper return path on reference layer '{layer}'.");
                if !net.is_empty() {
                    found.message += &format!(" (net '{net}')");
                }
            }
        }
    }
}

/// The two pads at which a chain starts and ends.
fn ends<'a>(site: &Site<'a>, name: &str) -> Option<[Item<'a>; 2]> {
    let doc = &site.board.doc;
    let word = |n| doc.arg(n, 0).map(|a| doc.text(a).to_ascii_lowercase());
    let is_it = |n: &_| doc.find(*n, "name").and_then(|n| doc.arg(n, 0)).is_some_and(|a| doc.text(a) == name);
    let chain = doc.find_all(doc.root(), "net_chains").flat_map(|n| doc.find_all(n, "net_chain")).find(is_it)?;
    let ids: Vec<String> = doc.find_all(chain, "terminal_pad").filter_map(word).collect();
    let pads = site.pads();
    let find = |id: &String| pads.iter().copied().find(|p| site.id(*p) == *id);
    let [first, last] = &ids[..] else { return None };
    Some([find(first)?, find(last)?])
}

/// All copper of a layer that currents may return in: that of zones, or their outlines if they
/// are not filled.
fn returning(site: &Site, layer: &str, net: &str) -> Option<PolySet> {
    let mut layers = site.board.layers.iter().map(|l| l.layer);
    let layer = layers.find(|l| site.rules.layer_name(*l) == layer || l.name() == layer)?;
    let fits = |z: &&Zone| net.is_empty() || matches_ignoring_case(net, site.net_name(z.net));
    let zones = site.board.zones.iter().filter(|z| z.keepout.is_none() && z.layers.contains(layer)).filter(fits);
    let mut copper = PolySet::new();
    for zone in zones {
        let filled = poured(zone, layer);
        copper.append(if filled.is_empty() { outline(zone) } else { filled });
    }
    copper.simplify();
    Some(copper)
}

fn outline(zone: &Zone) -> PolySet {
    let mut rings = zone.outline.iter().map(ring_of);
    let Some(outline) = rings.next() else { return PolySet::new() };
    Polygon { outline, holes: rings.collect() }.into()
}

/// Copper as places that are joined by tracks, vias and parts.
struct Graph<'a> {
    numbers: HashMap<(Pt, Layer), usize>,
    places: Vec<(Pt, Layer)>,
    steps: Vec<Step<'a>>,
}

struct Step<'a> {
    ends: [usize; 2],
    length: f64,
    delay: f64,
    /// `None` inside of parts and pads.
    item: Option<Item<'a>>,
    layer: Layer,
}

impl<'a> Graph<'a> {
    fn of(site: &Site<'a>, lengths: &Lengths, chain: &Chain<'a>) -> Graph<'a> {
        let mut graph = Graph { numbers: HashMap::new(), places: Vec::new(), steps: Vec::new() };
        for &item in &chain.items {
            match item {
                Item::Track(t) => {
                    let length = t.arc().map_or_else(|| t.start.distance(t.end), |a| ArcLine::new(a, 0).length());
                    let profile = site.rules.tuning_profile(t.net);
                    let delay = profile.map_or(0, |p| track_delay(p, t.layer, length as i64)) as f64;
                    graph.join([(t.start, t.layer), (t.end, t.layer)], (length, delay), Some(item));
                }
                Item::Via(v) => {
                    let layers = in_order(v.layers() & site.copper);
                    let whole = lengths.height(v.top, v.bottom) as f64;
                    let profile = site.rules.tuning_profile(v.net);
                    let delay = profile.map_or(0, |p| lengths.via_delay(p, v, v.top, v.bottom)) as f64;
                    for step in layers.windows(2) {
                        let height = lengths.height(step[0], step[1]) as f64;
                        let part = if whole > 0.0 { height / whole } else { 1.0 / (layers.len() - 1) as f64 };
                        let ends = [(v.position, step[0]), (v.position, step[1])];
                        graph.join(ends, (height, delay * part), Some(item));
                    }
                }
                Item::Pad(_, p) => {
                    let layers = in_order(p.layers & site.copper);
                    for layer in &layers {
                        graph.place((p.position, *layer));
                        graph.join([(p.position, layers[0]), (p.position, *layer)], (0.0, 0.0), None);
                    }
                }
                _ => {}
            }
        }
        graph.split();
        for (a, b, length) in chain.bridges().into_values().flatten() {
            let (Item::Pad(f, a), Item::Pad(_, b)) = (a, b) else { continue };
            let shared = in_order(a.layers & b.layers & site.copper);
            let layer = shared.iter().find(|l| **l == f.side).or(shared.first());
            if let Some(&layer) = layer {
                let ends = [(a.position, layer), (b.position, layer)];
                graph.join(ends, (length, length * chain.part_delay), None);
            }
        }
        graph
    }

    fn place(&mut self, place: (Pt, Layer)) -> usize {
        *self.numbers.entry(place).or_insert_with(|| {
            self.places.push(place);
            self.places.len() - 1
        })
    }

    fn join(&mut self, ends: [(Pt, Layer); 2], (length, delay): (f64, f64), item: Option<Item<'a>>) {
        let layer = ends[0].1;
        let ends = ends.map(|e| self.place(e));
        if ends[0] != ends[1] {
            self.steps.push(Step { ends, length, delay, item, layer });
        }
    }

    /// Divides straight tracks where another one ends on them.
    fn split(&mut self) {
        let straight = |item: Option<Item<'a>>| match item {
            Some(Item::Track(t)) if t.mid.is_none() => Some(t),
            _ => None,
        };
        let tracks = self.steps.iter().filter_map(|s| Some((straight(s.item)?, s.ends)));
        let ends: Vec<(&Track, usize)> = tracks.flat_map(|(t, ends)| ends.map(|e| (t, e))).collect();
        for (track, end) in ends {
            let (at, layer) = self.places[end];
            let mut i = 0;
            while i < self.steps.len() {
                let Step { ends: [a, b], length, delay, item, .. } = self.steps[i];
                i += 1;
                let Some(other) = straight(item).filter(|t| t.node != track.node && t.layer == layer) else { continue };
                let (from, along) = (self.places[a].0.vec(), (self.places[b].0 - self.places[a].0).vec());
                let t = (at.vec() - from).dot(along) / along.dot(along);
                let is_inside = t > NEAR_END && t < 1.0 - NEAR_END;
                if !is_inside || !Shape::track(other.start, other.end, other.width).contains(at) {
                    continue;
                }
                let middle = self.place(((from + along.scaled(t)).round(), layer));
                if middle == a || middle == b {
                    continue;
                }
                let step = |ends, part: f64| Step { ends, length: length * part, delay: delay * part, item, layer };
                self.steps[i - 1] = step([a, middle], t);
                self.steps.push(step([middle, b], 1.0 - t));
                if middle != end {
                    self.steps.push(Step { ends: [end, middle], length: 0.0, delay: 0.0, item: None, layer });
                }
            }
        }
    }

    /// The way between two pads with all that branches off, if there is no loop.
    fn way(&self, ends: [Item<'a>; 2]) -> Option<Way<'a>> {
        let number = |pad: Item| {
            let Item::Pad(_, p) = pad else { return None };
            in_order(p.layers).iter().find_map(|l| self.numbers.get(&(p.position, *l)).copied())
        };
        let (start, goal) = (number(ends[0])?, number(ends[1])?);
        let mut steps_at: Vec<Vec<usize>> = vec![Vec::new(); self.places.len()];
        for (i, step) in self.steps.iter().enumerate() {
            step.ends.iter().for_each(|&e| steps_at[e].push(i));
        }
        let beyond = |step: usize, from: usize| {
            let [a, b] = self.steps[step].ends;
            if a == from { b } else { a }
        };
        // How each place was reached.
        let mut reached: HashMap<usize, Option<usize>> = HashMap::from([(start, None)]);
        let mut open = vec![start];
        while let Some(at) = open.pop() {
            let came_by = reached[&at];
            for &step in steps_at[at].iter().filter(|&&s| came_by != Some(s)) {
                let next = beyond(step, at);
                if reached.insert(next, Some(step)).is_some() {
                    return None;
                }
                open.push(next);
            }
        }
        let mut way = Way::default();
        let mut at = goal;
        let mut trunk = vec![(goal, None)];
        while let Some(step) = *reached.get(&at)? {
            way.length += self.steps[step].length;
            way.delay += self.steps[step].delay;
            at = beyond(step, at);
            trunk.push((at, Some(step)));
        }
        let is_trunk = |step: usize| trunk.iter().any(|t| t.1 == Some(step));
        for &(at, _) in &trunk {
            for &first in steps_at[at].iter().filter(|&&s| !is_trunk(s)) {
                let (place, layer) = self.places[at];
                let mut stub = Stub { at: place, layer, items: Vec::new(), length: 0.0, delay: 0.0 };
                let mut open = vec![(first, at)];
                while let Some((step, from)) = open.pop() {
                    let Step { length, delay, item, layer, .. } = self.steps[step];
                    stub.length += length;
                    stub.delay += delay;
                    if let Some(item) = item {
                        if stub.items.is_empty() {
                            stub.layer = layer;
                        }
                        // Vias are several steps.
                        if !stub.items.iter().any(|i| i.node() == item.node()) {
                            stub.items.push(item);
                        }
                    }
                    let next = beyond(step, from);
                    open.extend(steps_at[next].iter().filter(|&&s| s != step).map(|&s| (s, next)));
                }
                if !stub.items.is_empty() {
                    way.stubs.push(stub);
                }
            }
        }
        Some(way)
    }
}

/// Tracks that end this close to another one's end, as a part of its length, do not divide it.
const NEAR_END: f64 = 1e-4;

/// Copper layers from front to back.
fn in_order(layers: LayerSet) -> Vec<Layer> {
    let mut all: Vec<Layer> = layers.iter().filter(|l| l.is_copper()).collect();
    all.sort_by_key(|l| l.copper_depth());
    all
}
