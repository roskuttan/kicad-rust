//! Parts and nets that are known by their names: those of the design, or those of one module.

use super::page::{PinKey, variants};
use super::symbol::{Built, Gate, Libraries, Setting, build, field_name, supply_name};
use crate::values::{description, net, text};
use crate::xml::Node;
use ecad_import::schematic::{LabelKind, PartVariant, Power};
use ecad_import::{Level, Report, Symbols};
use ecad_project::bus;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// A part of the list of parts.
pub struct PartInfo<'a> {
    pub symbol: usize,
    pub gates: Rc<Vec<Gate<'a>>>,
    pub value: String,
    pub footprint: String,
    pub description: String,
    pub attributes: Vec<(String, String)>,
    pub not_in_bom: bool,
    pub not_on_board: bool,
    pub is_supply: bool,
    pub variants: Vec<PartVariant>,
}

#[derive(Clone, Debug, Default)]
pub struct NetInfo {
    /// As it is called here.
    pub name: String,
    pub segments: usize,
    /// It is on several sheets, or leads out of a module.
    pub shared: bool,
    /// Somebody gave it its name.
    pub has_own_name: bool,
    pub class: String,
}

pub struct Scope<'a> {
    /// How labels are that connect further than their page.
    pub kind: LabelKind,
    pub parts: HashMap<&'a str, PartInfo<'a>>,
    /// By their names in the file.
    pub nets: BTreeMap<&'a str, NetInfo>,
    /// The names of buses here, by those in the file.
    pub buses: HashMap<&'a str, String>,
    pub shared_buses: HashSet<String>,
    /// Gates that are on no sheet but have supply pins, by the sheet they go to.
    pub unplaced: HashMap<usize, Vec<(&'a str, Gate<'a>)>>,
    /// Layers that are switched off.
    pub hidden: HashSet<u32>,
    /// Pins that somebody said may stay open.
    pub approved: HashSet<(&'a str, &'a str)>,
}

/// The number of a symbol, and the gates it was made of.
type Made<'a> = (usize, Rc<Vec<Gate<'a>>>);

/// What all scopes of a design have in common.
pub struct Common<'a, 'b> {
    pub libraries: Libraries<'a>,
    pub globals: BTreeSet<String>,
    pub hidden: HashSet<u32>,
    pub symbols: Symbols,
    /// Symbols that were made already, by their device and the net they stand for.
    pub built: HashMap<(*const Node, String), Made<'a>>,
    pub aliases: BTreeMap<String, Vec<String>>,
    /// The name of a footprint for a library, its place on the web and a package.
    pub footprint: &'b dyn Fn(&str, &str, &str) -> Option<String>,
    pub report: Report,
}

impl Scope<'_> {
    /// The net a supply pin belongs to if no wire says so.
    pub fn implied_net(&self, pin: &str) -> String {
        let raw = before_at(pin);
        self.nets.get(raw).map_or_else(|| net(raw), |info| info.name.clone())
    }
}

fn before_at(pin: &str) -> &str {
    pin.split_once('@').map_or(pin, |(name, _)| name)
}

impl<'a> Common<'a, '_> {
    /// Reads the parts and the nets of a schematic or a module.
    pub fn scope(&mut self, node: &'a Node, sheets: &[&'a Node], kind: LabelKind) -> Scope<'a> {
        let mut nets = nets(sheets);
        let mut connected: HashSet<PinKey> = HashSet::new();
        let mut supplies: HashMap<&str, &str> = HashMap::new();
        for sheet in sheets {
            for n in sheet.list("nets", "net") {
                for p in n.all("segment").flat_map(|s| s.all("pinref")) {
                    connected.insert((p.str("part"), p.str("gate"), p.str("pin")));
                    supplies.insert(p.str("part"), n.str("name"));
                }
            }
        }
        let mut parts = HashMap::new();
        for n in node.list("parts", "part") {
            let of = supplies.get(n.str("name")).and_then(|raw| nets.get_mut(raw));
            if let Some(part) = self.part(n, of, kind) {
                parts.insert(n.str("name"), part);
            }
        }

        // Which gates are where, and which are nowhere.
        let mut first: BTreeMap<&'a str, usize> = BTreeMap::new();
        let mut placed: HashSet<(&str, &str)> = HashSet::new();
        for (i, sheet) in sheets.iter().enumerate() {
            for n in sheet.list("instances", "instance") {
                first.entry(n.str("part")).or_insert(i);
                placed.insert((n.str("part"), n.str("gate")));
            }
        }
        let mut unplaced: HashMap<usize, Vec<(&'a str, Gate<'a>)>> = HashMap::new();
        let mut implied: Vec<&str> = Vec::new();
        for (name, sheet) in first {
            let Some(part) = parts.get(name) else { continue };
            for g in part.gates.iter() {
                let mut supply = g.pins.iter().filter(|p| p.direction == "pwr").peekable();
                if !placed.contains(&(name, g.name)) {
                    if supply.peek().is_none() {
                        continue;
                    }
                    unplaced.entry(sheet).or_default().push((name, g.clone()));
                }
                let open = supply.filter(|p| !connected.contains(&(name, g.name, p.name)));
                implied.extend(open.map(|p| before_at(p.name)));
            }
        }
        for name in implied {
            if let Some(info) = nets.get_mut(name) {
                info.shared |= kind == LabelKind::Global;
                info.segments += 1;
            }
        }
        if kind == LabelKind::Hierarchical {
            let ports: HashSet<&str> = node.list("ports", "port").map(|p| p.str("name")).collect();
            nets.iter_mut().for_each(|(raw, info)| info.shared = ports.contains(raw));
        }

        let mut out = Scope {
            kind,
            parts,
            nets,
            buses: HashMap::new(),
            shared_buses: HashSet::new(),
            unplaced,
            hidden: self.hidden.clone(),
            approved: approved(node),
        };
        self.buses(node, sheets, &mut out);
        out
    }

    fn part(
        &mut self,
        n: &'a Node,
        net: Option<&mut NetInfo>,
        kind: LabelKind,
    ) -> Option<PartInfo<'a>> {
        let name = n.str("name");
        let Some(device) = self.libraries.device(n) else {
            let text = "Parts whose library entry is not in the file";
            self.report.item(Level::Lost, text, name);
            return None;
        };
        let supply = device.supply().map(|pin| {
            let own = supply_name(pin);
            match net {
                Some(info) => {
                    info.shared |= kind == LabelKind::Global;
                    if info.name != own {
                        let text = "Supply symbols on a net with another name show the name of the net now";
                        let what = format!("{name} {own} / {}", info.name);
                        self.report.item(Level::Changed, text, what);
                    }
                    info.name.clone()
                }
                None => own,
            }
        });
        let library = (device.library.str("name"), device.library.str("urn"));
        let package = device.package();
        let footprint =
            package.and_then(|p| (self.footprint)(library.0, library.1, p)).unwrap_or_default();
        let key = (std::ptr::from_ref(device.node), supply.clone().unwrap_or_default());
        let (symbol, gates) = match self.built.get(&key) {
            Some((symbol, gates)) => (*symbol, Rc::clone(gates)),
            None => {
                let setting = Setting { globals: &self.globals, hidden: &self.hidden };
                let Built { mut symbol, gates } =
                    build(device, supply.as_deref(), &footprint, &setting);
                if supply.is_some() && kind != LabelKind::Global {
                    symbol.power = Power::Local;
                }
                let made = (self.symbols.add(symbol), Rc::new(gates));
                self.built.insert(key, made.clone());
                made
            }
        };
        let technology = n.str("technology");
        let own_value = n.get("value").filter(|v| !v.is_empty()).map(text);
        let value = supply.clone().or(own_value).unwrap_or_else(|| text(&device.value(technology)));
        let mut attributes: Vec<(String, String)> = Vec::new();
        let shared = device.technology(technology).into_iter().flat_map(|t| t.all("attribute"));
        let filled = |a: &&Node| !a.str("value").is_empty();
        for a in shared.filter(filled).chain(n.all("attribute")) {
            let (name, value) = (field_name(a.str("name")), text(a.str("value")));
            match attributes.iter_mut().find(|(n, _)| *n == name) {
                Some(old) => old.1 = value,
                None if name.is_empty() => {}
                None => attributes.push((name, value)),
            }
        }
        // Such parts are not on the board but in the parts list.
        let external = attributes.iter().any(|(n, _)| n.eq_ignore_ascii_case("_EXTERNAL_"));
        if n.child("spice").is_some() || device.set.child("spice").is_some() {
            let text = "Simulation models of parts are not carried over";
            self.report.item(Level::Lost, text, name);
        }
        Some(PartInfo {
            symbol,
            gates,
            value,
            footprint,
            description: device
                .set
                .child("description")
                .map(|d| description(&d.text))
                .unwrap_or_default(),
            attributes,
            not_in_bom: package.is_none() && !external && supply.is_none(),
            not_on_board: (package.is_none() || external) && supply.is_none(),
            is_supply: supply.is_some(),
            variants: variants(n, |technology| Some(text(&device.value(technology)))),
        })
    }

    /// Finds the names of all buses, and which of them connect further than their page.
    fn buses(&mut self, node: &'a Node, sheets: &[&'a Node], scope: &mut Scope<'a>) {
        let all = sheets.iter().flat_map(|s| s.list("busses", "bus"));
        let mut members: HashMap<String, Vec<String>> = HashMap::new();
        for raw in
            all.map(|n| n.str("name")).chain(node.list("ports", "port").map(|p| p.str("name")))
        {
            let Some(found) = Bus::read(raw) else { continue };
            if let Some(alias) = found.alias {
                self.aliases.insert(alias, found.parts);
            }
            members.insert(found.name.clone(), found.members);
            scope.buses.insert(raw, found.name);
        }
        if scope.kind != LabelKind::Global {
            let ports = node.list("ports", "port").filter_map(|p| scope.buses.get(p.str("name")));
            scope.shared_buses = ports.cloned().collect();
            return;
        }
        // One net of a bus that is on several sheets takes the others with it.
        loop {
            let shared: HashSet<String> =
                scope.nets.values().filter(|n| n.shared).map(|n| n.name.clone()).collect();
            let more = members.iter().find(|(name, all)| {
                !scope.shared_buses.contains(*name) && all.iter().any(|m| shared.contains(m))
            });
            let Some((name, all)) = more else { break };
            scope.shared_buses.insert(name.clone());
            for info in scope.nets.values_mut().filter(|n| all.contains(&n.name)) {
                info.shared = true;
            }
        }
    }
}

/// The nets of some sheets by their names in the file.
fn nets<'a>(sheets: &[&'a Node]) -> BTreeMap<&'a str, NetInfo> {
    let mut out: BTreeMap<&'a str, NetInfo> = BTreeMap::new();
    let mut last: HashMap<&str, usize> = HashMap::new();
    let mut taken = HashSet::new();
    for (i, sheet) in sheets.iter().enumerate() {
        for n in sheet.list("nets", "net") {
            let raw = n.str("name");
            let info = out.entry(raw).or_insert_with(|| {
                // Names that only differ in a bar or in letters KiCad cannot tell apart stay two.
                let own = net(raw);
                let mut name = if own.is_empty() { "N$".to_owned() } else { own };
                while !taken.insert(name.clone()) {
                    name.push('_');
                }
                let has_own_name = !raw.starts_with("N$");
                NetInfo {
                    name,
                    has_own_name,
                    class: n.str("class").to_owned(),
                    ..NetInfo::default()
                }
            });
            info.segments += n.all("segment").count();
            info.shared |= last.insert(raw, i).is_some_and(|before| before != i);
            let labels = n.all("segment").flat_map(|s| s.all("label"));
            info.shared |= labels.into_iter().any(|l| l.yes("xref") == Some(true));
        }
    }
    out
}

/// Pins the user has said may be open, in the list of errors that were looked at.
fn approved(node: &Node) -> HashSet<(&str, &str)> {
    let mut out = HashSet::new();
    for a in node.list("errors", "approved") {
        // The kind of error, the sheet, the place, and what it is about.
        let mut words = a.str("hash").split(',').skip(4);
        if let (Some(part), Some(pin)) = (words.next(), words.next()) {
            out.insert((part, pin));
        }
    }
    out
}

/// The name of a bus in KiCad's way.
pub struct Bus {
    pub name: String,
    alias: Option<String>,
    /// What an alias stands for.
    parts: Vec<String>,
    pub members: Vec<String>,
}

impl Bus {
    /// Reads names such as `A[0..7]`, `CLK,D[0..3]` and `MEMORY:CLK,D[0..3]`. `None` if there are
    /// no nets in it.
    pub fn read(raw: &str) -> Option<Bus> {
        let (alias, list) = match raw.split_once(':') {
            Some((name, list)) => (Some(name.trim()).filter(|n| !n.is_empty()), list),
            None => (None, raw),
        };
        if alias.is_none() && list.starts_with("B$") {
            return None;
        }
        let list = list.split(',').map(str::trim).filter(|m| !m.is_empty());
        let mut parts: Vec<String> = Vec::new();
        let mut members: Vec<String> = Vec::new();
        for m in list {
            let name = text(m);
            match bus::vector(&name) {
                Some(all) => {
                    members.extend(all);
                    parts.push(name);
                }
                None => {
                    // A list with a single number is no list here.
                    let one = name.split_once('[').and_then(|(before, rest)| {
                        let (from, to) = rest.strip_suffix(']')?.split_once("..")?;
                        (from == to).then(|| format!("{before}{from}"))
                    });
                    let name = one.unwrap_or(name);
                    members.push(net(&name));
                    parts.push(name.replace(' ', "_"));
                }
            }
        }
        let first = parts.first()?;
        let name = match alias {
            Some(alias) => format!("{{{}}}", alias.replace(' ', "_")),
            None if parts.len() == 1 && bus::is_bus(first) => first.clone(),
            None => format!("{{{}}}", parts.join(" ")),
        };
        Some(Bus { name, alias: alias.map(|a| a.replace(' ', "_")), parts, members })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buses() {
        let bus = |raw| Bus::read(raw).map(|b| (b.name, b.members.join(" ")));
        let some = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        assert_eq!(bus("A[1..3]"), some("A[1..3]", "A1 A2 A3"));
        assert_eq!(bus("D[0..1],!CS"), some("{D[0..1] ~{CS}}", "D0 D1 ~{CS}"));
        assert_eq!(bus("MEM:D[0..1],CLK"), some("{MEM}", "D0 D1 CLK"));
        assert_eq!(bus("X[2..2]"), some("{X2}", "X2"));
        assert_eq!(bus("B$1"), None);
    }
}
