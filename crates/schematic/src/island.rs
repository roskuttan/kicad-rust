//! What touches what on one sheet. Port of the first half of `CONNECTION_GRAPH`.

use crate::area::Area;
use crate::design::{Design, PlacedPin};
use ecad_sexpr::markup::escape_net_name;
use crate::model::*;
use ecad_geom::{Nm, Pt};
use std::collections::HashMap;

/// Something that can be part of a net, by its place in the page or in the design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item {
    /// Index into `Design::parts`, and into the pins of its library symbol.
    Pin { part: u32, pin: u32 },
    /// Index into `Page::sheets`, and into its pins.
    SheetPin { sheet: u32, pin: u32 },
    Label(u32),
    /// Gives its net a class.
    Directive(u32),
    Line(u32),
    BusEntry(u32),
    Junction(u32),
    NoConnect(u32),
}

/// How strongly an item names the net it is on. Later ones win.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    None,
    Pin,
    SheetPin,
    /// From here on, equal names on a sheet mean the same net.
    HierarchicalLabel,
    LocalLabel,
    LocalPower,
    /// From here on, equal names mean the same net everywhere.
    GlobalPower,
    GlobalLabel,
}

/// An item that can name its net.
#[derive(Debug, Clone)]
pub struct Driver {
    pub item: Item,
    pub strength: Strength,
    /// Escaped, and without the sheets.
    pub name: String,
    /// Whether the names of the sheets go in front.
    pub with_path: bool,
    /// Pins on power symbols go before hidden power pins of other symbols.
    pub on_power_symbol: bool,
    pub output: bool,
    /// Decides between equal names, so that they do not depend on the order in the file.
    pub identity: (String, String, u32, (Nm, Nm)),
}

/// A set of touching items on a sheet.
#[derive(Debug, Clone, Default)]
pub struct Island {
    pub items: Vec<Item>,
    /// What is free on each item: 1 and 2 for its ends, and [`TOUCHED`].
    pub open: Vec<u8>,
    pub drivers: Vec<Driver>,
    /// Has a no-connect mark, or is a pin that must stay open.
    pub not_connected: bool,
    pub has_mark: bool,
    pub has_wire: bool,
    pub has_bus: bool,
    /// Pins that must stay open, with what touches them. In the islands of both.
    pub refused: Vec<(Item, Item)>,
    /// Its net in [`crate::Wiring`], if it has one.
    pub net: Option<u32>,
    /// The bus entries on it, each with the bus it starts from.
    pub from_bus: Vec<(Item, Item)>,
}

/// In `Island::open`, for pins: something that uses the pin is at its end.
pub const TOUCHED: u8 = 4;

struct Node<'a> {
    item: Item,
    at: Pt,
    pin: Option<PlacedPin<'a>>,
    /// The first of the pins that are the same connection.
    vertex: u32,
}

struct Groups(Vec<u32>);

impl Groups {
    fn find(&mut self, mut i: u32) -> u32 {
        while self.0[i as usize] != i {
            let up = self.0[self.0[i as usize] as usize];
            self.0[i as usize] = up;
            i = up;
        }
        i
    }

    fn join(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b) as usize] = a.min(b);
    }
}

/// Finds the lines that pass through a point, without looking at all of them.
struct Lines<'a> {
    all: &'a [Line],
    level: HashMap<Nm, Vec<u32>>,
    upright: HashMap<Nm, Vec<u32>>,
    slanted: Vec<u32>,
}

impl<'a> Lines<'a> {
    fn new(all: &'a [Line]) -> Self {
        let mut s =
            Lines { all, level: HashMap::new(), upright: HashMap::new(), slanted: Vec::new() };
        for (i, l) in all.iter().enumerate() {
            let list = if l.from.y == l.to.y {
                s.level.entry(l.from.y).or_default()
            } else if l.from.x == l.to.x {
                s.upright.entry(l.from.x).or_default()
            } else {
                &mut s.slanted
            };
            list.push(i as u32);
        }
        s
    }

    /// The lines that have the point between their ends.
    fn through(&self, p: Pt) -> impl Iterator<Item = u32> + '_ {
        let steps = [-100, 0, 100];
        let level = steps.into_iter().filter_map(move |d| self.level.get(&p.y.saturating_add(d))).flatten();
        let upright = steps.into_iter().filter_map(move |d| self.upright.get(&p.x.saturating_add(d))).flatten();
        let near = level.chain(upright).chain(&self.slanted).copied();
        near.filter(move |&i| is_inside(&self.all[i as usize], p))
    }
}

/// Whether a point is on a line, but not at one of its ends.
pub(crate) fn is_inside(l: &Line, p: Pt) -> bool {
    // Rounding may have moved it to the next step of the file's grid.
    const NEAR: f64 = 173.3;
    p != l.from && p != l.to && distance(l, p) <= NEAR
}

fn distance(l: &Line, p: Pt) -> f64 {
    let along = (l.to - l.from).vec();
    let to_point = (p - l.from).vec();
    let length_sq = along.dot(along);
    let t = if length_sq > 0.0 { (to_point.dot(along) / length_sq).clamp(0.0, 1.0) } else { 0.0 };
    (to_point - along.scaled(t)).length()
}

/// How an item meets others at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Touch {
    /// Pins, labels and marks, which join whatever is there.
    Anchor,
    Wire,
    Bus,
    Entry,
    /// The end of a bus entry that is on a bus.
    EntryOnBus,
    /// A pin that nothing joins.
    Never,
}

struct Port {
    node: u32,
    /// Which end of the item: 1, 2, or 0 between them.
    end: u8,
    touch: Touch,
}

/// Splits the sheet into sets of touching items. Port of KiCad's `BuildScreenIslands`.
pub fn find(design: &Design, sheet: usize) -> Vec<Island> {
    let page = design.page(sheet);
    let mut nodes: Vec<Node> = Vec::new();
    let mut points: HashMap<Pt, Vec<Port>> = HashMap::new();
    let mut add = |item, ends: &[Pt], touch, pin| {
        let node = nodes.len() as u32;
        for (at, end) in ends.iter().zip([1, 2]) {
            points.entry(*at).or_default().push(Port { node, end, touch });
        }
        nodes.push(Node { item, at: ends[0], pin, vertex: node });
    };
    // The nodes of the lines come first, so that a line's index is also its node's.
    for (i, l) in page.lines.iter().enumerate() {
        let touch = if l.is_bus { Touch::Bus } else { Touch::Wire };
        add(Item::Line(i as u32), &[l.from, l.to], touch, None);
    }
    for (i, s) in page.sheets.iter().enumerate() {
        for (k, p) in s.pins.iter().enumerate() {
            add(Item::SheetPin { sheet: i as u32, pin: k as u32 }, &[p.at], Touch::Anchor, None);
        }
    }
    for (i, l) in page.labels.iter().enumerate() {
        add(Item::Label(i as u32), &[l.at], Touch::Anchor, None);
    }
    for (i, f) in page.directives.iter().enumerate() {
        add(Item::Directive(i as u32), &[f.at], Touch::Anchor, None);
    }
    for (i, j) in page.junctions.iter().enumerate() {
        add(Item::Junction(i as u32), &[j.at], Touch::Anchor, None);
    }
    for (i, n) in page.no_connects.iter().enumerate() {
        add(Item::NoConnect(i as u32), &[n.at], Touch::Anchor, None);
    }
    for i in design.sheets[sheet].parts.clone() {
        for p in design.pins(&design.parts[i]) {
            let touch = if p.kind == PinKind::NoConnect { Touch::Never } else { Touch::Anchor };
            add(Item::Pin { part: i as u32, pin: p.index as u32 }, &[p.at], touch, Some(p));
        }
    }
    for (i, e) in page.bus_entries.iter().enumerate() {
        add(Item::BusEntry(i as u32), &[e.from, e.to], Touch::Entry, None);
    }

    let mut groups = Groups((0..nodes.len() as u32).collect());
    join_inside_parts(design, sheet, &mut nodes, &mut groups);
    let nodes = nodes;
    let mut open = vec![0u8; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        open[i] = match n.item {
            Item::Line(_) | Item::BusEntry(_) => 3,
            Item::Junction(_) | Item::NoConnect(_) => 0,
            Item::Pin { .. } if n.is_free() => 0,
            _ => 1,
        };
    }
    let lines = Lines::new(&page.lines);
    // The ends of bus entries that have a wire, and those that have a bus.
    let mut entry_ends = vec![[0u8; 2]; page.bus_entries.len()];
    let mut refused: Vec<(u32, u32)> = Vec::new();
    let mut from_bus: Vec<(u32, u32)> = Vec::new();
    for (&at, here) in &mut points {
        for i in lines.through(at) {
            let touch = if page.lines[i as usize].is_bus { Touch::Bus } else { Touch::Wire };
            here.push(Port { node: i, end: 0, touch });
        }
        if here.iter().any(|p| p.touch == Touch::Bus) {
            for p in here.iter_mut() {
                match nodes[p.node as usize].item {
                    Item::BusEntry(_) => p.touch = Touch::EntryOnBus,
                    Item::Junction(_) => p.touch = Touch::Bus,
                    _ => {}
                }
            }
        }
        for (k, a) in here.iter().enumerate() {
            for b in &here[k + 1..] {
                let (na, nb) = (&nodes[a.node as usize], &nodes[b.node as usize]);
                if na.vertex == nb.vertex {
                    continue;
                }
                for (one, n, m) in [(a, na, nb), (b, nb, na)] {
                    if n.is_closed_by(m, page) {
                        open[one.node as usize] &= !one.end;
                    }
                    if n.pin.is_some() && m.counts_for_power(n, design, page) {
                        open[one.node as usize] |= TOUCHED;
                    }
                }
                if a.touch == Touch::Never || b.touch == Touch::Never {
                    if a.touch != b.touch {
                        refused.push((a.node, b.node));
                    }
                    continue;
                }
                for (one, other) in [(a, b), (b, a)] {
                    let Item::BusEntry(i) = nodes[one.node as usize].item else { continue };
                    match other.touch {
                        Touch::Wire => entry_ends[i as usize][0] |= one.end,
                        Touch::Bus => {
                            entry_ends[i as usize][1] |= one.end;
                            from_bus.push((one.node, other.node));
                        }
                        _ => {}
                    }
                }
                if a.touch.joins(b.touch) {
                    groups.join(a.node, b.node);
                }
            }
        }
    }
    for (i, n) in nodes.iter().enumerate() {
        let Item::BusEntry(e) = n.item else { continue };
        let [wire, bus] = entry_ends[e as usize];
        open[i] = match (wire & 1 != 0, wire & 2 != 0, bus & 1 != 0, bus & 2 != 0) {
            (true, _, _, true) | (_, true, true, _) => 0,
            (true, ..) | (_, _, true, _) => 2,
            (_, true, ..) | (.., true) => 1,
            _ => 3,
        };
    }

    let on_edges: Vec<usize> = Area::all_on(page).into_iter().flat_map(|a| a.directives).collect();
    for (i, n) in nodes.iter().enumerate() {
        if matches!(n.item, Item::Directive(d) if on_edges.contains(&(d as usize))) {
            open[i] = 0;
        }
    }

    let mut index_of: HashMap<u32, usize> = HashMap::new();
    let mut islands: Vec<Island> = Vec::new();
    let mut members: Vec<Vec<u32>> = Vec::new();
    for i in 0..nodes.len() as u32 {
        let root = groups.find(i);
        let k = *index_of.entry(root).or_insert_with(|| {
            islands.push(Island::default());
            members.push(Vec::new());
            islands.len() - 1
        });
        let island = &mut islands[k];
        let node = &nodes[i as usize];
        island.items.push(node.item);
        island.open.push(open[i as usize]);
        members[k].push(i);
        island.has_mark |= matches!(node.item, Item::NoConnect(_));
        island.not_connected |= is_open(node);
        if let Item::Line(l) = node.item {
            match page.lines[l as usize].is_bus {
                true => island.has_bus = true,
                false => island.has_wire = true,
            }
        }
    }
    let island_of = |groups: &mut Groups, node| index_of[&groups.find(node)];
    for (a, b) in refused {
        let (one, other) = (island_of(&mut groups, a), island_of(&mut groups, b));
        let pair = (nodes[a as usize].item, nodes[b as usize].item);
        islands[one].refused.push(pair);
        if other != one {
            islands[other].refused.push(pair);
        }
    }
    for (entry, bus) in from_bus {
        let on = island_of(&mut groups, entry);
        islands[on].from_bus.push((nodes[entry as usize].item, nodes[bus as usize].item));
    }
    for (island, members) in islands.iter_mut().zip(members) {
        island.not_connected |= island.has_mark;
        let open = island.not_connected;
        let drivers = members.iter().filter_map(|&i| driver(design, sheet, &nodes[i as usize], open));
        island.drivers = drivers.collect();
    }
    islands
}

impl Touch {
    fn joins(self, other: Touch) -> bool {
        use Touch::*;
        match (self, other) {
            (Never | EntryOnBus, _) | (_, Never | EntryOnBus) => false,
            (Anchor, _) | (_, Anchor) => true,
            (Wire, Wire | Entry) | (Entry, Wire) | (Bus, Bus) => true,
            (Wire, Bus) | (Bus, Wire) | (Bus, Entry) | (Entry, Bus | Entry) => false,
        }
    }
}

impl Node<'_> {
    /// Pins that may stay open.
    fn is_free(&self) -> bool {
        self.pin.is_some_and(|p| matches!(p.kind, PinKind::NoConnect | PinKind::Free))
    }

    /// Whether this end is no longer free when `other` is there too.
    fn is_closed_by(&self, other: &Node, page: &Page) -> bool {
        let is_bus = |l: u32| page.lines[l as usize].is_bus;
        let other_bus = matches!(other.item, Item::Line(l) if is_bus(l));
        let other_wire = matches!(other.item, Item::Line(l) if !is_bus(l));
        match (self.item, other.item) {
            (Item::Pin { part, .. }, Item::Pin { part: p, .. }) => part != p,
            (Item::Pin { .. }, Item::BusEntry(_)) => false,
            (Item::Pin { .. }, _) => !other_bus,
            (Item::Line(l), _) if !is_bus(l) => !other_bus,
            (Item::Line(_), Item::Pin { .. }) => false,
            (Item::Line(_), _) => !other_wire,
            (Item::Label(_) | Item::Directive(_) | Item::SheetPin { .. }, o) => {
                !matches!(o, Item::Junction(_) | Item::BusEntry(_))
            }
            _ => false,
        }
    }

    /// Whether this makes use of a power symbol's pin that it touches.
    fn counts_for_power(&self, pin: &Node, design: &Design, page: &Page) -> bool {
        match (self.item, pin.item) {
            (Item::Pin { part, .. }, Item::Pin { part: p, .. }) => {
                let lib = page.lib(design.symbol(&design.parts[part as usize]));
                let is_symbol = lib.is_some_and(|l| l.power != Power::No);
                let is_flag = is_symbol && self.pin.is_some_and(|p| p.kind == PinKind::PowerOut);
                part != p && !is_flag
            }
            (Item::Line(l), _) => !page.lines[l as usize].is_bus,
            (Item::BusEntry(_), _) => false,
            _ => true,
        }
    }
}

/// A pin that must not be connected never is, whatever touches it.
fn is_open(node: &Node) -> bool {
    node.pin.is_some_and(|p| p.kind == PinKind::NoConnect)
}

/// Joins pins that share a number, if they are in one place or the part joins them, and those
/// that jumpers connect.
fn join_inside_parts(design: &Design, sheet: usize, nodes: &mut [Node], groups: &mut Groups) {
    let page = design.page(sheet);
    let mut start = 0;
    while start < nodes.len() {
        let Item::Pin { part, .. } = nodes[start].item else {
            start += 1;
            continue;
        };
        let same = |n: &Node| matches!(n.item, Item::Pin { part: p, .. } if p == part);
        let count = nodes[start..].iter().take_while(|n| same(n)).count();
        let lib = page.lib(design.symbol(&design.parts[part as usize]));
        let anywhere = lib.is_some_and(|l| l.same_number_joined);
        let mut first: HashMap<(&str, Pt), u32> = HashMap::new();
        for i in start..start + count {
            let Some(p) = nodes[i].pin.filter(|_| !is_open(&nodes[i])) else { continue };
            let place = if anywhere { Pt::default() } else { p.at };
            let vertex = *first.entry((&p.pin.number, place)).or_insert(i as u32);
            nodes[i].vertex = vertex;
            groups.join(vertex, i as u32);
        }
        for jumper in lib.into_iter().flat_map(|l| &l.jumpers) {
            let mut before = None;
            for i in start..start + count {
                let Some(p) = nodes[i].pin.filter(|_| !is_open(&nodes[i])) else { continue };
                let number = &p.pin.number;
                let on = |w: &String| w == number || stacked_numbers(number).contains(w);
                if jumper.iter().any(on) {
                    before.into_iter().for_each(|b| groups.join(b, i as u32));
                    before = Some(i as u32);
                }
            }
        }
        start += count;
    }
}

fn driver(design: &Design, sheet: usize, node: &Node, open: bool) -> Option<Driver> {
    let page = design.page(sheet);
    let position = (node.at.x, node.at.y);
    Some(match node.item {
        Item::Label(i) => {
            let l = &page.labels[i as usize];
            Driver {
                item: node.item,
                strength: match l.kind {
                    LabelKind::Local => Strength::LocalLabel,
                    LabelKind::Hierarchical => Strength::HierarchicalLabel,
                    LabelKind::Global => Strength::GlobalLabel,
                },
                name: escape_net_name(&design.shown(&l.text, sheet, &l.fields)),
                with_path: l.kind != LabelKind::Global,
                on_power_symbol: false,
                output: false,
                identity: (l.uuid.clone(), String::new(), 0, position),
            }
        }
        Item::SheetPin { sheet: s, pin } => {
            let p = &page.sheets[s as usize].pins[pin as usize];
            // Its text belongs to the sheet inside.
            let below = design.sheets.iter().position(|d| d.parent == Some((sheet, s as usize)));
            Driver {
                item: node.item,
                strength: Strength::SheetPin,
                name: escape_net_name(&design.shown(&p.name, below.unwrap_or(sheet), &[])),
                with_path: true,
                on_power_symbol: false,
                output: p.shape == Shape::Output,
                identity: (p.uuid.clone(), String::new(), 0, position),
            }
        }
        Item::Pin { part, .. } => {
            let part = &design.parts[part as usize];
            let symbol = design.symbol(part);
            let lib = page.lib(symbol)?;
            let p = node.pin.as_ref()?;
            let strength = match (p.kind, lib.power) {
                (PinKind::PowerIn, Power::Global) => Strength::GlobalPower,
                (PinKind::PowerIn, Power::Local) => Strength::LocalPower,
                // Old symbols have hidden power pins, which connect by their name.
                (PinKind::PowerIn, Power::No) if p.pin.hidden => Strength::GlobalPower,
                _ if !symbol.on_board || lib.reference.starts_with('#') => Strength::None,
                _ => Strength::Pin,
            };
            let name = match (strength, lib.power) {
                (Strength::GlobalPower, Power::No) => escape_net_name(&p.pin.name),
                (Strength::GlobalPower | Strength::LocalPower, _) => escape_net_name(&part.value),
                _ => pin_net_name(design, part, p, open),
            };
            Driver {
                item: node.item,
                strength,
                name,
                with_path: strength == Strength::LocalPower,
                on_power_symbol: lib.power != Power::No,
                output: false,
                identity: (symbol.uuid.clone(), p.pin.number.clone(), p.pin.unit, position),
            }
        }
        _ => return None,
    })
}

/// The name of a net that nobody named: `Net-(U1-RESET)`.
pub fn pin_net_name(
    design: &Design,
    part: &crate::Part,
    p: &PlacedPin,
    open: bool,
) -> String {
    let open = open || p.kind == PinKind::NoConnect;
    let start = if open { "unconnected-" } else { "Net-" };
    let pad = stacked_numbers(&p.pin.number).into_iter().next().unwrap_or_default();
    let pad = escape_net_name(&pad);
    let reference = &part.reference;
    if reference.is_empty() || reference.ends_with('?') {
        // Several parts can be `R?`, so the identifier has to tell them apart.
        let uuid = &design.symbol(part).uuid;
        if reference.is_empty() {
            return format!("{start}({uuid}-Pad{pad})");
        }
        return format!("{start}({reference}-{:08x}-Pad{pad})", short_id(uuid));
    }
    if p.pin.name.is_empty() || p.pin.name == p.pin.number {
        return format!("{start}({reference}-Pad{pad})");
    }
    let name = escape_net_name(&p.pin.name);
    let whole = design.reference_with_unit(part);
    let same_name = |o: PlacedPin| {
        o.name == p.name && o.pin.number != p.pin.number && o.kind != PinKind::NoConnect
    };
    if open || design.pins(part).any(same_name) {
        return format!("{start}({whole}-{name}-Pad{pad})");
    }
    format!("{start}({whole}-{name})")
}

/// The hash KiCad takes from a UUID, which is the one of the Boost library.
fn short_id(uuid: &str) -> u32 {
    let digits = uuid.bytes().filter_map(|b| (b as char).to_digit(16));
    // The time stamps of old files are the last digits of a UUID.
    let value = digits.fold(0u128, |v, d| v << 4 | d as u128);
    let mix = |seed: u64, byte: u8| {
        let added = (byte as u64 + 0x9e37_79b9).wrapping_add(seed << 6).wrapping_add(seed >> 2);
        seed ^ added
    };
    value.to_be_bytes().into_iter().fold(0, mix) as u32
}

/// The pads behind one drawn pin: `[1-3,A7]` is 1, 2, 3 and A7.
pub fn stacked_numbers(number: &str) -> Vec<String> {
    let whole = || vec![number.to_owned()];
    let Some(inner) = number.strip_prefix('[').and_then(|n| n.strip_suffix(']')) else {
        return whole();
    };
    let mut out = Vec::new();
    for part in inner.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let Some((from, to)) = part.split_once('-') else {
            out.push(part.to_owned());
            continue;
        };
        let split = |s: &str| -> Option<(String, u32)> {
            let s = s.trim();
            let digits = s.find(|c: char| c.is_ascii_digit())?;
            Some((s[..digits].to_owned(), s[digits..].parse().ok()?))
        };
        match (split(from), split(to)) {
            (Some((letters, a)), Some((other, b)))
                if a <= b && b - a < 10_000 && other == letters =>
            {
                out.extend((a..=b).map(|i| format!("{letters}{i}")));
            }
            _ => return whole(),
        }
    }
    if out.is_empty() { whole() } else { out }
}
