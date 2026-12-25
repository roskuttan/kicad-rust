//! What touches what on one sheet. Port of the first half of `CONNECTION_GRAPH`.

use crate::bus;
use crate::design::{Design, PlacedPin};
use crate::model::*;
use ecad_geom::{Nm, Pt};
use ecad_sexpr::markup::escape_net_name;
use std::collections::HashMap;

/// Something that can be part of a net, by its place in the page or in the design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item {
    /// Index into `Design::parts`, and into the pins of its library symbol.
    Pin {
        part: u32,
        pin: u32,
    },
    /// Index into `Page::sheets`, and into its pins.
    SheetPin {
        sheet: u32,
        pin: u32,
    },
    Label(u32),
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
    pub drivers: Vec<Driver>,
    /// Has a no-connect mark, or is a pin that must stay open.
    pub not_connected: bool,
    pub has_mark: bool,
}

struct Node<'a> {
    item: Item,
    at: Pt,
    pin: Option<PlacedPin<'a>>,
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
        let mut s = Lines {
            all,
            level: HashMap::new(),
            upright: HashMap::new(),
            slanted: Vec::new(),
        };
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

    fn through(&self, p: Pt, within: f64) -> impl Iterator<Item = u32> + '_ {
        let level = self.level.get(&p.y).into_iter().flatten();
        let upright = self.upright.get(&p.x).into_iter().flatten();
        let near = level.chain(upright).chain(&self.slanted);
        near.copied()
            .filter(move |&i| distance(&self.all[i as usize], p) <= within)
    }

    /// A bus counts from a bit beside it on, as wide as it is drawn.
    fn has_bus(&self, buses: &[u32], p: Pt) -> bool {
        const HALF_WIDTH: f64 = 152_500.0;
        buses
            .iter()
            .any(|&i| distance(&self.all[i as usize], p) <= HALF_WIDTH)
    }
}

fn distance(l: &Line, p: Pt) -> f64 {
    let along = (l.to - l.from).vec();
    let to_point = (p - l.from).vec();
    let length_sq = along.dot(along);
    let t = if length_sq > 0.0 {
        (to_point.dot(along) / length_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (to_point - along.scaled(t)).length()
}

/// Splits the sheet into sets of touching items.
pub fn find(design: &Design, sheet: usize) -> Vec<Island> {
    let page = design.page(sheet);
    let mut nodes: Vec<Node> = Vec::new();
    let mut at_point: HashMap<Pt, Vec<u32>> = HashMap::new();
    // The nodes of the lines come first, so that a line's index is also its node's.
    for (i, l) in page.lines.iter().enumerate() {
        nodes.push(Node {
            item: Item::Line(i as u32),
            at: l.from,
            pin: None,
        });
        at_point.entry(l.from).or_default().push(i as u32);
        at_point.entry(l.to).or_default().push(i as u32);
    }
    let mut add = |item, at, pin| {
        at_point.entry(at).or_default().push(nodes.len() as u32);
        nodes.push(Node { item, at, pin });
    };
    for (i, _) in page.sheets.iter().enumerate() {
        for (k, p) in page.sheets[i].pins.iter().enumerate() {
            add(
                Item::SheetPin {
                    sheet: i as u32,
                    pin: k as u32,
                },
                p.at,
                None,
            );
        }
    }
    for (i, l) in page.labels.iter().enumerate() {
        add(Item::Label(i as u32), l.at, None);
    }
    for (i, j) in page.junctions.iter().enumerate() {
        add(Item::Junction(i as u32), j.at, None);
    }
    for (i, n) in page.no_connects.iter().enumerate() {
        add(Item::NoConnect(i as u32), n.at, None);
    }
    for i in design.sheets[sheet].parts.clone() {
        for p in design.pins(&design.parts[i]) {
            add(
                Item::Pin {
                    part: i as u32,
                    pin: p.index as u32,
                },
                p.at,
                Some(p),
            );
        }
    }
    for (i, e) in page.bus_entries.iter().enumerate() {
        let index = nodes.len() as u32;
        nodes.push(Node {
            item: Item::BusEntry(i as u32),
            at: e.from,
            pin: None,
        });
        at_point.entry(e.from).or_default().push(index);
        at_point.entry(e.to).or_default().push(index);
    }

    // A label holds together all lines below it, and a junction those that pass through it.
    let lines = Lines::new(&page.lines);
    let buses: Vec<u32> = (0..page.lines.len() as u32)
        .filter(|&i| page.lines[i as usize].is_bus)
        .collect();
    for l in &page.labels {
        let below: Vec<u32> = lines.through(l.at, 100.0).collect();
        let here = at_point.entry(l.at).or_default();
        // On a pin, the label belongs to that and not to a wire that happens to pass by.
        let taken = |&i: &u32| {
            matches!(
                nodes[i as usize].item,
                Item::Pin { .. } | Item::NoConnect(_)
            )
        };
        if below.len() >= 2 || !here.iter().any(taken) {
            here.extend(below);
        }
    }
    for j in &page.junctions {
        let through = lines.through(j.at, 0.5);
        at_point.entry(j.at).or_default().extend(through);
    }

    let mut groups = Groups((0..nodes.len() as u32).collect());
    for (p, here) in &mut at_point {
        here.sort_unstable();
        here.dedup();
        let touches_entry = here
            .iter()
            .any(|&i| matches!(nodes[i as usize].item, Item::BusEntry(_)));
        let bus_here = touches_entry && lines.has_bus(&buses, *p);
        // Everything that is alike joins through its first member.
        let mut firsts: [Option<u32>; 4] = [None; 4];
        for &i in here.iter() {
            let class = match nodes[i as usize].item {
                Item::Pin { .. } if is_open(&nodes[i as usize]) => continue,
                Item::BusEntry(_) => 0,
                Item::Line(l) if page.lines[l as usize].is_bus => 1,
                Item::Line(_) => 2,
                _ => 3,
            };
            // Two bus entries that meet stay apart.
            if class == 0 {
                if !bus_here {
                    for &other in here.iter() {
                        if joins_entry(page, &nodes[other as usize]) {
                            groups.join(i, other);
                        }
                    }
                }
                continue;
            }
            match firsts[class] {
                Some(first) => groups.join(first, i),
                None => firsts[class] = Some(i),
            }
        }
        // A wire and a bus that meet stay apart, unless something else is there too.
        if let Some(other) = firsts[3] {
            firsts[1]
                .into_iter()
                .chain(firsts[2])
                .for_each(|i| groups.join(other, i));
        }
    }
    join_inside_parts(design, sheet, &nodes, &mut groups);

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
        island.items.push(nodes[i as usize].item);
        members[k].push(i);
        island.has_mark |= matches!(nodes[i as usize].item, Item::NoConnect(_));
        island.not_connected |= is_open(&nodes[i as usize]);
    }
    for (island, members) in islands.iter_mut().zip(members) {
        island.not_connected |= island.has_mark;
        let open = island.not_connected;
        let drivers = members
            .iter()
            .filter_map(|&i| driver(design, sheet, &nodes[i as usize], open));
        island.drivers = drivers.collect();
    }
    islands
}

/// A pin that must not be connected never is, whatever touches it.
fn is_open(node: &Node) -> bool {
    node.pin.is_some_and(|p| p.kind == PinKind::NoConnect)
}

/// Whether the free end of a bus entry connects to this.
fn joins_entry(page: &Page, node: &Node) -> bool {
    match node.item {
        Item::BusEntry(_) => false,
        Item::Line(l) => !page.lines[l as usize].is_bus,
        Item::Label(l) => {
            let l = &page.labels[l as usize];
            l.kind != LabelKind::Local || !bus::is_bus(&l.text)
        }
        _ => !is_open(node),
    }
}

/// Jumpers and the like connect some of their own pins.
fn join_inside_parts(design: &Design, sheet: usize, nodes: &[Node], groups: &mut Groups) {
    let page = design.page(sheet);
    let has_joined = |l: &LibSymbol| l.same_number_joined || !l.jumpers.is_empty();
    if !page.library.iter().any(has_joined) {
        return;
    }
    let mut by_part: HashMap<u32, Vec<(u32, &str)>> = HashMap::new();
    for (i, n) in nodes.iter().enumerate() {
        if let (Item::Pin { part, .. }, Some(p)) = (n.item, &n.pin) {
            by_part
                .entry(part)
                .or_default()
                .push((i as u32, &p.pin.number));
        }
    }
    for (part, pins) in by_part {
        let Some(lib) = page.lib(design.symbol(&design.parts[part as usize])) else {
            continue;
        };
        if lib.same_number_joined {
            for (i, (a, number)) in pins.iter().enumerate() {
                let same = pins[..i].iter().find(|(_, n)| n == number);
                same.into_iter().for_each(|(b, _)| groups.join(*a, *b));
            }
        }
        for jumper in &lib.jumpers {
            let has = |number: &str, wanted: &String| {
                number == wanted || stacked_numbers(number).contains(wanted)
            };
            let found: Vec<u32> = jumper
                .iter()
                .filter_map(|w| pins.iter().find(|(_, n)| has(n, w)).map(|(i, _)| *i))
                .collect();
            found.windows(2).for_each(|w| groups.join(w[0], w[1]));
        }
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
            let below = design
                .sheets
                .iter()
                .position(|d| d.parent == Some((sheet, s as usize)));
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
                identity: (
                    symbol.uuid.clone(),
                    p.pin.number.clone(),
                    p.pin.unit,
                    position,
                ),
            }
        }
        _ => return None,
    })
}

/// The name of a net that nobody named: `Net-(U1-RESET)`.
pub fn pin_net_name(design: &Design, part: &crate::Part, p: &PlacedPin, open: bool) -> String {
    let open = open || p.kind == PinKind::NoConnect;
    let start = if open { "unconnected-" } else { "Net-" };
    let pad = stacked_numbers(&p.pin.number)
        .into_iter()
        .next()
        .unwrap_or_default();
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
        let added = (byte as u64 + 0x9e37_79b9)
            .wrapping_add(seed << 6)
            .wrapping_add(seed >> 2);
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
