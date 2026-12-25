//! The parts that go on the board or into a parts list, with the units of one package put
//! together. Port of KiCad's `NETLIST_EXPORTER_XML`, which is what a board is updated from.

use crate::area::Area;
use crate::classes::named_on;
use crate::design::{Design, Part};
use crate::island::stacked_numbers;
use crate::graphics::{Drawing, DrawingKind};
use crate::model::{LibSymbol, PinKind, Symbol};
use crate::netlist::natural_order;
use crate::nets::Nets;
use crate::variants::{Difference, by_path};
use ecad_geom::{Geometry, Rect, pt};
use ecad_sexpr::markup::unescape;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

/// Who a list of components is for, which decides what is left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Board,
    PartsList,
}

/// A part as one package, whatever number of symbols it has.
#[derive(Debug, Clone)]
pub struct Component {
    pub reference: String,
    pub value: String,
    /// `Library:Name`, or empty if none was chosen.
    pub footprint: String,
    /// The other fields in order, then the footprint, the datasheet and the description.
    pub fields: Vec<(String, String)>,
    /// Those of the sheet symbol. The first two are the sheet's name and file.
    pub sheet_fields: Vec<(String, String)>,
    /// The symbol that stands for the package, as an index into [`Design::parts`].
    pub part: usize,
    /// All its symbols on this sheet, with that one last.
    pub parts: Vec<usize>,
    /// The ids of those symbols.
    pub ids: Vec<String>,
    pub sheet: usize,
    /// The names of the sheets, `/Power/Charger/`.
    pub sheet_name: String,
    /// The sheets as the board has them, `/uuid/uuid/`. The top page is just `/`.
    pub sheet_path: String,
    /// The library symbol. Without a library if the page has a version of its own.
    pub lib_id: String,
    pub description: String,
    pub keywords: String,
    /// Which footprints fit.
    pub filters: Vec<String>,
    pub in_bom: bool,
    pub in_simulation: bool,
    pub in_position_files: bool,
    pub dnp: bool,
    /// Pads that share a number are joined inside the part.
    pub same_number_joined: bool,
    pub jumpers: Vec<Vec<String>>,
    pub classes: Vec<String>,
    /// The name of each unit, with its pins.
    pub units: Vec<(String, Vec<String>)>,
    pub terminals: Vec<Terminal>,
    /// What is different in which variant. Only for boards, which hold all variants.
    pub variants: Vec<ComponentVariant>,
}

/// What is different about a component in one variant. `None` where nothing is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComponentVariant {
    pub name: String,
    pub in_bom: Option<bool>,
    pub in_simulation: Option<bool>,
    pub in_position_files: Option<bool>,
    pub dnp: Option<bool>,
    /// The library symbol in place of the usual one.
    pub lib_id: Option<String>,
    pub fields: Vec<(String, String)>,
}

/// A pin of a component with the net it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terminal {
    pub number: String,
    pub net: String,
    pub name: String,
    /// The name and the number together, `EN_7`, which boards show on the pad.
    pub function: String,
    pub kind: PinKind,
    /// A cross on the page says that nothing else belongs on this net.
    pub no_connect: bool,
}

/// What the sheet symbols above a sheet say about everything on it.
#[derive(Clone, Copy)]
struct Kept {
    board: bool,
    bom: bool,
    simulation: bool,
    fitted: bool,
}

impl Kept {
    const ALL: Kept = Kept { board: true, bom: true, simulation: true, fitted: true };

    fn and(self, o: Kept) -> Kept {
        Kept {
            board: self.board && o.board,
            bom: self.bom && o.bom,
            simulation: self.simulation && o.simulation,
            fitted: self.fitted && o.fitted,
        }
    }

    /// With what a variant changes.
    fn varied(self, d: Option<&Difference>) -> Kept {
        let Some(d) = d else { return self };
        Kept {
            board: d.on_board.unwrap_or(self.board),
            bom: d.in_bom.unwrap_or(self.bom),
            simulation: d.in_simulation.unwrap_or(self.simulation),
            fitted: d.dnp.map_or(self.fitted, |dnp| !dnp),
        }
    }
}

/// The areas of a page, with what each says about the symbols in it.
struct Areas(Vec<(Area, Kept)>);

impl Areas {
    fn of(design: &Design, sheet: usize, variant: &str) -> Areas {
        let page = design.page(sheet);
        let path = &design.sheets[sheet].path;
        let doc = &page.doc;
        let says = |a: &Area, name: &str, no: &str| {
            let word = doc.find(a.node, name).and_then(|n| doc.arg(n, 0));
            word.is_none_or(|w| doc.raw(w) != no)
        };
        let kept = |a: &Area| Kept {
            board: says(a, "on_board", "no"),
            bom: says(a, "in_bom", "no"),
            simulation: says(a, "exclude_from_sim", "yes"),
            fitted: says(a, "dnp", "yes"),
        };
        let kept = |a: &Area| {
            let uses = if variant.is_empty() { Vec::new() } else { by_path(doc, a.node, page.version) };
            let here = uses.iter().find(|(p, _)| p == path);
            kept(a).varied(here.and_then(|(_, all)| all.iter().find(|d| d.variant == variant)))
        };
        let with_kept = |a: Area| {
            let kept = kept(&a);
            (a, kept)
        };
        Areas(Area::all_on(page).into_iter().map(with_kept).collect())
    }

    fn around(&self, r: Rect) -> impl Iterator<Item = &(Area, Kept)> {
        self.0.iter().filter(move |(a, _)| a.touches_box(r))
    }
}

struct Gatherer<'a> {
    design: &'a Design,
    variant: &'a str,
    areas: Vec<Areas>,
    /// By sheet, from the sheet symbols above it.
    above: Vec<Kept>,
    /// The parts of packages with several units, by their reference in capitals.
    packages: HashMap<String, Vec<usize>>,
}

impl Design {
    /// All components, sheet by sheet in the order of their references.
    pub fn components(&self, nets: &Nets, audience: Audience) -> Vec<Component> {
        let mut terminals: HashMap<&str, Vec<Terminal>> = HashMap::new();
        for net in &nets.all {
            for n in &net.nodes {
                terminals.entry(&n.reference).or_default().push(Terminal {
                    number: n.pin.clone(),
                    net: net.name.clone(),
                    name: n.name.clone(),
                    function: n.function.clone(),
                    kind: n.kind,
                    no_connect: n.no_connect,
                });
            }
        }
        // The board has the parts as they are without a variant, and beside them what differs.
        let names = if audience == Audience::Board { self.variants() } else { Vec::new() };
        let chosen = if audience == Audience::Board { "" } else { self.variant() };
        let g = Gatherer::new(self, chosen);
        let others: Vec<Gatherer> = names.iter().map(|v| Gatherer::new(self, &v.name)).collect();
        let mut done = HashSet::new();
        let mut all = Vec::new();
        for (sheet, s) in self.sheets.iter().enumerate() {
            let mut packages: Vec<Vec<usize>> = Vec::new();
            let mut by_reference: HashMap<String, usize> = HashMap::new();
            for i in s.parts.clone() {
                let part = &self.parts[i];
                let kept = g.kept(i);
                let wanted = if audience == Audience::Board { kept.board } else { kept.bom };
                if !wanted || part.reference.starts_with('#') || self.lib(part).is_none() {
                    continue;
                }
                let key = part.reference.to_lowercase();
                let at = *by_reference.entry(key).or_insert_with(|| {
                    packages.push(Vec::new());
                    packages.len() - 1
                });
                packages[at].push(i);
            }
            let reference = |p: &Vec<usize>| self.parts[p[0]].reference.to_lowercase();
            packages.sort_by(|a, b| natural_order(&reference(a), &reference(b)));
            for mut parts in packages {
                // The symbol with the lowest id stands for the package.
                let uuid = |i: usize| g.symbol(i).uuid.as_str();
                let Some(at) = (0..parts.len()).min_by_key(|&k| uuid(parts[k])) else { continue };
                let main = parts.remove(at);
                parts.push(main);
                let part = &self.parts[main];
                let several = self.lib(part).is_some_and(|l| l.units > 1);
                if several && !done.insert(part.reference.clone()) {
                    continue;
                }
                let own = terminals.get(part.reference.as_str()).cloned().unwrap_or_default();
                let mut c = g.component(sheet, main, parts, several, own);
                c.variants = others.iter().filter_map(|o| o.variant_of(main, &c)).collect();
                all.push(c);
            }
        }
        all
    }

    fn lib(&self, part: &Part) -> Option<&LibSymbol> {
        self.page(part.sheet).lib(self.symbol(part))
    }

    /// Tells what goes into a simulation.
    pub fn simulated(&self) -> Simulated<'_> {
        Simulated(Gatherer::new(self, self.variant()))
    }
}

/// Tells what goes into a simulation. A thing can be left out by itself, by an area around it, or
/// by the sheet symbols above it.
pub struct Simulated<'a>(Gatherer<'a>);

impl Simulated<'_> {
    pub fn has_sheet(&self, sheet: usize) -> bool {
        self.0.above[sheet].simulation
    }

    /// `part` is an index into [`Design::parts`].
    pub fn has_part(&self, part: usize) -> bool {
        self.0.kept(part).simulation
    }

    /// Whether a text on the page goes in, which can have commands for the simulator.
    pub fn has_text(&self, sheet: usize, text: &Drawing) -> bool {
        let doc = &self.0.design.page(sheet).doc;
        let place = match &text.kind {
            DrawingKind::Note(note) => Rect::of([note.at]),
            DrawingKind::Box(text) => Rect::of([text.from, text.to]),
            _ => return false,
        };
        let word = doc.find(text.node, "exclude_from_sim").and_then(|n| doc.arg(n, 0));
        self.has_sheet(sheet)
            && word.is_none_or(|w| doc.raw(w) != "yes")
            && self.0.areas[sheet].around(place).all(|(_, k)| k.simulation)
    }
}

impl<'a> Gatherer<'a> {
    fn new(design: &'a Design, variant: &'a str) -> Gatherer<'a> {
        let areas = |s| Areas::of(design, s, variant);
        let areas: Vec<Areas> = (0..design.sheets.len()).map(areas).collect();
        let mut packages: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, p) in design.parts.iter().enumerate() {
            packages.entry(p.reference.to_lowercase()).or_default().push(i);
        }
        let mut g = Gatherer { design, variant, areas, above: Vec::new(), packages };
        g.above = (0..design.sheets.len()).map(|s| g.kept_above(s)).collect();
        g
    }

    /// A symbol as it is in the chosen variant, or without any.
    fn symbol(&self, part: usize) -> &'a Symbol {
        let part = &self.design.parts[part];
        match self.variant.is_empty() {
            true => &self.design.page(part.sheet).symbols[part.symbol],
            false => self.design.symbol(part),
        }
    }

    fn value(&self, part: usize) -> &'a str {
        let part = &self.design.parts[part];
        part.plain_value.as_ref().filter(|_| self.variant.is_empty()).unwrap_or(&part.value)
    }

    /// What is different about a component in the variant of this gatherer. `c` is how it is
    /// without one.
    fn variant_of(&self, part: usize, c: &Component) -> Option<ComponentVariant> {
        let design = self.design;
        let kept = self.kept(part);
        let differs = |new: bool, old: bool| (new != old).then_some(new);
        let mut v = ComponentVariant {
            name: self.variant.to_owned(),
            in_bom: differs(kept.bom, c.in_bom),
            in_simulation: differs(kept.simulation, c.in_simulation),
            dnp: differs(!kept.fitted, c.dnp),
            ..ComponentVariant::default()
        };
        let part = &design.parts[part];
        let symbol = &design.page(part.sheet).symbols[part.symbol];
        if let Some(d) = design.difference(part, self.variant) {
            let placed = d.in_position_files.unwrap_or(c.in_position_files);
            v.in_position_files = differs(placed, c.in_position_files);
            v.lib_id = d.symbol.clone();
            let varied = design.varied(part.sheet, symbol, d);
            let mut put = |name: &str, value: &str| {
                let value = design.symbol_value(symbol, value, part.sheet);
                v.fields.push((unescape(name), unescape(&value)));
            };
            let mut own: Vec<_> = d.fields.iter().collect();
            own.sort();
            for (name, value) in own.into_iter().filter(|(n, v)| symbol.field(n) != Some(v)) {
                put(name, value);
            }
            let set = |name: &str| d.fields.iter().any(|(n, _)| n == name);
            for (old, new) in symbol.fields.iter().zip(&varied.fields) {
                if old.value != new.value && !set(&new.name) {
                    put(&new.name, &new.value);
                }
            }
            // Fields that only the other library symbol has.
            let page = design.page(part.sheet);
            if let Some(lib) = page.lib(&varied).filter(|_| varied.lib != symbol.lib) {
                for f in page.lib_fields(lib) {
                    let is_new = symbol.field(&f.name).is_none() && !set(&f.name);
                    if is_new && !f.value.is_empty() && !f.name.starts_with("ki_") {
                        put(&f.name, &f.value);
                    }
                }
            }
        }
        let same = ComponentVariant { name: v.name.clone(), ..ComponentVariant::default() };
        (v != same).then_some(v)
    }

    fn kept_above(&self, sheet: usize) -> Kept {
        let Some((above, symbol)) = self.design.sheets[sheet].parent else { return Kept::ALL };
        let s = &self.design.page(above).sheets[symbol];
        let own =
            Kept { board: s.on_board, bom: s.in_bom, simulation: s.in_simulation, fitted: !s.dnp };
        let own = own.varied(self.design.box_difference(above, symbol, self.variant));
        let around = self.areas[above].around(Rect::of([s.at, s.at + s.size]));
        around.fold(own.and(self.kept_above(above)), |k, (_, a)| k.and(*a))
    }

    /// What a part, the areas it is in and the sheets it is on say together.
    fn kept(&self, part: usize) -> Kept {
        let part = &self.design.parts[part];
        let s = &self.design.page(part.sheet).symbols[part.symbol];
        let own =
            Kept { board: s.on_board, bom: s.in_bom, simulation: s.in_simulation, fitted: !s.dnp };
        let own = own.varied(self.design.difference(part, self.variant));
        let around = self.areas_around(part);
        around.fold(own.and(self.above[part.sheet]), |k, (_, a)| k.and(*a))
    }

    fn areas_around(&self, part: &Part) -> impl Iterator<Item = &(Area, Kept)> {
        let areas = &self.areas[part.sheet];
        let body = if areas.0.is_empty() { Rect::default() } else { body(self.design, part) };
        areas.around(body)
    }

    fn component(
        &self,
        sheet: usize,
        main: usize,
        parts: Vec<usize>,
        several: bool,
        terminals: Vec<Terminal>,
    ) -> Component {
        let design = self.design;
        let part = &design.parts[main];
        let symbol = self.symbol(main);
        let lib = design.page(part.sheet).lib(symbol);
        let kept = self.kept(main);
        // Every unit can have its own fields. The lowest unit that says something counts.
        let mut units = match several {
            true => self.packages[&part.reference.to_lowercase()].clone(),
            false => vec![main],
        };
        let shown = |i: usize, value: &str| {
            let p = &design.parts[i];
            unescape(&design.symbol_value(self.symbol(i), value, p.sheet))
        };
        let mut fields: Vec<(String, String)> = Vec::new();
        for &i in &units {
            for f in self.symbol(i).fields.iter().filter(is_own) {
                let name = unescape(&f.name);
                if !fields.iter().any(|(n, _)| *n == name) {
                    fields.push((name, String::new()));
                }
            }
        }
        units.sort_by_key(|&i| (design.parts[i].unit, &self.symbol(i).uuid));
        let first = |name: &str| {
            let on = |i: usize| {
                let field = self.symbol(i).fields.iter().find(|f| unescape(&f.name) == name)?;
                Some(shown(i, &field.value)).filter(|v| !v.is_empty())
            };
            units.iter().find_map(|&i| on(i)).unwrap_or_default()
        };
        for (name, value) in &mut fields {
            *value = first(name);
        }
        let footprint = first("Footprint");
        fields.push(("Footprint".to_owned(), footprint.clone()));
        fields.extend(["Datasheet", "Description"].map(|n| (n.to_owned(), first(n))));
        let value = units.iter().map(|&i| unescape(self.value(i))).find(|v| !v.is_empty());
        let top = &design.sheets[sheet].path[1..];
        let sheet_path = match top.split_once('/') {
            Some((_, below)) => format!("/{below}/"),
            None => "/".to_owned(),
        };
        Component {
            reference: part.reference.clone(),
            value: value.unwrap_or_else(|| "~".to_owned()),
            footprint,
            fields,
            sheet_fields: self.sheet_fields(sheet),
            part: main,
            sheet,
            sheet_name: unescape(&design.sheets[sheet].name),
            sheet_path,
            lib_id: match lib {
                // Under another name it is the page's own version.
                Some(l) if l.name != symbol.lib_id => l.name.clone(),
                _ => symbol.lib_id.clone(),
            },
            description: lib.map_or(String::new(), |l| l.description.clone()),
            keywords: lib.map_or(String::new(), |l| l.keywords.clone()),
            filters: lib.map_or(Vec::new(), |l| l.filters.clone()),
            in_bom: kept.bom,
            in_simulation: kept.simulation,
            in_position_files: symbol.in_position_files,
            dnp: !kept.fitted,
            same_number_joined: lib.is_some_and(|l| l.same_number_joined),
            jumpers: lib.map_or(Vec::new(), |l| l.jumpers.clone()),
            classes: self.classes(&units).into_iter().collect(),
            units: self.units(&parts),
            ids: parts.iter().map(|&i| self.symbol(i).uuid.clone()).collect(),
            parts,
            terminals,
            variants: Vec::new(),
        }
    }

    fn sheet_fields(&self, sheet: usize) -> Vec<(String, String)> {
        let design = self.design;
        let Some((above, symbol)) = design.sheets[sheet].parent else {
            let path = &design.pages[design.sheets[sheet].page].0;
            let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
            let listed = design.project.top_sheets.iter().any(|t| {
                Path::new(&t.file).file_name() == path.file_name()
            });
            let name = match &design.sheets[sheet].own_name {
                own if listed || !path.with_extension("kicad_pro").exists() => own.clone(),
                _ => part(path.file_stem()),
            };
            return vec![
                ("Sheetname".to_owned(), name),
                ("Sheetfile".to_owned(), part(path.file_name())),
            ];
        };
        let usual = &design.page(above).sheets[symbol];
        let own = design.sheets[sheet].own.as_deref().filter(|_| !self.variant.is_empty());
        let fields = &own.unwrap_or(usual).fields;
        let shown = |f: &crate::Field| {
            let name = match f.name.as_str() {
                "Sheet name" => "Sheetname",
                "Sheet file" => "Sheetfile",
                name => name,
            };
            (unescape(name), unescape(&design.shown(&f.value, above, fields)))
        };
        fields.iter().map(shown).collect()
    }

    /// The component classes that the symbols, their sheets, and the areas around both give.
    fn classes(&self, parts: &[usize]) -> BTreeSet<String> {
        const NAME: &str = "Component Class";
        let design = self.design;
        let mut all = BTreeSet::new();
        for &i in parts {
            let part = &design.parts[i];
            let symbol = self.symbol(i);
            for f in symbol.fields.iter().filter(|f| f.name == NAME) {
                all.insert(unescape(&design.symbol_value(symbol, &f.value, part.sheet)));
            }
            let from = |sheet: usize, a: &Area| {
                let on = a.directives.iter();
                on.flat_map(|&d| named_on(design, sheet, d, NAME)).collect::<Vec<_>>()
            };
            for (a, _) in self.areas_around(part) {
                all.extend(from(part.sheet, a));
            }
            let mut at = part.sheet;
            while let Some((above, symbol)) = design.sheets[at].parent {
                let s = &design.page(above).sheets[symbol];
                for (a, _) in self.areas[above].around(Rect::of([s.at, s.at + s.size])) {
                    all.extend(from(above, a));
                }
                at = above;
            }
        }
        all.remove("");
        all
    }

    /// Every unit of the library symbol. Those that are placed can have a library symbol of
    /// their own.
    fn units(&self, parts: &[usize]) -> Vec<(String, Vec<String>)> {
        let design = self.design;
        let main = parts.last().and_then(|&i| design.lib(&design.parts[i]));
        let Some(main) = main else { return Vec::new() };
        let unit = |unit: u32| {
            let placed = parts.iter().rev().find(|&&i| design.parts[i].unit == unit);
            let own = placed.and_then(|&i| design.lib(&design.parts[i]));
            let lib = own.filter(|l| l.units >= unit).unwrap_or(main);
            let name = lib.unit_names.iter().find(|(u, _)| *u == unit).map(|(_, n)| n.clone());
            let mut pins: Vec<_> = lib.pins.iter().filter(|p| p.unit == 0 || p.unit == unit).collect();
            pins.sort_by_key(|p| (p.at.x, p.at.y));
            let mut seen = HashSet::new();
            let numbers = pins.iter().flat_map(|p| stacked_numbers(&p.number));
            let numbers = numbers.filter(|n| !n.is_empty() && seen.insert(n.clone())).collect();
            (name.unwrap_or_else(|| letters(unit)), numbers)
        };
        (1..=main.units).map(unit).collect()
    }
}

/// Whether a field is the user's own and goes into lists.
fn is_own(f: &&crate::Field) -> bool {
    const KNOWN: [&str; 5] = ["Reference", "Value", "Footprint", "Datasheet", "Description"];
    !f.private && !KNOWN.contains(&f.name.as_str())
}

/// `A` to `Z`, then `AA`.
fn letters(mut n: u32) -> String {
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push((b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    out.iter().rev().collect()
}

/// The space a symbol takes on its page with its pins, without its fields.
fn body(design: &Design, part: &Part) -> Rect {
    let symbol = design.symbol(part);
    let mut r = Rect::default();
    let mut add = |p| r.add(symbol.at + symbol.turn.apply(p));
    let Some(lib) = design.lib(part) else { return r };
    let is_shown = |unit: u32, body: u32| {
        (unit == 0 || unit == part.unit) && (body == 0 || body == symbol.body)
    };
    for p in lib.pins.iter().filter(|p| is_shown(p.unit, p.body)) {
        add(p.at);
    }
    for d in lib.drawings.iter().filter(|d| is_shown(d.unit, d.body)) {
        let crate::DrawingKind::Figure(f) = &d.kind else { continue };
        match &f.geometry {
            Geometry::Line(a, b) | Geometry::Rect { a, b, .. } => [*a, *b].into_iter().for_each(&mut add),
            Geometry::Circle { center, radius } => {
                add(*center - pt(*radius, *radius));
                add(*center + pt(*radius, *radius));
            }
            Geometry::Arc(a) => [a.start, a.mid, a.end].into_iter().for_each(&mut add),
            Geometry::Polygon(c) => c.points().iter().copied().for_each(&mut add),
            Geometry::Bezier(p) => p.iter().copied().for_each(&mut add),
            Geometry::Ellipse { center, major, .. } => {
                add(*center - pt(*major, *major));
                add(*center + pt(*major, *major));
            }
        }
    }
    r
}
