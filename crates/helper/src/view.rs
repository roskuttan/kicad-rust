//! A schematic as seen from its chips: what is on which pin.

use ecad_roles::{NetKind, value};
use ecad_schematic::{Design, Item, Nets, PinKind, Power};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Parts that support others.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Kind {
    Resistor,
    Capacitor,
    Inductor,
    Ferrite,
    Diode,
    Led,
    Crystal,
}

/// A supporting part between two nets.
#[derive(Clone, PartialEq, Debug)]
pub struct Support {
    pub reference: String,
    pub kind: Kind,
    /// Places in `View::kinds`.
    pub nets: [usize; 2],
    /// In ohms, farads, henries or hertz.
    pub value: Option<f64>,
    pub sheet: usize,
    /// Where it is drawn, in millimetres.
    pub at: [f64; 2],
}

#[derive(Clone, PartialEq, Debug)]
pub struct Pin {
    pub number: String,
    pub name: String,
    /// The name as rules know it.
    pub(crate) short: String,
    pub kind: PinKind,
    pub net: Option<usize>,
    /// A cross on the page says that nothing belongs on it.
    pub crossed: bool,
    /// The unit of the chip that it is drawn on, a place in `Chip::units`.
    pub unit: usize,
}

fn is_ground(pin: &str) -> bool {
    let name = crate::around::plain(pin);
    ["GND", "VSS", "EP", "PAD"].iter().any(|g| name.contains(g))
}

impl Pin {
    pub fn is_ground(&self) -> bool {
        is_ground(&self.name)
    }
}

/// Any part whose pins have a function: chips, modules, and connectors such as USB-C.
#[derive(Clone, PartialEq, Debug)]
pub struct Chip {
    pub reference: String,
    /// The name of its symbol, in capitals.
    pub name: String,
    /// Its first unit, a place in `Design::parts`, and all of them.
    pub part: usize,
    pub units: Vec<usize>,
    pub pins: Vec<Pin>,
    /// Sheet and place of each unit.
    pub drawn: Vec<(usize, [f64; 2])>,
}

#[derive(Clone, Debug)]
pub struct View {
    pub chips: Vec<Chip>,
    pub supports: Vec<Support>,
    /// What each net is for. The first ones are those of `Nets::all`. Behind them are supplies of
    /// chips that are not connected yet, one for each name.
    pub kinds: Vec<NetKind>,
    /// The last part of each net's name, in capitals; empty if nobody gave it one.
    pub names: Vec<String>,
    pub crossed: Vec<bool>,
    /// How many other things are on each net: pins of parts that are neither chips nor supports.
    pub others: Vec<usize>,
}

/// The letters a reference starts with.
pub(crate) fn letters(reference: &str) -> &str {
    let end = reference.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(reference.len());
    &reference[..end]
}

impl Kind {
    pub const ALL: [Kind; 7] = [
        Kind::Resistor,
        Kind::Capacitor,
        Kind::Inductor,
        Kind::Ferrite,
        Kind::Diode,
        Kind::Led,
        Kind::Crystal,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Kind::Resistor => "resistor",
            Kind::Capacitor => "capacitor",
            Kind::Inductor => "coil",
            Kind::Ferrite => "ferrite bead",
            Kind::Diode => "diode",
            Kind::Led => "LED",
            Kind::Crystal => "crystal",
        }
    }
}

impl View {
    pub fn of(design: &Design, nets: &Nets) -> View {
        let mut net_of: HashMap<(usize, usize), usize> = HashMap::new();
        let mut kinds: Vec<NetKind> = Vec::with_capacity(nets.all.len());
        let mut names: Vec<String> = Vec::with_capacity(nets.all.len());
        for (n, net) in nets.all.iter().enumerate() {
            let mut powered = false;
            let mut feeds: Option<NetKind> = None;
            for (_, item) in &net.items {
                if let Item::Pin { part, pin } = *item {
                    net_of.insert((part as usize, pin as usize), n);
                    let p = &design.parts[part as usize];
                    let lib = design.page(p.sheet).lib(design.symbol(p));
                    powered |= lib.is_some_and(|l| l.power != Power::No) && p.value != "PWR_FLAG";
                    let placed = design.pins(p).find(|q| q.index == pin as usize);
                    if let Some(q) = placed.filter(|q| q.kind == PinKind::PowerIn) {
                        feeds = feeds.or(Some(if is_ground(q.name) {
                            NetKind::Ground
                        } else {
                            NetKind::Supply
                        }));
                    }
                }
            }
            // A supply without a name is known by the pins it feeds.
            let other = if powered { NetKind::Supply } else { feeds.unwrap_or(NetKind::Signal) };
            let name = net.name.rsplit('/').next().unwrap_or("").to_uppercase();
            names.push(if net.name.contains("-(") { String::new() } else { name });
            kinds.push(NetKind::of_name(&net.name).unwrap_or(other));
        }
        let crossed = nets.all.iter().map(|n| n.nodes.iter().any(|n| n.no_connect)).collect();
        let mut parts: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, p) in design.parts.iter().enumerate() {
            let lib = design.page(p.sheet).lib(design.symbol(p));
            if lib.is_some_and(|l| l.power != Power::No) || p.reference.starts_with('#') {
                continue;
            }
            let open = p.reference.ends_with('?');
            let name = if open { format!("{}{i}", p.reference) } else { p.reference.clone() };
            parts.entry(name).or_default().push(i);
        }
        let mut view = View {
            chips: Vec::new(),
            supports: Vec::new(),
            kinds,
            names,
            crossed,
            others: vec![0; nets.all.len()],
        };
        for (reference, units) in parts {
            view.add(design, &net_of, reference, &units);
        }
        view.gather();
        view
    }

    /// The supply pins of a chip that are not connected yet go together by their names, as they
    /// will in the end.
    fn gather(&mut self) {
        // Pins on top of each other are connected, but not yet to anything else.
        let mut others = self.others.clone();
        self.supports.iter().flat_map(|s| s.nets).for_each(|n| others[n] += 1);
        let mut on: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); self.kinds.len()];
        for (c, chip) in self.chips.iter().enumerate() {
            chip.pins.iter().filter_map(|p| p.net).for_each(|n| _ = on[n].insert(c));
        }
        for c in 0..self.chips.len() {
            let stacked: Vec<String> = (self.chips[c].pins.iter())
                .filter(|p| matches!(p.kind, PinKind::PowerIn | PinKind::PowerOut))
                .map(|p| p.name.clone())
                .collect();
            let mut own: BTreeMap<String, usize> = BTreeMap::new();
            for p in 0..self.chips[c].pins.len() {
                let pin = &self.chips[c].pins[p];
                let is_loose = pin.net.is_none_or(|n| {
                    n < on.len() && on[n].len() <= 1 && others[n] == 0 && self.names[n].is_empty()
                });
                let takes = matches!(pin.kind, PinKind::PowerIn | PinKind::PowerOut)
                    || (pin.kind == PinKind::Passive && stacked.contains(&pin.name));
                if !is_loose || pin.crossed || !takes {
                    continue;
                }
                let kind = if pin.is_ground() { NetKind::Ground } else { NetKind::Supply };
                let next = self.kinds.len();
                let net = *own.entry(crate::around::plain(&pin.name)).or_insert(next);
                if net == next {
                    self.kinds.push(kind);
                    self.names.push(String::new());
                    self.crossed.push(false);
                    self.others.push(0);
                }
                self.chips[c].pins[p].net = Some(net);
            }
        }
    }

    /// The chips of a design as they were when they had just been placed: nothing is connected.
    pub fn bare(&self) -> View {
        let mut out = self.clone();
        out.supports.clear();
        for pin in out.chips.iter_mut().flat_map(|c| &mut c.pins) {
            (pin.net, pin.crossed) = (None, false);
        }
        out.gather();
        out
    }

    fn add(
        &mut self,
        design: &Design,
        net_of: &HashMap<(usize, usize), usize>,
        reference: String,
        units: &[usize],
    ) {
        let first = &design.parts[units[0]];
        let symbol = design.symbol(first);
        let place = |i: usize| {
            let p = &design.parts[i];
            let at = design.symbol(p).at;
            (p.sheet, [at.x, at.y].map(|v| f64::from(v) / 1e6))
        };
        let mut pins: Vec<Pin> = Vec::new();
        for (unit, &u) in units.iter().enumerate() {
            for p in design.pins(&design.parts[u]) {
                // The same pin can be drawn on several units.
                if !pins.iter().any(|q| q.number == p.pin.number && !q.number.is_empty()) {
                    let net = net_of.get(&(u, p.index)).copied();
                    let crossed = net.is_some_and(|n| self.crossed[n]);
                    let (number, name) = (p.pin.number.clone(), p.name.to_owned());
                    pins.push(Pin {
                        number,
                        short: crate::rules::short(&name),
                        name,
                        kind: p.kind,
                        net,
                        crossed,
                        unit,
                    });
                }
            }
        }
        if let Some(kind) = support_kind(&reference, &symbol.lib_id) {
            let mut on: BTreeSet<usize> = pins.iter().filter_map(|p| p.net).collect();
            if kind == Kind::Crystal {
                on.retain(|n| self.kinds[*n] == NetKind::Signal);
            }
            let fits = pins.len() == 2 || (kind == Kind::Crystal && pins.len() <= 4);
            if let (true, [a, b]) = (fits, &on.iter().copied().collect::<Vec<_>>()[..]) {
                // The first pin first, for diodes.
                let first = pins[0].net;
                let nets = if first == Some(*b) { [*b, *a] } else { [*a, *b] };
                let (sheet, at) = place(units[0]);
                let value = size(kind, &first_number(&design.parts[units[0]].value));
                self.supports.push(Support { reference, kind, nets, value, sheet, at });
                return;
            }
        }
        let named = pins.iter().filter(|p| is_name(p)).count();
        if pins.len() >= 3
            && named * 2 >= pins.len().min(6)
            && !["Q", "TP", "H", "FID"].contains(&letters(&reference))
        {
            let name = symbol.lib_id.rsplit(':').next().unwrap_or("").to_uppercase();
            let drawn = units.iter().map(|&u| place(u)).collect();
            self.chips.push(Chip {
                reference,
                name,
                part: units[0],
                units: units.to_vec(),
                pins,
                drawn,
            });
        } else {
            for n in pins.iter().filter_map(|p| p.net) {
                self.others[n] += 1;
            }
        }
    }
}

/// The size of a part. Old drawings leave out the unit of capacitors: `22` is in pF, `0.1` in µF.
fn size(kind: Kind, value: &str) -> Option<f64> {
    let v = value::number(value)?;
    Some(match kind {
        Kind::Capacitor if v >= 1.0 => v * 1e-12,
        Kind::Capacitor if v >= 1e-2 && !value.contains(['m', 'M']) => v * 1e-6,
        _ => v,
    })
}

/// Values such as `R_4k7_0402` or `CL10-100nF` have their number further back.
fn first_number(value: &str) -> String {
    let words = || value.split(['_', ' ', '/', '-']).filter(|w| !w.is_empty());
    let starts = |w: &&str| w.starts_with(|c: char| c.is_ascii_digit() || c == '.');
    if words().next().is_some_and(|w| starts(&w)) {
        return value.to_owned();
    }
    let has_unit = |w: &&str| starts(w) && w.contains(|c: char| c.is_ascii_alphabetic());
    words().find(has_unit).or_else(|| words().find(starts)).unwrap_or("").to_owned()
}

/// Whether the name of a pin says anything.
fn is_name(p: &Pin) -> bool {
    let name = p.name.trim_start_matches("Pin_").trim_start_matches('P');
    // Amplifiers have pins that are called just that.
    if ["+", "-"].contains(&name) {
        return true;
    }
    !name.is_empty()
        && name != "~"
        && name != p.number
        && name.contains(|c: char| c.is_ascii_alphabetic())
}

fn support_kind(reference: &str, lib_id: &str) -> Option<Kind> {
    let name = lib_id.rsplit(':').next().unwrap_or("").to_uppercase();
    Some(match letters(reference) {
        "R" => Kind::Resistor,
        "C" => Kind::Capacitor,
        "L" if name.contains("FERRITE") || name.contains("BEAD") => Kind::Ferrite,
        "L" => Kind::Inductor,
        "FB" => Kind::Ferrite,
        "D" | "LED" if name.contains("LED") => Kind::Led,
        "D" => Kind::Diode,
        "LED" => Kind::Led,
        "Y" | "X" | "XTAL" if !name.contains("OSC") => Kind::Crystal,
        _ => return None,
    })
}
