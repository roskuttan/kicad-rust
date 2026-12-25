//! Devices of libraries as symbols of ours, with all their gates as units.

use super::look::{centered, figures, placed};
use crate::package::variable;
use crate::values::{description, net, placeholder, text};
use crate::xml::Node;
use ecad_geom::Pt;
use ecad_import::schematic::{
    Field, Pin, PinKind, PinShape, Power, Symbol, SymbolItem, SymbolThing, Text, TextStyle, Turn,
    Way,
};

use std::collections::{BTreeSet, HashMap, HashSet};

/// All libraries of a design by their names and their places on the web.
pub struct Libraries<'a> {
    all: HashMap<(&'a str, &'a str), &'a Node>,
}

/// What a part is: a device of a set, with the gates it consists of.
#[derive(Clone, Copy)]
pub struct Device<'a> {
    pub library: &'a Node,
    pub set: &'a Node,
    pub node: &'a Node,
}

impl<'a> Libraries<'a> {
    pub fn of(node: &'a Node) -> Libraries<'a> {
        let all = node.list("libraries", "library");
        Libraries { all: all.map(|l| ((l.str("name"), l.str("urn")), l)).collect() }
    }

    pub fn device(&self, part: &Node) -> Option<Device<'a>> {
        let (name, urn) = (part.str("library"), part.str("library_urn"));
        let near = || self.all.iter().find(|(k, _)| k.0 == name).map(|(_, l)| l);
        let library: &'a Node = self.all.get(&(name, urn)).or_else(near)?;
        let named = |n: &&'a Node, key: &str| n.str("name") == part.str(key);
        let set = library.list("devicesets", "deviceset").find(|n| named(n, "deviceset"))?;
        let node = set.list("devices", "device").find(|n| named(n, "device"))?;
        Some(Device { library, set, node })
    }
}

impl<'a> Device<'a> {
    pub fn gates(self) -> impl Iterator<Item = &'a Node> {
        self.set.list("gates", "gate")
    }

    /// The drawing of a gate.
    pub fn drawing(self, gate: &Node) -> Option<&'a Node> {
        let name = gate.str("symbol");
        self.library.list("symbols", "symbol").find(|s| s.str("name") == name)
    }

    /// The name of its package, if it is something one can put on a board.
    pub fn package(self) -> Option<&'a str> {
        self.node.get("package").filter(|p| !p.is_empty())
    }

    /// The only pin of a symbol that stands for a supply, such as GND.
    pub fn supply(self) -> Option<&'a Node> {
        let mut gates = self.gates();
        let gate = gates.next()?;
        let mut pins = self.drawing(gate)?.children.iter().filter(|c| c.name == "pin");
        let pin = pins.next().filter(|p| p.str("direction") == "sup")?;
        let alone = gates.next().is_none() && pins.next().is_none();
        (alone && self.package().is_none()).then_some(pin)
    }

    pub fn technology(self, name: &str) -> Option<&'a Node> {
        self.node.list("technologies", "technology").find(|t| t.str("name") == name)
    }

    /// What a part is called that has no value of its own.
    pub fn value(self, technology: &str) -> String {
        let name = self.set.str("name");
        let own = self.node.str("name");
        let name =
            if name.contains('?') { name.replacen('?', own, 1) } else { format!("{name}{own}") };
        if name.contains('*') { name.replacen('*', technology, 1) } else { name + technology }
    }

    fn name(self) -> String {
        let name = self.value("");
        if name.trim().is_empty() { "Part".to_owned() } else { name }
    }
}

/// A pin of a symbol, for the wires that lead to it.
#[derive(Clone, Debug)]
pub struct GatePin<'a> {
    pub name: &'a str,
    pub at: Pt,
    pub way: Way,
    pub direction: &'a str,
    /// The pads it is connected to.
    pub numbers: Vec<String>,
}

/// A gate as it is in its symbol.
#[derive(Clone, Debug, Default)]
pub struct Gate<'a> {
    pub name: &'a str,
    pub unit: u32,
    pub pins: Vec<GatePin<'a>>,
    /// Where its values are shown.
    pub places: Vec<Field>,
}

pub struct Built<'a> {
    pub symbol: Symbol,
    pub gates: Vec<Gate<'a>>,
}

/// What symbols depend on besides their library.
pub struct Setting<'a> {
    /// Values all texts can name, in upper case.
    pub globals: &'a BTreeSet<String>,
    /// Layers that are switched off.
    pub hidden: &'a HashSet<u32>,
}

/// The names of values that every design has.
const KNOWN: &[&str] = &[
    "NAME",
    "PART",
    "VALUE",
    "GATE",
    "MODULE",
    "DRAWING_NAME",
    "LAST_DATE_TIME",
    "PLOT_DATE_TIME",
    "SHEET",
    "SHEETS",
    "SHEETNR",
    "SHEET_TOTAL",
    "SHEETS_TOTAL",
    "SHEETNR_TOTAL",
    "SHEET_HEADLINE",
    "ASSEMBLY_VARIANT",
];

pub fn hidden(name: &str, value: impl Into<String>) -> Field {
    Field { name: name.to_owned(), value: value.into(), hidden: true, ..Field::default() }
}

/// The name of a field for an attribute. KiCad has its own ones for some.
pub fn field_name(attribute: &str) -> String {
    match attribute.to_uppercase().as_str() {
        "DATASHEET" => "Datasheet".to_owned(),
        "DESCRIPTION" => "Description".to_owned(),
        // These say something else here.
        "REFERENCE" | "FOOTPRINT" => format!("{attribute}_"),
        _ => attribute.to_owned(),
    }
}

/// Makes the symbol of a device. `supply` is the net it stands for, if it is a supply symbol.
pub fn build<'a>(
    device: Device<'a>,
    supply: Option<&str>,
    footprint: &str,
    setting: &Setting,
) -> Built<'a> {
    let mut b = Builder {
        device,
        setting,
        numbers: 0,
        supply: supply.is_some(),
        symbol: Symbol::default(),
    };
    let gates: Vec<Gate> =
        device.gates().enumerate().map(|(i, g)| b.gate(g, i as u32 + 1)).collect();
    let mut symbol = b.symbol;
    symbol.units = gates.len().max(1) as u32;
    symbol.name = supply.map_or_else(|| device.name(), str::to_owned);
    symbol.description =
        device.set.child("description").map(|d| description(&d.text)).unwrap_or_default();
    if gates.len() > 1 {
        let letter = |i: usize| ((b'A' + (i % 26) as u8) as char).to_string();
        let own = |(i, g): (usize, &Gate)| {
            let said = !g.name.contains('$') && (i > 25 || g.name != letter(i));
            (said && !g.name.is_empty()).then(|| (g.unit, g.name.to_owned()))
        };
        symbol.unit_names = gates.iter().enumerate().filter_map(own).collect();
    }
    let mut fields: Vec<Field> = Vec::new();
    for place in gates.iter().flat_map(|g| &g.places) {
        if fields.iter().all(|f| f.name != place.name) {
            fields.push(place.clone());
        }
    }
    let mut take = |name: &str, value: &str| {
        let at = fields.iter().position(|f| f.name == name);
        let field = at.map_or_else(|| hidden(name, ""), |i| fields.remove(i));
        Field { value: value.to_owned(), ..field }
    };
    let prefix = match (supply.is_some(), device.set.str("prefix")) {
        (true, _) => "#PWR",
        (_, "") => "U",
        (_, prefix) => prefix,
    };
    let mut all = vec![
        take("Reference", prefix),
        take("Value", &symbol.name),
        take("Footprint", footprint),
        take("Datasheet", ""),
        take("Description", &symbol.description),
    ];
    all.extend(fields);
    symbol.fields = all;
    if supply.is_some() {
        symbol.power = Power::Global;
        symbol.keywords = "power-flag".to_owned();
        (symbol.names_hidden, symbol.numbers_hidden) = (true, true);
        symbol.name_offset = Some(0);
        if symbol.description.is_empty() {
            symbol.description = format!("Power symbol for the net {}", symbol.name);
        }
    }
    symbol.hide_together();
    Built { symbol, gates }
}

struct Builder<'a, 'b> {
    device: Device<'a>,
    setting: &'b Setting<'b>,
    /// How many pins without a pad there are.
    numbers: usize,
    supply: bool,
    symbol: Symbol,
}

impl<'a> Builder<'a, '_> {
    fn gate(&mut self, gate: &'a Node, unit: u32) -> Gate<'a> {
        let mut out = Gate { name: gate.str("name"), unit, ..Gate::default() };
        let Some(drawing) = self.device.drawing(gate) else { return out };
        for n in &drawing.children {
            if self.setting.hidden.contains(&n.layer())
                && !(n.name == "text" && placeholder(&n.text).is_some())
            {
                continue;
            }
            match n.name.as_str() {
                "pin" => self.pin(n, unit, &mut out),
                "text" => self.text(n, unit, &mut out),
                _ => {
                    let mut texts = Vec::new();
                    for f in figures(n, &mut texts) {
                        self.add(unit, SymbolThing::Figure(f));
                    }
                    texts.into_iter().for_each(|t| self.add(unit, SymbolThing::Text(t)));
                }
            }
        }
        out
    }

    fn add(&mut self, unit: u32, thing: SymbolThing) {
        self.symbol.items.push(SymbolItem { unit, style: 1, thing });
    }

    /// The pads a pin is connected to.
    fn pads(&self, gate: &str, pin: &str) -> Vec<&'a str> {
        let mut all = self.device.node.list("connects", "connect");
        let own = all.find(|c| c.str("gate") == gate && c.str("pin") == pin);
        own.map_or(Vec::new(), |c| c.str("pad").split_whitespace().collect())
    }

    fn pin(&mut self, n: &'a Node, unit: u32, gate: &mut Gate<'a>) {
        let written = n.str("name");
        let direction = n.str("direction");
        // The letters after an @ only make the name one of its own.
        let shown = text(written.split_once('@').map_or(written, |(name, _)| name));
        let (show_name, show_number) = match n.get("visible").unwrap_or("both") {
            "off" => (false, false),
            "pad" => (false, true),
            "pin" => (true, false),
            _ => (true, true),
        };
        let usual = TextStyle::default().size.x;
        let way = super::look::turn(n.rot());
        let pin = Pin {
            name: shown,
            number: String::new(),
            kind: match direction {
                "nc" => PinKind::NoConnect,
                "in" => PinKind::Input,
                "out" => PinKind::Output,
                "oc" => PinKind::OpenCollector,
                "hiz" => PinKind::TriState,
                "pas" => PinKind::Passive,
                "pwr" | "sup" => PinKind::PowerIn,
                _ => PinKind::Bidirectional,
            },
            shape: match n.str("function") {
                "dot" => PinShape::Inverted,
                "clk" => PinShape::Clock,
                "dotclk" => PinShape::InvertedClock,
                _ => PinShape::Line,
            },
            at: n.at(),
            way: Way::Right.turned(way),
            length: match n.str("length") {
                "point" => 0,
                "short" => 2_540_000,
                "middle" => 5_080_000,
                _ => 7_620_000,
            },
            hidden: false,
            name_size: if show_name && !self.supply { usual } else { 0 },
            number_size: if show_number && !self.supply { usual } else { 0 },
        };
        let mut pads: Vec<String> =
            self.pads(gate.name, written).into_iter().map(str::to_owned).collect();
        if pads.is_empty() {
            self.numbers += 1;
            // The pads of parts with a package have names already.
            let before = if self.device.package().is_some() { "NP" } else { "" };
            pads.push(format!("{before}{}", self.numbers));
        }
        gate.pins.push(GatePin {
            name: written,
            at: pin.at,
            way: pin.way,
            direction,
            numbers: pads.clone(),
        });
        let plain = |p: &String| !p.contains(['-', ',', '[', ']']);
        let number = format!("[{}]", pads.join(","));
        if pads.len() > 1 && pads.iter().all(plain) && pin.has_room_for(&number) {
            self.add(unit, SymbolThing::Pin(Pin { number, ..pin }));
            return;
        }
        // The others are at the same place and do not show.
        for (i, number) in pads.into_iter().enumerate() {
            let kind = if i == 0 { pin.kind } else { PinKind::Passive };
            self.add(unit, SymbolThing::Pin(Pin { number, kind, hidden: i > 0, ..pin.clone() }));
        }
    }

    fn text(&mut self, n: &Node, unit: u32, gate: &mut Gate) {
        let (vertical, style) = placed(n, Turn::NONE);
        let setting = self.setting;
        let shown = !setting.hidden.contains(&n.layer());
        let mut write = |content: String| {
            if shown && !content.trim().is_empty() {
                let t = Text { text: content, at: n.at(), vertical, style: style.clone() };
                self.add(unit, SymbolThing::Text(centered(t)));
            }
        };
        let Some(name) = placeholder(&n.text) else { return write(text(&n.text)) };
        let field = match name.as_str() {
            "NAME" | "PART" => "Reference".to_owned(),
            "VALUE" => "Value".to_owned(),
            "XREF" | "CONTACT_XREF" => return,
            other if KNOWN.contains(&other) || setting.globals.contains(other) => {
                return write(variable(&name));
            }
            _ => field_name(n.text.trim().trim_start_matches('>')),
        };
        if gate.places.iter().any(|f| f.name.eq_ignore_ascii_case(&field)) {
            return write(variable(&name));
        }
        let field =
            Field { name: field, at: n.at(), vertical, style, hidden: !shown, ..Field::default() };
        gate.places.push(field);
    }
}

/// The name of the net a supply symbol stands for if nothing is connected to it.
pub fn supply_name(pin: &Node) -> String {
    let name = pin.str("name");
    net(name.split_once('@').map_or(name, |(name, _)| name))
}
