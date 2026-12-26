//! The symbols of a design as KiCad has them. Capture has a drawing for each unit of a part, and
//! packages that say which units belong together and what the numbers of their pins are.

use super::design::{Design, Settings};
use super::look::{self, Drawing, Thing, UNIT, beside, pin_name, place};
use super::records::{Graphic, Part, Turned};
use super::symbol::{Package, Pin as Lead, Symbol as Drawn, Unit};
use ecad_geom::{Nm, Pt, pt};
use ecad_import::letters::plain;
use ecad_import::schematic::{
    Field, Figure, Mirror, Pin, PinKind, PinShape, Power, Symbol, SymbolItem, SymbolThing, Turn,
    Way,
};
use ecad_import::{Placed, Symbols};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The second body style of a part is called like this.
const SECOND: &str = "Convert";

/// The kinds of drawings: parts, and signs of supplies.
const PART: u8 = 24;
const SUPPLY: u8 = 33;

/// Steps on which pins usually are, in units of the file.
const GRID: i32 = 10;

impl Turned {
    pub fn turn(self) -> Turn {
        let degrees = 90 * i32::from(self.quarters);
        match self.mirrored {
            false => Turn::new(degrees, None),
            true => Turn::new((360 - degrees) % 360, Some(Mirror::LeftRight)),
        }
    }
}

/// A drawing that has become a unit of a symbol.
#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub symbol: usize,
    pub unit: u32,
    pub style: u32,
    /// What its places are measured from, and the size of its box.
    middle: Pt,
    size: Pt,
    /// Which of the packages it is from.
    pub package: Option<usize>,
    /// Which of the drawings it is.
    pub drawn: usize,
}

impl Found {
    /// Where it is if the box around it has its corner here.
    pub fn placed(&self, at: Pt, turned: Turned) -> Placed {
        let at = place(at + turned.apply(self.middle, self.size));
        Placed { symbol: self.symbol, unit: self.unit, style: self.style, at, turn: turned.turn() }
    }
}

pub struct Shelf<'a> {
    design: &'a Design,
    /// By their names in small letters.
    drawn: HashMap<String, Vec<usize>>,
    packages: HashMap<String, Vec<usize>>,
    made: HashMap<(Option<usize>, u32, usize), Found>,
}

/// The value of a property, whose name can be written in any way.
pub fn value<'a>(props: &'a [(String, String)], name: &str) -> &'a str {
    props.iter().rev().find(|p| p.0.eq_ignore_ascii_case(name)).map_or("", |p| &p.1)
}

fn size(s: &Drawn) -> Pt {
    let (a, b) = s.frame();
    b - a
}

/// The place on the grid nearest to the middle of a symbol.
fn middle(s: &Drawn) -> Pt {
    let (a, b) = s.frame();
    let round = |v: i32| (v + GRID / 2).div_euclid(GRID) * GRID;
    pt(round((a.x + b.x) / 2), round((a.y + b.y) / 2))
}

/// The unit of a part, whatever its body style.
fn view(name: &str) -> (&str, &str) {
    name.rsplit_once('.').unwrap_or((name, ""))
}

impl<'a> Shelf<'a> {
    pub fn new(design: &'a Design) -> Shelf<'a> {
        fn index<'a>(names: impl Iterator<Item = &'a String>) -> HashMap<String, Vec<usize>> {
            let mut out: HashMap<String, Vec<usize>> = HashMap::new();
            names.enumerate().for_each(|(i, n)| out.entry(n.to_lowercase()).or_default().push(i));
            out
        }
        Shelf {
            design,
            drawn: index(design.parts.symbols.iter().map(|s| &s.name)),
            packages: index(design.parts.packages.iter().map(|p| &p.name)),
            made: HashMap::new(),
        }
    }

    pub fn drawing(&self, index: usize) -> &'a Drawn {
        &self.design.parts.symbols[index]
    }

    pub fn package(&self, index: usize) -> &'a Package {
        &self.design.parts.packages[index]
    }

    /// The first drawing with a name.
    pub fn named(&self, name: &str) -> Option<usize> {
        self.drawn.get(&name.to_lowercase())?.first().copied()
    }

    /// The symbol of a part on a page. `None` if the file does not have it.
    pub fn part(&mut self, part: &Part, symbols: &mut Symbols) -> Option<Found> {
        // The file keeps older versions too. The right one has its pins where the part has them.
        let off = |i: &usize| {
            let s = self.drawing(*i);
            let is_off = |p: &&super::records::PinAt| {
                let lead = s.pins.iter().find(|l| l.slot == p.slot);
                p.slot > 0
                    && lead.is_none_or(|l| part.at + part.turned.apply(l.tip, size(s)) != p.at)
            };
            part.pins.iter().filter(is_off).count()
        };
        let drawn = *self.drawn.get(&part.symbol.to_lowercase())?.iter().min_by_key(|i| off(i))?;
        let (base, _) = view(&part.symbol);
        let source = value(&part.props, "Source Package");
        let named = [source, &part.package, base].into_iter().filter(|n| !n.is_empty());
        let lists: Vec<&Vec<usize>> =
            named.filter_map(|n| self.packages.get(&n.to_lowercase())).collect();
        let footprint = value(&part.props, "PCB Footprint");
        let slots = part.pins.iter().map(|p| p.slot).max().unwrap_or(0);
        // Among packages too: enough pins first, then the same footprint.
        let fit = |i: &&usize| {
            let p = self.package(**i);
            let has_pins = p.units.get(part.unit).is_some_and(|u| u.pins.len() >= slots);
            (!has_pins, !p.footprint.eq_ignore_ascii_case(footprint))
        };
        let package = lists.first().and_then(|l| l.iter().min_by_key(fit)).copied();
        Some(self.unit(package, part.unit, drawn, symbols))
    }

    /// The symbol with this drawing for one of the units of a package.
    pub fn unit(
        &mut self,
        package: Option<usize>,
        unit: usize,
        drawn: usize,
        symbols: &mut Symbols,
    ) -> Found {
        let units = package.map_or(0, |p| self.package(p).units.len());
        let unit = if unit < units { unit as u32 + 1 } else { 1 };
        let key = (package, unit, drawn);
        if let Some(found) = self.made.get(&key) {
            return *found;
        }
        let (_, style) = view(&self.drawing(drawn).name);
        let style = if style.eq_ignore_ascii_case(SECOND) { 2 } else { 1 };
        let symbol = self.build(package, unit, style, drawn);
        let symbol = symbols.add(symbol);
        let s = self.drawing(drawn);
        let found = Found { symbol, unit, style, middle: middle(s), size: size(s), package, drawn };
        self.made.insert(key, found);
        found
    }

    /// Makes symbols of all parts and signs of supplies that the file has. Gives the names of those
    /// parts that have no drawing.
    pub fn all(&mut self, symbols: &mut Symbols) -> Vec<String> {
        let mut missing = Vec::new();
        let mut used = HashSet::new();
        for (i, package) in self.design.parts.packages.iter().enumerate() {
            let drawings = self.drawings(package);
            used.extend(drawings.values().copied());
            match drawings.first_key_value() {
                Some(((unit, _), d)) => {
                    self.unit(Some(i), *unit as usize - 1, *d, symbols);
                }
                None => missing.push(package.name.clone()),
            }
        }
        for (i, s) in self.design.parts.symbols.iter().enumerate() {
            match s.kind {
                PART if !used.contains(&i) => {
                    self.unit(None, 0, i, symbols);
                }
                SUPPLY => {
                    self.supply(i, symbols);
                }
                _ => {}
            }
        }
        missing
    }

    /// The drawings of a package by unit and body style.
    fn drawings(&self, package: &Package) -> BTreeMap<(u32, u32), usize> {
        let mut out = BTreeMap::new();
        for (i, unit) in package.units.iter().enumerate() {
            for (style, view) in [(1, "Normal"), (2, SECOND)] {
                let of_unit = format!("{}{}.{view}", package.name, unit.name);
                let of_all = format!("{}.{view}", package.name);
                if let Some(d) = self.named(&of_unit).or_else(|| self.named(&of_all)) {
                    out.insert((i as u32 + 1, style), d);
                }
            }
        }
        out
    }

    fn build(&self, package: Option<usize>, unit: u32, style: u32, drawn: usize) -> Symbol {
        let design = self.design;
        let settings = &design.settings;
        let first = self.drawing(drawn);
        let package = package.map(|p| self.package(p));
        let mut all = package.map(|p| self.drawings(p)).unwrap_or_default();
        all.insert((unit, style), drawn);
        let name = package.map_or(view(&first.name).0, |p| &p.name);
        let units = all.keys().map(|k| k.0).max().unwrap_or(1);
        let mut out = Symbol { name: symbol_name(name), units, ..Symbol::default() };
        let has_styles = all.keys().any(|k| k.1 == 2);
        // Units with the same drawing share it.
        let is_shared = units > 1 && !has_styles && all.values().all(|d| *d == drawn);
        for ((unit, style), d) in &all {
            let numbers = package.and_then(|p| p.units.get(*unit as usize - 1));
            let style = if has_styles { *style } else { 0 };
            let mut add = |unit, thing| out.items.push(SymbolItem { unit, style, thing });
            let s = self.drawing(*d);
            if !is_shared || *unit == 1 {
                let of = if is_shared || units == 1 { 0 } else { *unit };
                let mut drawing =
                    Drawing { settings, color: None, upright: false, things: Vec::new() };
                drawing.add(&s.items, Pt::default() - middle(s));
                for thing in drawing.things {
                    match thing {
                        Thing::Figure(f) => add(of, SymbolThing::Figure(f)),
                        Thing::Text(t) => add(of, SymbolThing::Text(t.centered())),
                        // Only sheets can have them.
                        Thing::Picture(..) => {}
                    }
                }
            }
            leads(s, numbers).into_iter().for_each(|p| add(*unit, SymbolThing::Pin(p)));
        }
        if units > 1 {
            let names = package.iter().flat_map(|p| &p.units).map(|u| &u.name).enumerate();
            // Letters are what KiCad has by itself.
            let letter = |i: usize| u32::from(b'A') + i as u32;
            let names = names
                .filter(|(i, n)| !n.is_empty() && n.chars().map(u32::from).ne([letter(*i)]))
                .map(|(i, n)| (i as u32 + 1, n.clone()));
            out.unit_names = names.filter(|(i, _)| *i <= units).collect();
        }
        if has_styles {
            out.styles = vec!["Normal".to_owned(), SECOND.to_owned()];
        }
        out.fields = fields(first, package, settings);
        out.description = plain(value(&first.props, "Description"));
        out.hide_together();
        out
    }

    /// The symbol of a net's sign, such as an arrow for a supply. It is held at its pin.
    pub fn power(&mut self, g: &Graphic, symbols: &mut Symbols) -> (Found, Pt) {
        let drawn = self.named(&g.symbol).filter(|d| !self.drawing(*d).pins.is_empty());
        let corner = g.corner(drawn.map(|d| size(self.drawing(d))).unwrap_or_default());
        let name = if g.symbol.is_empty() { &g.name } else { &g.symbol };
        (self.sign_of(name, drawn, symbols), corner)
    }

    /// The symbol of a supply in a library.
    fn supply(&mut self, drawn: usize, symbols: &mut Symbols) {
        let s = self.drawing(drawn);
        if !s.pins.is_empty() {
            self.sign_of(&s.name, Some(drawn), symbols);
        }
    }

    fn sign_of(&mut self, name: &str, drawn: Option<usize>, symbols: &mut Symbols) -> Found {
        // Without a drawing they all look the same.
        let key = (Some(usize::MAX), 1, drawn.unwrap_or(usize::MAX));
        if let Some(found) = self.made.get(&key) {
            return *found;
        }
        let settings = &self.design.settings;
        let mut out = Symbol {
            name: symbol_name(name),
            power: Power::Global,
            keywords: "power-flag".to_owned(),
            units: 1,
            names_hidden: true,
            numbers_hidden: true,
            name_offset: Some(0),
            ..Symbol::default()
        };
        let mut tip = Pt::default();
        let mut way = Way::Up;
        let mut value = hidden("Value", &out.name, tip);
        let mut add = |thing| out.items.push(SymbolItem { unit: 0, style: 0, thing });
        if let Some(d) = drawn {
            let s = self.drawing(d);
            tip = s.pins[0].tip;
            let mut drawing = Drawing { settings, color: None, upright: false, things: Vec::new() };
            drawing.add(&s.items, Pt::default() - tip);
            for thing in drawing.things {
                match thing {
                    Thing::Figure(f) => add(SymbolThing::Figure(f)),
                    Thing::Text(t) => add(SymbolThing::Text(t.centered())),
                    Thing::Picture(..) => {}
                }
            }
            let (a, b) = s.frame();
            way = Way::of(pt((a.x + b.x) / 2, (a.y + b.y) / 2) - tip);
            if let Some(shown) = s.shown.iter().find(|x| x.is_visible() && x.name == "Name") {
                let (at, vertical, style) =
                    beside(settings, shown, Pt::default() - tip, look::PROPERTY);
                value = Field { hidden: false, at, vertical, style, ..value };
            }
        } else {
            let lines = vec![pt(0, 0), pt(0, -2 * UNIT * 5)];
            add(SymbolThing::Figure(Figure {
                shape: ecad_import::schematic::Shape::Lines(lines),
                pen: Default::default(),
                paint: Default::default(),
            }));
        }
        add(SymbolThing::Pin(Pin {
            name: String::new(),
            number: "1".to_owned(),
            kind: PinKind::PowerIn,
            shape: PinShape::Line,
            at: Pt::default(),
            way,
            length: 0,
            hidden: false,
            name_size: USUAL,
            number_size: USUAL,
        }));
        out.description = format!("Power symbol {}", out.name);
        out.fields = vec![
            hidden("Reference", "#PWR", Pt::default()),
            value,
            hidden("Footprint", "", Pt::default()),
            hidden("Datasheet", "", Pt::default()),
            hidden("Description", &out.description, Pt::default()),
        ];
        let found = Found {
            symbol: symbols.add(out),
            unit: 1,
            style: 1,
            middle: tip,
            size: drawn.map(|d| size(self.drawing(d))).unwrap_or_default(),
            package: None,
            drawn: drawn.unwrap_or(usize::MAX),
        };
        self.made.insert(key, found);
        found
    }

    /// The number of a pin of a part, and whether it is one that is connected by its name without
    /// being seen.
    pub fn number(&self, found: &Found, slot: usize) -> Option<(String, bool)> {
        let units = found.package.map(|p| &self.package(p).units);
        let unit = units.and_then(|u| u.get(found.unit as usize - 1));
        let lead = self.drawing(found.drawn).pins.iter().find(|l| l.slot == slot);
        Some((number(unit, slot)?, lead.is_some_and(is_supply)))
    }

    /// The drawing of a sign of a net, if it says where it connects.
    fn sign(&self, g: &Graphic) -> Option<&'a Drawn> {
        self.named(&g.symbol).map(|d| self.drawing(d)).filter(|s| !s.pins.is_empty())
    }

    /// Where a port or another sign of a net connects.
    pub fn tip(&self, g: &Graphic) -> Pt {
        self.sign(g).map_or(g.at, |s| g.corner(size(s)) + g.turned.apply(s.pins[0].tip, size(s)))
    }

    /// The kind of the pin of a port.
    pub fn kind(&self, g: &Graphic) -> Option<u32> {
        self.sign(g).map(|s| s.pins[0].kind)
    }

    /// The corners of the space a sign takes.
    pub fn space(&self, g: &Graphic) -> (Pt, Pt) {
        let size = self.sign(g).map(size).unwrap_or_default();
        let corner = g.corner(size);
        (corner, corner + if g.turned.quarters & 1 == 1 { pt(size.y, size.x) } else { size })
    }
}

const USUAL: Nm = 1_270_000;

pub fn hidden(name: &str, value: &str, at: Pt) -> Field {
    let (name, value) = (name.to_owned(), value.to_owned());
    Field { name, value, at, hidden: true, ..Field::default() }
}

fn symbol_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() { "Part" } else { name }.to_owned()
}

/// The first five fields and where they are. The rest is up to each part.
fn fields(s: &Drawn, package: Option<&Package>, settings: &Settings) -> Vec<Field> {
    let zero = Pt::default();
    let own = |name: &str, theirs: &str, value: &str, usual: usize| match s
        .shown
        .iter()
        .find(|x| x.is_visible() && x.is(theirs))
    {
        Some(shown) => {
            let (at, vertical, style) = beside(settings, shown, zero - middle(s), usual);
            let (name, value) = (name.to_owned(), value.to_owned());
            Field { name, value, at, vertical, style, hidden: false, show_name: false }
        }
        None => hidden(name, value, zero),
    };
    let prefix = package.map(|p| p.prefix.as_str()).filter(|p| !p.is_empty());
    let prefix = prefix.unwrap_or(&s.prefix).trim();
    let prefix = if prefix.is_empty() { "U" } else { prefix };
    let name = package.map_or(view(&s.name).0, |p| &p.name);
    let given = value(&s.props, "Value");
    let footprint = package.map_or("", |p| &p.footprint);
    vec![
        own("Reference", "Part Reference", prefix, look::PART),
        own("Value", "Value", &plain(if given.is_empty() { name } else { given }), look::VALUE),
        hidden("Footprint", footprint, zero),
        hidden("Datasheet", &plain(value(&s.props, "Datasheet")), zero),
        hidden("Description", &plain(value(&s.props, "Description")), zero),
    ]
}

/// Whether a pin is one for a supply that is not shown. It is on the net that is called like it.
fn is_supply(l: &Lead) -> bool {
    l.look & 0x80 != 0 && l.root == l.tip && l.kind == 7
}

/// The number of a pin in a unit. `None` if the unit leaves it out.
fn number(unit: Option<&Unit>, slot: usize) -> Option<String> {
    match unit.map(|u| u.pins.get(slot.wrapping_sub(1))) {
        Some(Some(Some((_, true)))) => None,
        Some(Some(Some((number, _)))) => Some(number.trim().replace(' ', "_")),
        _ => Some(slot.to_string()),
    }
}

/// The pins of a drawing with the numbers they have in a unit.
fn leads(s: &Drawn, unit: Option<&Unit>) -> Vec<Pin> {
    let flags = s.flags.unwrap_or(1);
    let (names, numbers) = (flags & 1 != 0, flags & 4 == 0);
    let (a, b) = s.frame();
    let from = middle(s);
    let lead = |l: &Lead| {
        let number = number(unit, l.slot)?;
        let d = l.root - l.tip;
        // Pins without a length point into the box.
        let sides = [
            (l.tip.x - a.x, Way::Right),
            (b.x - l.tip.x, Way::Left),
            (l.tip.y - a.y, Way::Down),
            (b.y - l.tip.y, Way::Up),
        ];
        let inwards = sides.into_iter().min_by_key(|(d, _)| d.abs()).map_or(Way::Right, |s| s.1);
        let is_point = d == Pt::default();
        let own = |name: &str| l.shown.iter().find(|x| x.name == name).map(|x| x.is_visible());

        let shows = |name: &str, usual: bool| {
            if own(name).unwrap_or(usual) { USUAL } else { 0 }
        };
        Some(Pin {
            name: pin_name(&l.name),
            number,
            kind: match l.kind {
                0 => PinKind::Input,
                1 => PinKind::Bidirectional,
                2 => PinKind::Output,
                3 => PinKind::OpenCollector,
                5 => PinKind::TriState,
                6 => PinKind::OpenEmitter,
                7 => PinKind::PowerIn,
                _ => PinKind::Passive,
            },
            shape: match (l.look & 4 != 0, l.look & 2 != 0) {
                (true, true) => PinShape::InvertedClock,
                (true, false) => PinShape::Inverted,
                (false, true) => PinShape::Clock,
                _ => PinShape::Line,
            },
            at: place(l.tip - from),
            way: if is_point { inwards } else { Way::of(d) },
            length: d.x.abs().max(d.y.abs()) * UNIT,
            hidden: is_supply(l),
            name_size: shows("Name", names),
            number_size: shows("Number", numbers),
        })
    };
    s.pins.iter().filter_map(lead).collect()
}
