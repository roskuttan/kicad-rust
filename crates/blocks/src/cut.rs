//! Decides what goes into a block and what stays, and where the nets between them are cut.

use crate::flow::{NEVER, Network};
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_neat::picture::{Piece, What, pieces};
use ecad_schematic::{
    Design, Island, Item, LabelKind, PinKind, Power, Shape, Strength, Wiring, natural_order,
};
use ecad_sexpr::NodeId;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The grid of the drawing.
pub const STEP: Nm = 1_270_000;

/// A place where a net goes on in the other half.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub at: Pt,
    /// Where there is room for words: away from what is there.
    pub out: Pt,
    /// On the edge of the area that the block came from.
    pub on_edge: bool,
}

/// A part of a net that has to be connected to the rest.
#[derive(Clone, Copy, Debug)]
pub struct End {
    pub spot: Spot,
    /// A plain label that already has the name.
    pub label: Option<NodeId>,
}

/// A net that goes in and out of the block.
#[derive(Clone, Debug)]
pub struct Link {
    /// As files have it, with a slash as `{slash}`.
    pub name: String,
    pub shape: Shape,
    /// Whether a bus outside finds it by its name, so that the name must stay there.
    pub by_name: bool,
    pub is_bus: bool,
    pub inside: Vec<End>,
    pub outside: Vec<End>,
}

/// What makes a net the same everywhere.
#[derive(Clone, Debug)]
pub enum Sign {
    /// A power symbol to copy, and where it connects.
    Symbol(NodeId, Pt),
    Label(String),
}

/// A sign that one of the halves needs, as the only one is in the other half.
#[derive(Clone, Debug)]
pub struct Tip {
    pub inside: bool,
    pub spot: Spot,
    pub sign: Sign,
}

#[derive(Default, Debug)]
pub struct Plan {
    /// Items that go into the block as they are.
    pub moved: Vec<NodeId>,
    /// Wires that are cut or not needed any more.
    pub gone: Vec<NodeId>,
    /// What is left of them. The last says whether it is a bus.
    pub inner: Vec<([Pt; 2], bool)>,
    pub outer: Vec<([Pt; 2], bool)>,
    pub links: Vec<Link>,
    pub tips: Vec<Tip>,
    /// The area that the block came from.
    pub area: Rect,
}

struct Terminal {
    vertex: usize,
    inside: bool,
    at: Pt,
    out: Pt,
    pin: Option<(usize, usize)>,
}

/// Something that names a net.
struct Name {
    vertex: usize,
    text: String,
    strength: Strength,
    node: NodeId,
    is_label: bool,
    is_symbol: bool,
}

struct Segment {
    line: usize,
    ends: [usize; 2],
    /// Crosses the edge of the area, and has no length.
    on_edge: bool,
    cost: u32,
}

/// The wires of an island as a graph.
#[derive(Default)]
struct Web {
    at: Vec<Pt>,
    by_point: HashMap<Pt, usize>,
    segments: Vec<Segment>,
    /// Ends of the net. Each is a node of its own, so it can be cut off from the wire.
    terminals: Vec<Terminal>,
    names: Vec<Name>,
    /// Marks and signs that go with the place they are at, and whether it is only a dot.
    others: Vec<(usize, NodeId, bool)>,
    /// Terminals that no wire joins, but the part that they are on.
    bridges: Vec<[usize; 2]>,
    is_bus: bool,
    /// By vertex, and then by terminal.
    side: Vec<bool>,
}

impl Web {
    fn vertex(&mut self, p: Pt) -> usize {
        *self.by_point.entry(p).or_insert_with(|| {
            self.at.push(p);
            self.at.len() - 1
        })
    }

    fn is_cut(&self) -> bool {
        self.terminals.iter().any(|t| t.inside) && self.terminals.iter().any(|t| !t.inside)
    }
}

fn unit(p: Pt) -> Pt {
    if p.x.abs() >= p.y.abs() { pt(p.x.signum(), 0) } else { pt(0, p.y.signum()) }
}

fn back(p: Pt) -> Pt {
    pt(-p.x, -p.y)
}

fn on_line(a: Pt, b: Pt, p: Pt) -> bool {
    let d = (b - a).vec();
    let to = (p - a).vec();
    let long = d.dot(d);
    if long == 0.0 {
        return false;
    }
    let t = to.dot(d) / long;
    (0.0..=1.0).contains(&t) && (to - d.scaled(t)).length() <= 180.0
}

/// A part of a net in one of the halves.
#[derive(Default)]
struct Half {
    web: usize,
    inside: bool,
    vertices: Vec<usize>,
    terminals: Vec<usize>,
    /// Where it was cut off.
    cuts: Vec<(usize, Spot)>,
    names: Vec<usize>,
}

struct Union(Vec<usize>);

impl Union {
    fn new(n: usize) -> Union {
        Union((0..n).collect())
    }

    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b)] = a.min(b);
    }
}

/// The area of the chosen parts with what only they are connected to.
fn area(design: &Design, sheet: usize, all: &[Piece], chosen: &HashSet<NodeId>) -> Rect {
    let bodies = all.iter().filter(|p| p.what == What::Body && chosen.contains(&p.owner));
    let mut area = bodies.fold(Rect::EMPTY, |a, p| a.union(p.area));
    for i in design.sheets[sheet].parts.clone() {
        let part = &design.parts[i];
        if chosen.contains(&design.symbol(part).node) {
            area = area.union(Rect::of(design.pins(part).map(|p| p.at)));
        }
    }
    let down = |v: Nm| v.div_euclid(STEP) * STEP;
    let up = |v: Nm| -(-v).div_euclid(STEP) * STEP;
    // Where nothing runs along the edge, and nothing is on it, wires can be cut there.
    let page = design.page(sheet);
    let mut points: Vec<Pt> = page.lines.iter().flat_map(|l| [l.from, l.to]).collect();
    points.extend(page.labels.iter().map(|l| l.at));
    points.extend(page.sheets.iter().flat_map(|s| &s.pins).map(|p| p.at));
    let parts = design.sheets[sheet].parts.clone().map(|i| &design.parts[i]);
    points.extend(parts.flat_map(|p| design.pins(p)).map(|p| p.at));
    let edge = |start: Nm, way: Nm, level: bool| {
        let across = |p: &Pt| if level { (p.y, p.x) } else { (p.x, p.y) };
        let (low, high) = (across(&area.min).1 - 2 * STEP, across(&area.max).1 + 2 * STEP);
        let count = |at: Nm| {
            let on = |p: &&Pt| across(p).0 == at && low <= across(p).1 && across(p).1 <= high;
            points.iter().filter(on).count()
        };
        let tries = (1..=4).map(|k| start + way * k * STEP);
        tries.min_by_key(|at| count(*at)).unwrap_or(start + way * STEP)
    };
    Rect {
        min: pt(edge(down(area.min.x), -1, false), edge(down(area.min.y), -1, true)),
        max: pt(edge(up(area.max.x), 1, false), edge(up(area.max.y), 1, true)),
    }
}

pub struct Cutter<'a> {
    design: &'a Design,
    sheet: usize,
    chosen: HashSet<NodeId>,
    wiring: &'a Wiring,
    area: Rect,
    /// Buses that go into the block, by their island.
    buses: HashSet<usize>,
    /// The island of the bus that each entry is on.
    bus_of: HashMap<u32, usize>,
}

impl<'a> Cutter<'a> {
    /// `chosen` are symbols, sheets and whatever else was selected.
    pub fn new(
        design: &'a Design,
        wiring: &'a Wiring,
        sheet: usize,
        chosen: HashSet<NodeId>,
    ) -> Cutter<'a> {
        let area = area(design, sheet, &pieces(design, sheet), &chosen);
        let mut bus_of = HashMap::new();
        let islands = &wiring.islands[sheet];
        let mut of_line: HashMap<Item, usize> = HashMap::new();
        for (i, island) in islands.iter().enumerate().filter(|(_, i)| i.has_bus) {
            of_line.extend(island.items.iter().map(|item| (*item, i)));
        }
        for (entry, bus) in islands.iter().flat_map(|i| &i.from_bus) {
            if let (Item::BusEntry(e), Some(i)) = (entry, of_line.get(bus)) {
                bus_of.insert(*e, *i);
            }
        }
        let mut cutter =
            Cutter { design, sheet, chosen, wiring, area, buses: HashSet::new(), bus_of };
        cutter.buses = cutter.moving_buses();
        cutter
    }

    /// Whether an item is an end of its net, and in which half. `None` for those that go with
    /// what they are on.
    fn half_of(&self, item: Item) -> Option<bool> {
        let page = self.design.page(self.sheet);
        match item {
            Item::Pin { part, .. } => {
                let symbol = self.design.symbol(&self.design.parts[part as usize]);
                // Those of old libraries only show it by their number.
                let is_sign = page.lib(symbol).is_some_and(|l| l.power != Power::No)
                    || self.design.is_virtual(part as usize);
                (!is_sign).then(|| self.chosen.contains(&symbol.node))
            }
            Item::SheetPin { sheet, .. } => {
                Some(self.chosen.contains(&page.sheets[sheet as usize].node))
            }
            Item::Label(l) => {
                (page.labels[l as usize].kind == LabelKind::Hierarchical).then_some(false)
            }
            Item::BusEntry(e) => Some(self.bus_of.get(&e).is_some_and(|b| self.buses.contains(b))),
            _ => None,
        }
    }

    /// A bus goes into the block if nothing outside is on it.
    fn moving_buses(&self) -> HashSet<usize> {
        let islands = &self.wiring.islands[self.sheet];
        let is_entry = |i: &Item| matches!(i, Item::BusEntry(_));
        let ends = |i: &Island| -> Vec<bool> {
            i.items.iter().filter(|i| !is_entry(i)).filter_map(|i| self.half_of(*i)).collect()
        };
        let in_bus = |i: &Island| {
            let uses = i.net.and_then(|n| self.wiring.in_buses.get(&n));
            uses.is_some_and(|u| u.iter().any(|(s, _)| *s == self.sheet))
        };
        if islands.iter().any(|i| !i.has_bus && in_bus(i) && ends(i).contains(&false)) {
            return HashSet::new();
        }
        let mut moving = HashSet::new();
        for (b, bus) in islands.iter().enumerate().filter(|(_, i)| i.has_bus) {
            let mut all = ends(bus);
            let mut others = false;
            for island in islands {
                let on: Vec<Option<&usize>> = (island.items.iter())
                    .filter_map(|i| match i {
                        Item::BusEntry(e) => Some(self.bus_of.get(e)),
                        _ => None,
                    })
                    .collect();
                if on.contains(&Some(&b)) {
                    others |= on.iter().any(|o| *o != Some(&b));
                    all.extend(ends(island));
                }
            }
            let is_global = bus.drivers.iter().any(|d| d.strength >= Strength::GlobalPower);
            if all.contains(&true) && !all.contains(&false) && !is_global && !others {
                moving.insert(b);
            }
        }
        moving
    }

    fn web(&self, index: usize) -> Web {
        let design = self.design;
        let page = design.page(self.sheet);
        let island = &self.wiring.islands[self.sheet][index];
        let mut web = Web { is_bus: island.has_bus, ..Web::default() };
        let driver = |item: &Item| island.drivers.iter().find(|d| d.item == *item);
        let mut lines = Vec::new();
        for item in &island.items {
            let half = self.half_of(*item);
            let (at, node) = match *item {
                Item::Line(l) => {
                    let line = &page.lines[l as usize];
                    web.vertex(line.from);
                    web.vertex(line.to);
                    lines.push(l as usize);
                    continue;
                }
                Item::Pin { part, pin } => {
                    let p = &design.parts[part as usize];
                    let symbol = design.symbol(p);
                    let Some(placed) = design.pin(p, pin as usize) else { continue };
                    let (x, y) =
                        [(-1, 0), (0, 1), (1, 0), (0, -1)][usize::from(placed.pin.angle / 90 % 4)];
                    let vertex = web.vertex(placed.at);
                    if let Some(d) = driver(item).filter(|d| d.strength > Strength::SheetPin) {
                        web.names.push(Name {
                            vertex,
                            text: d.name.clone(),
                            strength: d.strength,
                            node: symbol.node,
                            is_label: false,
                            is_symbol: half.is_none(),
                        });
                    }
                    if let Some(inside) = half {
                        web.terminals.push(Terminal {
                            vertex,
                            inside,
                            at: placed.at,
                            out: symbol.turn.apply(pt(x, y)),
                            pin: Some((part as usize, pin as usize)),
                        });
                        continue;
                    }
                    (placed.at, symbol.node)
                }
                Item::SheetPin { sheet, pin } => {
                    let sheet = &page.sheets[sheet as usize];
                    let pin = &sheet.pins[pin as usize];
                    let middle = sheet.at + pt(sheet.size.x / 2, sheet.size.y / 2);
                    let out = if pin.vertical {
                        pt(0, (pin.at.y - middle.y).signum())
                    } else {
                        pt((pin.at.x - middle.x).signum(), 0)
                    };
                    let vertex = web.vertex(pin.at);
                    let inside = half == Some(true);
                    web.terminals.push(Terminal { vertex, inside, at: pin.at, out, pin: None });
                    continue;
                }
                Item::Label(l) => {
                    let label = &page.labels[l as usize];
                    let vertex = web.vertex(label.at);
                    if let Some(d) = driver(item) {
                        web.names.push(Name {
                            vertex,
                            text: d.name.clone(),
                            strength: d.strength,
                            node: label.node,
                            is_label: label.kind == LabelKind::Local,
                            is_symbol: false,
                        });
                    }
                    if half.is_some() {
                        let out = pt(0, 0);
                        let at = label.at;
                        web.terminals.push(Terminal { vertex, inside: false, at, out, pin: None });
                    }
                    (label.at, label.node)
                }
                Item::BusEntry(e) => {
                    let entry = &page.bus_entries[e as usize];
                    let inside = half == Some(true);
                    for at in [entry.from, entry.to] {
                        let vertex = web.vertex(at);
                        let out = pt(0, 0);
                        web.terminals.push(Terminal { vertex, inside, at, out, pin: None });
                    }
                    (entry.from, entry.node)
                }
                Item::Directive(d) => {
                    let d = &page.directives[d as usize];
                    (d.at, d.node)
                }
                Item::Junction(j) => {
                    let j = &page.junctions[j as usize];
                    (j.at, j.node)
                }
                Item::NoConnect(n) => {
                    let n = &page.no_connects[n as usize];
                    (n.at, n.node)
                }
            };
            let vertex = web.vertex(at);
            web.others.push((vertex, node, matches!(item, Item::Junction(_))));
        }
        if island.has_bus {
            let inside = self.buses.contains(&index);
            let on = self.bus_of.iter().filter(|(_, b)| **b == index).map(|(e, _)| *e);
            for e in on.collect::<BTreeSet<_>>() {
                let entry = &page.bus_entries[e as usize];
                for at in [entry.from, entry.to] {
                    if lines.iter().any(|l| on_line(page.lines[*l].from, page.lines[*l].to, at)) {
                        let vertex = web.vertex(at);
                        let out = pt(0, 0);
                        web.terminals.push(Terminal { vertex, inside, at, out, pin: None });
                    }
                }
            }
        }
        let points = web.at.clone();
        for l in lines {
            let (a, b) = (page.lines[l].from, page.lines[l].to);
            if a == b {
                continue;
            }
            let far = |p: Pt| (p - a).vec().dot((b - a).vec());
            let mut on: Vec<usize> =
                (0..points.len()).filter(|i| on_line(a, b, points[*i])).collect();
            on.sort_by(|x, y| far(points[*x]).total_cmp(&far(points[*y])));
            for w in on.windows(2) {
                let mut from = w[0];
                for q in self.crossings(points[w[0]], points[w[1]]) {
                    web.at.extend([q, q]);
                    let [one, two] = [web.at.len() - 2, web.at.len() - 1];
                    web.segments.push(Segment {
                        line: l,
                        ends: [from, one],
                        on_edge: false,
                        cost: 10,
                    });
                    web.segments.push(Segment {
                        line: l,
                        ends: [one, two],
                        on_edge: true,
                        cost: 1,
                    });
                    from = two;
                }
                web.segments.push(Segment {
                    line: l,
                    ends: [from, w[1]],
                    on_edge: false,
                    cost: 10,
                });
            }
        }
        let mut wired = Union::new(web.at.len());
        web.segments.iter().for_each(|s| wired.join(s.ends[0], s.ends[1]));
        let mut first: HashMap<usize, usize> = HashMap::new();
        for (i, t) in web.terminals.iter().enumerate() {
            let Some((part, _)) = t.pin else { continue };
            let one = *first.entry(part).or_insert(i);
            let (a, b) = (web.terminals[one].vertex, t.vertex);
            if wired.find(a) != wired.find(b) {
                wired.join(a, b);
                web.bridges.push([one, i]);
            }
        }
        web
    }

    /// Where a straight line crosses the edge of the area.
    fn crossings(&self, a: Pt, b: Pt) -> Vec<Pt> {
        let (min, max) = (self.area.min, self.area.max);
        let within = |v: Nm, x: Nm, y: Nm| x.min(y) < v && v < x.max(y);
        let mut all: Vec<Pt> = if a.y == b.y && within(a.y, min.y, max.y) {
            [min.x, max.x]
                .into_iter()
                .filter(|x| within(*x, a.x, b.x))
                .map(|x| pt(x, a.y))
                .collect()
        } else if a.x == b.x && within(a.x, min.x, max.x) {
            [min.y, max.y]
                .into_iter()
                .filter(|y| within(*y, a.y, b.y))
                .map(|y| pt(a.x, y))
                .collect()
        } else {
            Vec::new()
        };
        all.sort_by_key(|p| i64::from((p.x - a.x).abs()) + i64::from((p.y - a.y).abs()));
        all
    }

    pub fn plan(&self) -> Plan {
        let page = self.design.page(self.sheet);
        let islands = &self.wiring.islands[self.sheet];
        let mut webs: Vec<Web> = (0..islands.len()).map(|i| self.web(i)).collect();
        // If others are in the area too, only what was chosen itself goes along.
        let is_clear = !webs.iter().flat_map(|w| &w.terminals).any(|t| {
            let a = &self.area;
            !t.inside
                && (a.min.x < t.at.x && t.at.x < a.max.x)
                && (a.min.y < t.at.y && t.at.y < a.max.y)
        });
        let mut plan = Plan { area: self.area, ..Plan::default() };
        for web in &mut webs {
            self.split(web, is_clear);
        }

        // The halves of each net, and which belong together.
        let mut halves: Vec<Half> = Vec::new();
        let mut first_of_web = Vec::new();
        for (w, web) in webs.iter().enumerate() {
            first_of_web.push(halves.len());
            halves.extend(self.halves(w, web));
        }
        let name = |h: &Half, i: usize| -> (&str, Strength) {
            let n: &Name = &webs[h.web].names[i];
            (n.text.as_str(), n.strength)
        };
        let is_local = |s: Strength| {
            matches!(s, Strength::HierarchicalLabel | Strength::LocalLabel | Strength::LocalPower)
        };
        let mut groups = Union::new(halves.len());
        // Within one half of the page, only names join.
        let mut ends = Union::new(halves.len());
        let mut known: HashMap<&str, usize> = HashMap::new();
        let mut known_on: HashMap<(&str, bool), usize> = HashMap::new();
        for (i, h) in halves.iter().enumerate() {
            if webs[h.web].is_cut() {
                groups.join(first_of_web[h.web], i);
            }
            for (text, _) in h.names.iter().map(|n| name(h, *n)).filter(|n| is_local(n.1)) {
                groups.join(*known.entry(text).or_insert(i), i);
                ends.join(*known_on.entry((text, h.inside)).or_insert(i), i);
            }
        }
        let mut by_group: BTreeMap<usize, BTreeMap<usize, Vec<usize>>> = BTreeMap::new();
        for i in 0..halves.len() {
            by_group.entry(groups.find(i)).or_default().entry(ends.find(i)).or_default().push(i);
        }
        let bus_stays =
            islands.iter().enumerate().any(|(i, b)| b.has_bus && !self.buses.contains(&i));
        // The places of each half that are used, which are not to be trimmed.
        let mut used: HashMap<usize, usize> = HashMap::new();
        let mut made: BTreeSet<String> = BTreeSet::new();
        for group in by_group.values() {
            let all = || group.values().flatten().map(|h| &halves[*h]);
            let has = |inside: bool| all().any(|h| h.inside == inside);
            if !has(true) {
                continue;
            }
            let in_bus = |h: &Half| {
                let uses = islands[h.web].net.and_then(|n| self.wiring.in_buses.get(&n));
                uses.is_some_and(|u| u.iter().any(|(s, _)| *s == self.sheet))
            };
            let by_bus = bus_stays && all().any(|h| !h.names.is_empty() && in_bus(h));
            if !has(false) && !by_bus {
                continue;
            }
            let signs: Vec<&Name> = all()
                .flat_map(|h| h.names.iter().map(|n| &webs[h.web].names[*n]))
                .filter(|n| n.strength >= Strength::GlobalPower)
                .collect();
            let mut place = |set: &[usize]| -> Option<Spot> {
                let cuts = set.iter().flat_map(|h| halves[*h].cuts.iter().map(move |c| (*h, c)));
                let (half, (vertex, spot)) = cuts.min_by_key(|(_, (_, s))| !s.on_edge)?;
                used.insert(half, *vertex);
                Some(*spot)
            };
            if !signs.is_empty() {
                // It is the same everywhere, so each side only needs a sign that says so.
                let upright = |n: &&&Name| {
                    let symbol = page.symbols.iter().find(|s| s.node == n.node);
                    !symbol.is_some_and(|s| s.turn == ecad_schematic::Turn::NONE)
                };
                let model = signs.iter().filter(|n| n.is_symbol).min_by_key(upright);
                let sign = match model {
                    Some(n) => Sign::Symbol(n.node, webs_at(&webs, n)),
                    None => Sign::Label(signs[0].text.clone()),
                };
                for set in group.values() {
                    let has_sign = set.iter().any(|h| {
                        let mut names = halves[*h].names.iter().map(|n| name(&halves[*h], *n));
                        names.any(|n| n.1 >= Strength::GlobalPower)
                    });
                    if has_sign {
                        continue;
                    }
                    if let Some(spot) = place(set).or_else(|| self.at_name(&webs, &halves, set, ""))
                    {
                        let inside = halves[set[0]].inside;
                        plan.tips.push(Tip { inside, spot, sign: sign.clone() });
                    }
                }
                continue;
            }
            let is_bus = all().any(|h| webs[h.web].is_bus);
            let labels = |inside: bool| {
                all()
                    .filter(move |h| h.inside == inside)
                    .flat_map(|h| h.names.iter().map(|n| name(h, *n)))
                    .filter(|n| is_local(n.1))
                    .map(|n| n.0.to_owned())
            };
            let given = labels(true).chain(labels(false)).next();
            let pins: Vec<(usize, usize, bool)> = all()
                .flat_map(|h| h.terminals.iter().map(|t| &webs[h.web].terminals[*t]))
                .filter_map(|t| t.pin.map(|(part, pin)| (part, pin, t.inside)))
                .collect();
            let text = given.unwrap_or_else(|| {
                if is_bus {
                    let drivers = all().flat_map(|h| &islands[h.web].drivers);
                    let own = drivers.map(|d| d.name.clone()).next();
                    return own.unwrap_or_default();
                }
                let name = self.new_name(&pins, &made);
                made.insert(name.clone());
                name
            });
            let mut link = Link {
                shape: self.shape(&pins),
                by_name: by_bus,
                is_bus,
                name: text.clone(),
                inside: Vec::new(),
                outside: Vec::new(),
            };
            for set in group.values() {
                let names = set.iter().flat_map(|h| halves[*h].names.iter().map(|n| (*h, *n)));
                let names = names.map(|(h, n)| &webs[halves[h].web].names[n]);
                let label = names.filter(|n| is_local(n.strength)).find(|n| n.text == text);
                let spot = place(set).or_else(|| self.at_name(&webs, &halves, set, &text));
                let Some(spot) = spot else { continue };
                let label = label.filter(|l| l.is_label).map(|l| l.node);
                let end = End { spot, label };
                if halves[set[0]].inside { link.inside.push(end) } else { link.outside.push(end) }
            }
            plan.links.push(link);
        }

        // What happens to each item.
        let mut fate: BTreeMap<usize, Vec<Option<bool>>> = BTreeMap::new();
        for (w, web) in webs.iter().enumerate() {
            for (vertex, node, _) in &web.others {
                if web.side[*vertex] {
                    plan.moved.push(*node);
                }
            }
            let own =
                halves.iter().enumerate().skip(first_of_web[w]).take_while(|(_, h)| h.web == w);
            let kept = trim(web, own, &used);
            for (s, seg) in web.segments.iter().enumerate() {
                let [a, b] = seg.ends;
                let side = (kept[s] && web.side[a] == web.side[b]).then_some(web.side[a]);
                fate.entry(seg.line).or_default().push(side);
            }
        }
        let mut place_in: HashMap<usize, usize> = HashMap::new();
        for (web, seg) in webs.iter().flat_map(|w| w.segments.iter().map(move |s| (w, s))) {
            let sides = &fate[&seg.line];
            let k = *place_in.entry(seg.line).and_modify(|k| *k += 1).or_insert(0);
            if sides.iter().all(|s| *s == Some(true)) {
                if k == 0 {
                    plan.moved.push(page.lines[seg.line].node);
                }
                continue;
            }
            if sides.iter().all(|s| *s == Some(false)) {
                continue;
            }
            if k == 0 {
                plan.gone.push(page.lines[seg.line].node);
            }
            let Some(inside) = sides[k] else { continue };
            let list = if inside { &mut plan.inner } else { &mut plan.outer };
            let [a, b] = seg.ends.map(|e| web.at[e]);
            match list
                .last_mut()
                .filter(|(l, _)| k > 0 && sides[k - 1] == Some(inside) && l[1] == a)
            {
                Some((l, _)) => l[1] = b,
                None => list.push(([a, b], page.lines[seg.line].is_bus)),
            }
        }
        let empty = |l: &([Pt; 2], bool)| l.0[0] != l.0[1];
        plan.inner.retain(empty);
        plan.outer.retain(empty);
        self.rest(is_clear, &mut plan);
        plan.links.sort_by(|a, b| natural_order(&a.name, &b.name));
        plan
    }

    /// A place for a label on wires that have a name already, but no end that was cut: where a
    /// wire ends, or else where the name is.
    fn at_name(&self, webs: &[Web], halves: &[Half], set: &[usize], text: &str) -> Option<Spot> {
        let names = || set.iter().flat_map(|h| halves[*h].names.iter().map(|n| (*h, *n)));
        let own = names().find(|(h, n)| webs[halves[*h].web].names[*n].text == text);
        let (h, n) = own.or_else(|| names().next())?;
        let (half, web) = (&halves[h], &webs[halves[h].web]);
        let name = &web.names[n];
        // Where wires and pins lead from a place.
        let ways = |v: usize| -> Vec<Pt> {
            let on = web.segments.iter().filter(|s| s.ends.contains(&v));
            let other = |s: &Segment| if s.ends[0] == v { s.ends[1] } else { s.ends[0] };
            let wires = on.map(|s| unit(web.at[other(s)] - web.at[v]));
            let pins = web.terminals.iter().filter(|t| t.vertex == v).map(|t| back(t.out));
            wires.chain(pins).collect()
        };
        let is_end = |v: &usize| {
            let taken = web.terminals.iter().any(|t| t.vertex == *v)
                || web.others.iter().any(|o| o.0 == *v && o.1 != name.node);
            !taken && ways(*v).len() == 1
        };
        let near = |v: &usize| {
            let d = web.at[*v] - web.at[name.vertex];
            (*v != name.vertex, i64::from(d.x.abs()) + i64::from(d.y.abs()))
        };
        if let Some(v) = half.vertices.iter().copied().filter(is_end).min_by_key(near) {
            return Some(Spot { at: web.at[v], out: back(ways(v)[0]), on_edge: false });
        }
        let taken = ways(name.vertex);
        let own = self.label_way(name.node);
        let all = [own, back(own), pt(0, 1), pt(0, -1), pt(1, 0), pt(-1, 0)];
        let out = all.into_iter().find(|w| !taken.contains(w)).unwrap_or(own);
        Some(Spot { at: web.at[name.vertex], out, on_edge: false })
    }

    /// Items that nothing is connected to.
    fn rest(&self, is_clear: bool, plan: &mut Plan) {
        let page = self.design.page(self.sheet);
        let symbols = page.symbols.iter().map(|s| s.node);
        let sheets = page.sheets.iter().map(|s| s.node);
        let drawings = page.drawings.iter().map(|d| d.node);
        let others = page.others.iter().filter(|(head, _)| head == "image" || head == "group");
        let all = symbols.chain(sheets).chain(drawings).chain(others.map(|o| o.1));
        plan.moved.extend(all.filter(|n| self.chosen.contains(n)));
        if is_clear {
            let fits = |a: &Rect| self.area.contains(a.min) && self.area.contains(a.max);
            let notes = pieces(self.design, self.sheet);
            let notes = notes.iter().filter(|p| p.what == What::Note && fits(&p.area));
            let known: HashSet<NodeId> = page.drawings.iter().map(|d| d.node).collect();
            plan.moved.extend(notes.map(|p| p.node).filter(|n| known.contains(n)));
        }
        let mut seen = HashSet::new();
        plan.moved.retain(|n| seen.insert(*n));
    }

    /// Finds out which half each place of an island is in.
    fn split(&self, web: &mut Web, is_clear: bool) {
        let count = web.at.len();
        if !web.is_cut() {
            let inside = match web.terminals.first() {
                Some(t) => t.inside,
                None => {
                    let page = self.design.page(self.sheet);
                    let lines = web.segments.iter().map(|s| page.lines[s.line].node);
                    let mut nodes = web.others.iter().map(|o| o.1).chain(lines);
                    nodes.any(|n| self.chosen.contains(&n))
                        || (is_clear && web.at.iter().all(|p| self.area.contains(*p)))
                }
            };
            web.side = vec![inside; count + web.terminals.len()];
            return;
        }
        let mut net = Network::default();
        for _ in 0..count + web.terminals.len() {
            net.node();
        }
        let (source, sink) = (net.node(), net.node());
        for s in &web.segments {
            net.join(s.ends[0], s.ends[1], s.cost);
        }
        for [a, b] in &web.bridges {
            net.join(count + a, count + b, NEVER);
        }
        for (i, t) in web.terminals.iter().enumerate() {
            net.join(count + i, if t.inside { source } else { sink }, NEVER);
            net.join(count + i, t.vertex, if t.pin.is_some() || t.inside { 30 } else { NEVER });
        }
        web.side = net.cut(source, sink);
        web.side.truncate(count + web.terminals.len());
    }

    fn halves(&self, index: usize, web: &Web) -> Vec<Half> {
        let count = web.at.len();
        let mut union = Union::new(web.side.len());
        for s in web.segments.iter().filter(|s| web.side[s.ends[0]] == web.side[s.ends[1]]) {
            union.join(s.ends[0], s.ends[1]);
        }
        for [a, b] in &web.bridges {
            union.join(count + a, count + b);
        }
        for (i, t) in web.terminals.iter().enumerate() {
            if web.side[t.vertex] == t.inside {
                union.join(t.vertex, count + i);
            }
        }
        let mut all: BTreeMap<usize, Half> = BTreeMap::new();
        for (i, inside) in web.side.iter().enumerate() {
            let half = all.entry(union.find(i)).or_default();
            (half.web, half.inside) = (index, *inside);
            if i < count { half.vertices.push(i) } else { half.terminals.push(i - count) }
        }
        for (i, n) in web.names.iter().enumerate() {
            // The name of a hidden pin stays with the pin.
            let own = web.terminals.iter().position(|t| {
                let node = t.pin.map(|p| self.design.symbol(&self.design.parts[p.0]).node);
                !n.is_label && !n.is_symbol && node == Some(n.node) && t.vertex == n.vertex
            });
            let at = own.map_or(n.vertex, |t| count + t);
            all.entry(union.find(at)).or_default().names.push(i);
        }
        for s in web.segments.iter().filter(|s| web.side[s.ends[0]] != web.side[s.ends[1]]) {
            for [a, b] in [s.ends, [s.ends[1], s.ends[0]]] {
                let out = if s.on_edge {
                    self.way_out(web.at[a], web.side[a])
                } else {
                    unit(web.at[b] - web.at[a])
                };
                let spot = Spot { at: web.at[a], out, on_edge: s.on_edge };
                all.entry(union.find(a)).or_default().cuts.push((a, spot));
            }
        }
        for (i, t) in
            web.terminals.iter().enumerate().filter(|(_, t)| web.side[t.vertex] != t.inside)
        {
            let spot = |out| Spot { at: t.at, out, on_edge: false };
            all.entry(union.find(count + i)).or_default().cuts.push((count + i, spot(t.out)));
            let half = all.entry(union.find(t.vertex)).or_default();
            half.cuts.push((t.vertex, spot(back(t.out))));
        }
        // Wire between two cuts that leads nowhere is not needed.
        let useful = |h: &Half| h.cuts.is_empty() || !h.terminals.is_empty() || !h.names.is_empty();
        all.into_values().filter(useful).collect()
    }

    /// Across the edge of the area, away from the half that this end is in.
    fn way_out(&self, p: Pt, inside: bool) -> Pt {
        let a = &self.area;
        let out = match p {
            _ if p.x == a.min.x => pt(-1, 0),
            _ if p.x == a.max.x => pt(1, 0),
            _ if p.y == a.min.y => pt(0, -1),
            _ => pt(0, 1),
        };
        if inside { out } else { back(out) }
    }

    fn label_way(&self, node: NodeId) -> Pt {
        let doc = &self.design.page(self.sheet).doc;
        let angle = doc.find(node, "at").and_then(|a| doc.arg(a, 2)).map_or("0", |a| doc.raw(a));
        match angle {
            "90" => pt(0, -1),
            "180" => pt(-1, 0),
            "270" => pt(0, 1),
            _ => pt(1, 0),
        }
    }

    /// A name for a net without one, from the pin of the chip that is on it.
    fn new_name(&self, pins: &[(usize, usize, bool)], made: &BTreeSet<String>) -> String {
        let design = self.design;
        let size = |part: usize| {
            let p = &design.parts[part];
            design.page(p.sheet).lib(design.symbol(p)).map_or(0, |l| l.pins.len())
        };
        // Of two chips, the one in the block tells best what the pin of the block does.
        let best = pins.iter().max_by_key(|p| (size(p.0), p.2, std::cmp::Reverse((p.0, p.1))));
        let placed = best.and_then(|b| design.pin(&design.parts[b.0], b.1).map(|p| (b.0, p)));
        let base = placed.map_or("IO".to_owned(), |(part, p)| {
            let says_little = |n: &str| {
                n.is_empty()
                    || n == "~"
                    || n.starts_with("Pin_")
                    || n.chars().all(|c| c.is_ascii_digit())
            };
            let name = p.name.split(['/', '(']).next().unwrap_or("");
            if size(part) < 3 || says_little(name) {
                format!("{}_{}", design.parts[part].reference.trim_end_matches('?'), p.pin.number)
            } else {
                name.replace("~{", "n").chars().filter(|c| !"{}~".contains(*c)).collect()
            }
        });
        let clean: String = base
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || "+-_".contains(c) { c } else { '_' })
            .collect();
        let page = design.page(self.sheet);
        let taken = |n: &str| {
            made.contains(n)
                || page.labels.iter().any(|l| l.text == n)
                || self.wiring.nets.all.iter().any(|net| net.name.rsplit('/').next() == Some(n))
        };
        let more = (2..).map(|k| format!("{clean}_{k}"));
        std::iter::once(clean.clone()).chain(more).find(|n| !taken(n)).unwrap_or(clean)
    }

    /// Which way the signal goes, seen from the outside.
    fn shape(&self, pins: &[(usize, usize, bool)]) -> Shape {
        let (mut takes, mut gives) = ([false; 2], [false; 2]);
        for &(part, pin, inside) in pins {
            let Some(p) = self.design.pin(&self.design.parts[part], pin) else { continue };
            let i = usize::from(inside);
            match p.kind {
                PinKind::Input | PinKind::PowerIn => takes[i] = true,
                PinKind::Output
                | PinKind::PowerOut
                | PinKind::OpenCollector
                | PinKind::OpenEmitter => gives[i] = true,
                PinKind::Bidirectional | PinKind::TriState => (takes[i], gives[i]) = (true, true),
                _ => {}
            }
        }
        match (gives[1], takes[1], gives[0], takes[0]) {
            (true, true, ..) => Shape::Bidirectional,
            (true, false, ..) => Shape::Output,
            (false, true, ..) => Shape::Input,
            (_, _, true, false) => Shape::Input,
            (_, _, false, true) => Shape::Output,
            _ => Shape::Passive,
        }
    }
}

fn webs_at(webs: &[Web], name: &Name) -> Pt {
    let own = webs.iter().find(|w| w.names.iter().any(|n| std::ptr::eq(n, name)));
    own.map_or(pt(0, 0), |w| w.at[name.vertex])
}

/// Which wires are still needed. Those that only led to a cut that nothing uses are not.
fn trim<'h>(
    web: &Web,
    halves: impl Iterator<Item = (usize, &'h Half)>,
    used: &HashMap<usize, usize>,
) -> Vec<bool> {
    let mut kept = vec![!web.is_cut(); web.segments.len()];
    if !web.is_cut() {
        return kept;
    }
    // Dots are not a reason to keep a wire.
    let mut fixed: HashSet<usize> = web.others.iter().filter(|o| !o.2).map(|o| o.0).collect();
    fixed.extend(web.terminals.iter().filter(|t| web.side[t.vertex] == t.inside).map(|t| t.vertex));
    for (i, half) in halves {
        let mine: HashSet<usize> = half.vertices.iter().copied().collect();
        for (s, seg) in web.segments.iter().enumerate() {
            kept[s] = kept[s] || seg.ends.iter().all(|e| mine.contains(e));
        }
        let place = used.get(&i);
        let mut open: Vec<usize> =
            half.cuts.iter().map(|c| c.0).filter(|v| *v < web.at.len()).collect();
        while let Some(v) = open.pop() {
            if fixed.contains(&v) || place == Some(&v) {
                continue;
            }
            let on = |s: &usize| kept[*s] && web.segments[*s].ends.contains(&v);
            let ways: Vec<usize> = (0..kept.len()).filter(on).collect();
            if let [only] = ways[..] {
                kept[only] = false;
                let [a, b] = web.segments[only].ends;
                open.push(if a == v { b } else { a });
            }
        }
    }
    kept
}
