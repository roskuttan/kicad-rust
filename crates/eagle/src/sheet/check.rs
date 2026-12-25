//! Compares what is connected here with what the file says is connected.

use ecad_import::schematic::{Schematic, Use};
use ecad_import::{Import, Level, Report};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A net of the file, with its pins by the names of the part and of the pad.
#[derive(Clone, Debug, Default)]
pub struct Wanted {
    pub class: String,
    pub pins: Vec<(String, String)>,
}

/// What is connected on a page.
#[derive(Clone, Debug, Default)]
pub struct Connected {
    pub nets: BTreeMap<String, Wanted>,
    /// Nets that lead to ports of modules: their names, the key of the box, and the names in the
    /// module.
    pub ports: Vec<(Vec<String>, String, Vec<String>)>,
}

impl Connected {
    pub fn append(&mut self, other: Connected) {
        for (name, w) in other.nets {
            let own = self.nets.entry(name).or_default();
            own.class = w.class;
            own.pins.extend(w.pins);
        }
        self.ports.extend(other.ports);
    }
}

/// Nets of the file that are one, because they lead into modules.
#[derive(Default)]
struct Groups {
    number: BTreeMap<String, usize>,
    parent: Vec<usize>,
}

impl Groups {
    fn number(&mut self, id: String) -> usize {
        let next = self.parent.len();
        let i = *self.number.entry(id).or_insert(next);
        if i == next {
            self.parent.push(next);
        }
        i
    }

    fn root(&self, mut i: usize) -> usize {
        while self.parent[i] != i {
            i = self.parent[i];
        }
        i
    }

    fn join(&mut self, a: String, b: String) {
        let (a, b) = (self.number(a), self.number(b));
        let (a, b) = (self.root(a), self.root(b));
        self.parent[a.max(b)] = a.min(b);
    }
}

/// Reads the schematic as it is going to be written, and reports nets that connect other pins than
/// in the file. Gives the nets of each class by the names they have here.
pub fn check(
    import: &Import,
    connected: &[Connected],
    report: &mut Report,
) -> BTreeMap<String, Vec<String>> {
    let Some(s) = &import.schematic else { return BTreeMap::new() };
    // Parts that are not on the board count, too.
    let mut all =
        Import { name: import.name.clone(), schematic: Some(s.clone()), ..Import::default() };
    let parts = all.schematic.iter_mut().flat_map(|s| &mut s.pages).flat_map(|p| &mut p.parts);
    parts.for_each(|p| p.not_on_board = false);
    let circuit = match all.circuit() {
        Ok(circuit) => circuit,
        Err(e) => {
            report.item(Level::Lost, "The nets could not be compared with those of the file", e);
            return BTreeMap::new();
        }
    };
    let mut here: HashMap<(&str, &str), &str> = HashMap::new();
    for c in &circuit.components {
        for t in &c.terminals {
            here.insert((&c.reference, &t.number), &t.net);
        }
    }

    let uses = s.uses();
    let id = |u: &Use, net: &str| match u.parent {
        // All sheets of the design know each other's nets.
        None => format!("/{net}"),
        Some(_) => format!("{}/{net}", u.path),
    };
    let mut groups = Groups::default();
    for u in &uses {
        let page = &s.pages[u.page];
        for (nets, key, inside) in &connected[u.page].ports {
            let Some(sheet) = page.sheets.iter().find(|b| b.key == *key) else { continue };
            let path = format!("{}/{}", u.path, page.sheet_id(sheet));
            let below = uses.iter().find(|b| b.path == path);
            for (net, inside) in nets.iter().zip(inside) {
                if let Some(below) = below {
                    groups.join(id(u, net), id(below, inside));
                }
            }
        }
    }
    // The pins of each net, and what these are connected to here.
    let mut found: BTreeMap<usize, Net> = BTreeMap::new();
    for u in &uses {
        let names = references(s, u);
        for (name, w) in &connected[u.page].nets {
            let number = groups.number(id(u, name));
            let net = found.entry(groups.root(number)).or_default();
            net.name =
                if net.name.is_empty() { name.clone() } else { std::mem::take(&mut net.name) };
            net.class.clone_from(&w.class);
            for (part, pin) in &w.pins {
                let Some(part) = names.get(part.as_str()) else { continue };
                net.pins += 1;
                net.here.insert(here.get(&(*part, pin.as_str())).copied().unwrap_or(""));
            }
        }
    }
    let mut users: HashMap<&str, usize> = HashMap::new();
    found.values().flat_map(|n| &n.here).for_each(|h| *users.entry(h).or_default() += 1);
    let known: usize = found.values().map(|n| n.pins).sum();
    // A pin of no net in the file must not be on one here.
    let on_nets = here.values().filter(|n| users.contains_key(**n)).count();
    let mut wrong = 0;
    for n in found.values() {
        let right = n.here.len() <= 1 && n.here.iter().all(|h| !h.is_empty() && users[h] == 1);
        if !right {
            wrong += 1;
            let text =
                "Nets that do not connect the same pins as in the original. Please compare them";
            report.item(Level::Lost, text, n.name.as_str());
        }
    }
    if wrong == 0 && on_nets > known {
        let text = "Pins that are open in the original are connected here. Please compare the nets";
        report.item(Level::Lost, text, format!("{} pins", on_nets - known));
        wrong += 1;
    }
    let nets = found.values().filter(|n| n.pins > 0).count();
    if wrong == 0 && nets > 0 {
        let text = format!(
            "Checked: all {nets} nets of the schematic connect the same {known} pins as in the original"
        );
        report.add(Level::Info, text);
    }
    let mut classes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for n in found.into_values() {
        classes.entry(n.class).or_default().extend(n.here.into_iter().map(str::to_owned));
    }
    classes
}

#[derive(Default)]
struct Net<'a> {
    name: String,
    class: String,
    pins: usize,
    here: BTreeSet<&'a str>,
}

/// The names of the parts of a page in one use of it, by those in the file.
fn references<'a>(s: &'a Schematic, u: &Use) -> HashMap<&'a str, &'a str> {
    let parts = s.pages[u.page].parts.iter();
    parts.map(|p| (p.field("Reference"), s.reference(p, &u.path))).collect()
}
