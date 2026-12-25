//! What the checks need to know of each sheet, in an order that does not depend on the file.

use ecad_geom::Pt;
use ecad_schematic::*;
use ecad_sexpr::{Doc, NodeId};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// Something on a sheet that can be part of a net.
#[derive(Debug)]
pub struct Fact<'a> {
    pub item: Item,
    pub node: NodeId,
    /// Decides the order.
    pub uuid: String,
    pub at: Pt,
    /// Bits for its free ends, and [`TOUCHED`].
    pub open: u8,
    pub what: What<'a>,
}

#[derive(Debug)]
pub enum What<'a> {
    Pin(Pin<'a>),
    Label(&'a Label),
    SheetPin(&'a SheetPin),
    Directive(&'a Directive),
    Line(&'a Line),
    BusEntry(&'a BusEntry),
    Junction,
    NoConnect,
}

#[derive(Debug, Clone, Copy)]
pub struct Pin<'a> {
    pub place: PlacedPin<'a>,
    /// Index into `Design::parts`.
    pub part: usize,
    /// Pins of a part that are the same one, with the same number in the same place.
    pub group: usize,
    /// Whether it gives its net a name, and whether that reaches all sheets.
    pub power: Power,
    /// Whether its part is a power symbol.
    pub on_power_symbol: bool,
}

impl Pin<'_> {
    pub fn is_flag(&self) -> bool {
        self.on_power_symbol && self.place.kind == PinKind::PowerOut
    }

    pub fn is_hidden(&self) -> bool {
        self.place.pin.hidden
    }
}

impl<'a> Fact<'a> {
    pub fn pin(&self) -> Option<&Pin<'a>> {
        match &self.what {
            What::Pin(p) => Some(p),
            _ => None,
        }
    }

    /// Whether it is a label, but not one of a sheet symbol.
    pub fn is_label(&self) -> bool {
        matches!(self.what, What::Label(_))
    }

    pub fn is_wire(&self) -> bool {
        matches!(self.what, What::Line(l) if !l.is_bus)
    }
}

/// An island with its items and names in order.
#[derive(Debug)]
pub struct Isle<'a> {
    pub sheet: usize,
    pub island: &'a Island,
    /// Places in `SheetFacts::items`.
    pub items: Vec<usize>,
    /// What gives it a name, the best first.
    pub names: Vec<&'a Driver>,
    pub is_bus: bool,
    /// The connection that it is part of: its net, or itself.
    pub whole: usize,
    /// Sheets that are used several times would say the same again.
    pub is_first: bool,
}

#[derive(Debug)]
pub struct SheetFacts<'a> {
    pub items: Vec<Fact<'a>>,
    pub place: HashMap<Item, usize>,
    /// The island of each item.
    pub isle: Vec<usize>,
}

/// Everything that the checks look at.
pub struct Facts<'a> {
    pub design: &'a Design,
    pub wiring: &'a Wiring,
    pub sheets: Vec<SheetFacts<'a>>,
    pub isles: Vec<Isle<'a>>,
    /// The islands of each connection.
    pub wholes: HashMap<usize, Vec<usize>>,
    /// Nets on sheets where a bus with a no-connect mark has them.
    pub in_closed_bus: HashSet<(usize, usize)>,
}

/// The UUID of an item as KiCad compares it: short ones of old files are the end of a long one.
pub fn uuid(doc: &Doc, node: NodeId) -> String {
    let text = doc.find(node, "uuid").and_then(|n| doc.arg(n, 0)).map(|a| doc.text(a));
    full_uuid(&text.unwrap_or_default())
}

pub fn full_uuid(uuid: &str) -> String {
    match uuid.len() {
        8 => format!("00000000-0000-0000-0000-0000{}", uuid.to_lowercase()),
        _ => uuid.to_lowercase(),
    }
}

impl<'a> Facts<'a> {
    pub fn new(design: &'a Design, wiring: &'a Wiring) -> Facts<'a> {
        let mut sheets: Vec<SheetFacts> =
            (0..design.sheets.len()).into_par_iter().map(|s| of_sheet(design, wiring, s)).collect();
        let mut isles = Vec::new();
        let nets = wiring.nets.all.len();
        for (sheet, on) in wiring.islands.iter().enumerate() {
            for island in on {
                let facts = &mut sheets[sheet];
                let mut items: Vec<usize> =
                    island.items.iter().filter_map(|i| facts.place.get(i).copied()).collect();
                items.sort_unstable();
                items.iter().for_each(|&i| facts.isle[i] = isles.len());
                let names = in_order(wiring, facts, &island.drivers);
                let is_bus = match names.first() {
                    Some(best) => wiring.buses.contains_key(&best.name),
                    None => island.has_bus,
                };
                let whole = match island.net.filter(|_| !names.is_empty()) {
                    Some(net) => net as usize,
                    None => nets + isles.len(),
                };
                isles.push(Isle { sheet, island, items, names, is_bus, whole, is_first: true });
            }
        }
        let mut seen = HashSet::new();
        for isle in &mut isles {
            if let Some(best) = isle.names.first() {
                isle.is_first =
                    seen.insert((design.sheets[isle.sheet].page, on_page(design, best.item)));
            }
        }
        let mut wholes: HashMap<usize, Vec<usize>> = HashMap::new();
        isles.iter().enumerate().for_each(|(i, s)| wholes.entry(s.whole).or_default().push(i));
        let index: HashMap<&str, usize> =
            wiring.nets.all.iter().enumerate().map(|(i, n)| (n.name.as_str(), i)).collect();
        let mut in_closed_bus = HashSet::new();
        for isle in isles.iter().filter(|i| i.is_bus && i.island.has_mark) {
            let members = wiring.nets.all.get(isle.whole).map_or(&[][..], |n| &n.members);
            let members = members.iter().filter_map(|m| index.get(m.as_str()));
            in_closed_bus.extend(members.map(|&m| (m, isle.sheet)));
        }
        Facts { design, wiring, sheets, isles, wholes, in_closed_bus }
    }

    pub fn fact(&self, sheet: usize, item: Item) -> Option<&Fact<'a>> {
        let facts = &self.sheets[sheet];
        facts.place.get(&item).map(|&i| &facts.items[i])
    }

    pub fn facts_of<'s>(&'s self, isle: &'s Isle<'a>) -> impl Iterator<Item = &'s Fact<'a>> {
        isle.items.iter().map(|&i| &self.sheets[isle.sheet].items[i])
    }

    /// The name of the net at this item, if there is one.
    pub fn net(&self, sheet: usize, item: usize) -> Option<&'a str> {
        let isle = &self.isles[self.sheets[sheet].isle[item]];
        self.wiring.nets.all.get(isle.whole).map(|n| n.name.as_str())
    }

    /// The islands that KiCad reports on.
    pub fn reported(&self) -> impl Iterator<Item = &Isle<'a>> {
        self.isles.iter().filter(|i| i.is_first)
    }

    pub fn is_connected(&self, isle: &Isle) -> bool {
        isle.whole < self.wiring.nets.all.len()
    }
}

/// Parts have another place in the design for each sheet that shows them. This names the symbol
/// on the page instead, which is always the same.
fn on_page(design: &Design, item: Item) -> Item {
    match item {
        Item::Pin { part, pin } => {
            Item::Pin { part: design.parts[part as usize].symbol as u32, pin }
        }
        other => other,
    }
}

fn of_sheet<'a>(design: &'a Design, wiring: &'a Wiring, sheet: usize) -> SheetFacts<'a> {
    let page = design.page(sheet);
    let doc = &page.doc;
    let mut items = Vec::new();
    let mut add = |item, node, uuid, at, what| {
        items.push(Fact { item, node, uuid, at, open: 0, what });
    };
    let mut group = 0;
    for part in design.sheets[sheet].parts.clone() {
        pins(design, part, &mut group, |item, uuid, pin| {
            add(item, design.symbol(&design.parts[part]).node, uuid, pin.place.at, What::Pin(pin));
        });
    }
    for (i, l) in page.labels.iter().enumerate() {
        add(Item::Label(i as u32), l.node, full_uuid(&l.uuid), l.at, What::Label(l));
    }
    for (i, s) in page.sheets.iter().enumerate() {
        for (k, p) in s.pins.iter().enumerate() {
            let item = Item::SheetPin { sheet: i as u32, pin: k as u32 };
            add(item, p.node, full_uuid(&p.uuid), p.at, What::SheetPin(p));
        }
    }
    for (i, d) in page.directives.iter().enumerate() {
        add(Item::Directive(i as u32), d.node, uuid(doc, d.node), d.at, What::Directive(d));
    }
    for (i, l) in page.lines.iter().enumerate() {
        add(Item::Line(i as u32), l.node, uuid(doc, l.node), l.from, What::Line(l));
    }
    for (i, e) in page.bus_entries.iter().enumerate() {
        add(Item::BusEntry(i as u32), e.node, uuid(doc, e.node), e.from, What::BusEntry(e));
    }
    for (i, j) in page.junctions.iter().enumerate() {
        add(Item::Junction(i as u32), j.node, uuid(doc, j.node), j.at, What::Junction);
    }
    for (i, n) in page.no_connects.iter().enumerate() {
        add(Item::NoConnect(i as u32), n.node, uuid(doc, n.node), n.at, What::NoConnect);
    }
    items.sort_by(|a, b| a.uuid.cmp(&b.uuid));
    let place: HashMap<Item, usize> = items.iter().enumerate().map(|(i, f)| (f.item, i)).collect();
    for island in &wiring.islands[sheet] {
        for (item, &open) in island.items.iter().zip(&island.open) {
            if let Some(&i) = place.get(item) {
                items[i].open = open;
            }
        }
    }
    let isle = vec![0; items.len()];
    SheetFacts { items, place, isle }
}

/// The pins of a part. Their UUIDs are at the symbol, by number.
fn pins<'a>(
    design: &'a Design,
    part: usize,
    group: &mut usize,
    mut add: impl FnMut(Item, String, Pin<'a>),
) {
    let p = &design.parts[part];
    let symbol = design.symbol(p);
    let page = design.page(p.sheet);
    let Some(lib) = page.lib(symbol) else { return };
    let mut uuids: HashMap<String, std::collections::VecDeque<String>> = HashMap::new();
    for n in page.doc.find_all(symbol.node, "pin") {
        let number = page.doc.arg(n, 0).map(|a| page.doc.text(a).into_owned());
        uuids.entry(number.unwrap_or_default()).or_default().push_back(uuid(&page.doc, n));
    }
    let on_body = |b: u32| b == 0 || b == symbol.body;
    let mut of_pin: HashMap<usize, String> = HashMap::new();
    for (i, pin) in lib.pins.iter().enumerate().filter(|(_, p)| on_body(p.body)) {
        let own = uuids.get_mut(&pin.number).and_then(|u| u.pop_front());
        // Files need not have them. This only keeps the order of the library.
        let own = own.unwrap_or_else(|| format!("~{}/{i:05}", symbol.uuid));
        of_pin.insert(i, own);
    }
    let mut groups: HashMap<(&str, Pt), usize> = HashMap::new();
    for place in design.pins(p) {
        let mut new = || {
            *group += 1;
            *group
        };
        let spot = if lib.same_number_joined { Pt::default() } else { place.at };
        let group = match place.kind {
            PinKind::NoConnect => new(),
            _ => *groups.entry((&place.pin.number, spot)).or_insert_with(new),
        };
        let power = match (place.kind, lib.power) {
            (PinKind::PowerIn, Power::No) if place.pin.hidden => Power::Global,
            (PinKind::PowerIn, power) => power,
            _ => Power::No,
        };
        let pin = Pin { place, part, group, power, on_power_symbol: lib.power != Power::No };
        let item = Item::Pin { part: part as u32, pin: place.index as u32 };
        add(item, of_pin.remove(&place.index).unwrap_or_default(), pin);
    }
}

/// The names of an island, the one that it gets first.
fn in_order<'a>(wiring: &Wiring, facts: &SheetFacts, drivers: &'a [Driver]) -> Vec<&'a Driver> {
    let mut names: Vec<&Driver> = drivers.iter().filter(|d| d.strength > Strength::None).collect();
    let id = |d: &Driver| facts.place.get(&d.item).map(|&i| &facts.items[i].uuid);
    names.sort_by(|a, b| {
        let poor = |d: &Driver| d.name.contains("-Pad");
        b.strength
            .cmp(&a.strength)
            .then_with(|| b.on_power_symbol.cmp(&a.on_power_symbol))
            .then_with(|| b.output.cmp(&a.output))
            .then_with(|| poor(a).cmp(&poor(b)))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| id(a).cmp(&id(b)))
    });
    // A bus with more nets goes before one with fewer.
    let mut best = 0;
    for (i, d) in names.iter().enumerate().skip(1).filter(|(_, d)| d.strength == names[0].strength)
    {
        let (Some(a), Some(b)) = (wiring.buses.get(&names[best].name), wiring.buses.get(&d.name))
        else {
            continue;
        };
        if b.members.len() > a.members.len() && b.members.is_superset(&a.members) {
            best = i;
        }
    }
    if !names.is_empty() {
        names[..=best].rotate_right(1);
    }
    names
}
