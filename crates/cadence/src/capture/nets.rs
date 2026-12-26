//! Compares the nets of the result with those that the file has. Capture keeps the net of every
//! pin, so what the drawing says can be checked.

use super::convert::Slot;
use super::design::Page;
use super::look::net_name;
use super::records::PinAt;
use ecad_import::{Import, Level};
use ecad_project::bus;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// A net in one use of a folder.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Net(usize, u32),
    /// One of a bus, by its name.
    Wire(usize, String),
    /// Signs for supplies connect everywhere.
    Power(String),
}

/// Which nets are the same.
#[derive(Default)]
struct Same {
    known: HashMap<Key, usize>,
    above: Vec<usize>,
}

impl Same {
    fn root(&mut self, key: Key) -> usize {
        let next = self.above.len();
        let mut i = *self.known.entry(key).or_insert(next);
        if i == next {
            self.above.push(next);
        }
        while self.above[i] != i {
            self.above[i] = self.above[self.above[i]];
            i = self.above[i];
        }
        i
    }

    fn join(&mut self, a: Key, b: Key) {
        let (a, b) = (self.root(a), self.root(b));
        self.above[a] = b;
    }
}

impl Page {
    /// The net of a pin on this page, if it is connected.
    pub fn net_of(&self, pin: &PinAt) -> Option<u32> {
        let wire = self.wires.iter().find(|w| pin.id != 0 && w.id == pin.id);
        wire.map(|w| w.net).or([pin.net, pin.id].into_iter().find(|n| *n != 0))
    }

    fn named(&self, name: &str) -> impl Iterator<Item = u32> {
        self.nets.iter().filter(move |n| n.1.eq_ignore_ascii_case(name)).map(|n| n.0)
    }

    /// The names of the nets of a bus.
    fn members(&self, id: u32) -> Option<Vec<String>> {
        self.nets.iter().filter(|n| n.0 == id).find_map(|n| bus::vector(&net_name(&n.1)))
    }
}

impl Same {
    /// Ties the nets of a bus on a page to their names.
    fn name(&mut self, folder: usize, page: &Page, names: &[String]) {
        for name in names {
            let own = Key::Wire(folder, name.to_lowercase());
            page.named(name).for_each(|id| self.join(Key::Net(folder, id), own.clone()));
        }
    }
}

/// What differs goes into the report. `content` has the pages of the file, `number` the numbers
/// of pins by page, part and slot, and whether they are on the net that is called like them.
pub fn check<'a>(
    design: &mut Import,
    slots: &[Slot],
    content: &dyn Fn(usize) -> Option<&'a Page>,
    number: &dyn Fn(usize, usize, usize) -> Option<(String, bool)>,
) {
    let circuit = match design.circuit() {
        Ok(circuit) => circuit,
        Err(e) => {
            let text = "The nets could not be compared with those in the file";
            design.report.item(Level::Changed, text, e);
            return;
        }
    };
    let Some(schematic) = &design.schematic else { return };
    let uses = schematic.uses();
    // Pages of one folder share their nets.
    let folder = |u: usize| match uses[u].parent {
        None => 0,
        Some((above, _)) if matches!(slots[uses[above].page], Slot::Group(_)) => above + 1,
        _ => u + 1,
    };

    let mut same = Same::default();
    let mut pages_of: HashMap<usize, Vec<&Page>> = HashMap::new();
    for (i, u) in uses.iter().enumerate() {
        pages_of.entry(folder(i)).or_default().extend(content(u.page));
    }
    for (i, u) in uses.iter().enumerate() {
        let here = folder(i);
        if let Some(page) = content(u.page) {
            for g in &page.powers {
                for id in page.named(&g.name) {
                    same.join(Key::Net(here, id), Key::Power(g.name.to_lowercase()));
                }
            }
        }
        // The block it is in, and the pins of that.
        let Some((above, sheet)) = u.parent else { continue };
        let Some(page) = content(uses[above].page) else { continue };
        let key = &schematic.pages[uses[above].page].sheets[sheet].key;
        let Some(block) = page.blocks.iter().find(|b| b.id.to_string() == *key) else { continue };
        let (outside, inside) = (folder(above), i + 1);
        for pin in &block.pins {
            let lead = block.symbol.pins.iter().find(|l| l.slot == pin.slot);
            let Some((lead, net)) = lead.zip(page.net_of(pin)) else { continue };
            let bus = bus::vector(&net_name(&lead.name)).zip(page.members(net));
            if let Some((inner, outer)) = &bus {
                same.name(outside, page, outer);
                for (a, b) in outer.iter().zip(inner).filter(|_| outer.len() == inner.len()) {
                    let own = |f, name: &str| Key::Wire(f, name.to_lowercase());
                    same.join(own(outside, a), own(inside, b));
                }
            }
            for other in pages_of.get(&inside).into_iter().flatten() {
                if !other.ports.iter().any(|g| g.name.eq_ignore_ascii_case(&lead.name)) {
                    continue;
                }
                for id in other.named(&lead.name) {
                    same.join(Key::Net(outside, net), Key::Net(inside, id));
                }
                if let Some((inner, _)) = &bus {
                    same.name(inside, other, inner);
                }
            }
        }
    }

    let mut supplies: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    let signs = uses.iter().filter_map(|u| content(u.page)).flat_map(|p| &p.powers);
    for name in signs.map(|g| net_name(&g.name)).collect::<BTreeSet<_>>() {
        let id = same.root(Key::Power(name.to_lowercase()));
        supplies.entry(id).or_default().insert(name);
    }
    supplies.retain(|_, names| {
        let small: BTreeSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
        small.len() > 1
    });

    // The nets of the file with those here, and the other way round.
    let mut ours: BTreeMap<usize, BTreeMap<&str, Vec<String>>> = BTreeMap::new();
    let mut theirs: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    let mut found: Vec<(Key, &str, String)> = Vec::new();
    // Pins without a wire of their own.
    let mut bare: HashSet<String> = HashSet::new();
    let mut lonely: Vec<(String, &str)> = Vec::new();
    for (i, u) in uses.iter().enumerate() {
        let Some(page) = content(u.page) else { continue };
        let drawn = &schematic.pages[u.page];
        for (at, part) in page.parts.iter().enumerate() {
            let key = part.id.to_string();
            let Some(own) = drawn.parts.iter().find(|p| p.key == key) else { continue };
            let path = format!("{}/{}", u.path, drawn.part_id(own));
            for pin in &part.pins {
                let Some((number, is_supply)) = number(u.page, at, pin.slot) else { continue };
                let Some(net) = circuit.net(&path, &number) else { continue };
                let name = format!("{}.{number}", schematic.reference(own, &u.path));
                match page.net_of(pin) {
                    Some(id) => {
                        if pin.id == 0 {
                            bare.insert(name.clone());
                        }
                        let own = page.nets.iter().filter(|n| is_supply && n.0 == id);
                        for (_, name) in own {
                            let power = Key::Power(name.to_lowercase());
                            same.join(Key::Net(folder(i), id), power);
                        }
                        found.push((Key::Net(folder(i), id), net, name));
                    }
                    None => lonely.push((name, net)),
                }
            }
        }
    }
    let pins = found.len();
    for (key, net, name) in found {
        let id = same.root(key);
        ours.entry(id).or_default().entry(net).or_default().push(name);
        theirs.entry(net).or_default().insert(id);
    }
    let list = |pins: &[String]| {
        let more = if pins.len() > 4 { " …" } else { "" };
        format!("{}{more}", pins[..pins.len().min(4)].join(" "))
    };
    let mut notes: Vec<(&str, String)> = Vec::new();
    for nets in ours.values().filter(|n| n.len() > 1) {
        let parts: Vec<String> =
            nets.iter().map(|(n, pins)| format!("{n} ({})", list(pins))).collect();
        notes.push(("Nets that are in pieces here, but whole in the original", parts.join(", ")));
    }
    for (net, ids) in theirs.iter().filter(|(_, ids)| ids.len() > 1) {
        // A wire can run over a pin without a connection.
        let is_crossed =
            |i: &&usize| ours[i].len() == 1 && ours[i][net].iter().all(|pin| bare.contains(pin));
        let (crossed, ids): (Vec<&usize>, Vec<&usize>) = ids.iter().partition(is_crossed);
        if ids.len() == 1 {
            for pin in crossed.iter().flat_map(|i| &ours[*i][net]) {
                let text = "Pins that a wire runs over without a connection in the original. Please look at them, because here they are connected";
                notes.push((text, format!("{pin} to {net}")));
            }
            continue;
        }
        let ids = crossed.into_iter().chain(ids);
        let parts: Vec<String> = ids.map(|i| list(&ours[i][net])).collect();
        let text = "Nets that are one here, but several in the original";
        notes.push((text, format!("{net}: {}", parts.join(" and "))));
    }
    for (pin, net) in lonely.iter().filter(|(_, net)| theirs.contains_key(net)) {
        let text = "Pins that are open in the original, but connected here";
        notes.push((text, format!("{pin} to {net}")));
    }
    let count = ours.len();
    if notes.is_empty() && pins > 0 {
        let text = format!(
            "Checked: all {count} nets with their {pins} pins are the same as in the original"
        );
        design.report.add(Level::Info, text);
    }
    for (text, item) in notes {
        design.report.item(Level::Lost, text, item);
    }
    for names in supplies.into_values() {
        let text =
            "Supplies that are connected to each other, in the original too, so they are one net";
        let names: Vec<String> = names.into_iter().collect();
        design.report.item(Level::Info, text, names.join(" and "));
    }
}
