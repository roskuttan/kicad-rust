//! Schematics.

mod check;
mod look;
mod page;
mod scope;
mod symbol;

use check::Connected;
pub use check::check;
pub use look::pin_place;

use crate::values::{description, net, text};
use crate::xml::Node;
use ecad_geom::{Rect, pt};
use ecad_import::schematic::{
    Direction, Field, LabelKind, Page, Pen, Power, Schematic, Sheet, SheetPin, Symbol, SymbolThing,
    TextStyle, VAlign, Way,
};
use ecad_import::{FrameLook, Level, Report, Symbols, file_name, frame};
use look::turn;
use page::Maker;
use scope::{Bus, Common, Scope};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use symbol::Libraries;
pub use symbol::{Device, Setting, build, field_name, supply_name};

/// The name of a footprint, by its library, the place of that on the web, and the package.
pub type FootprintNames<'a> = &'a dyn Fn(&str, &str, &str) -> Option<String>;

pub struct Drawn {
    pub schematic: Schematic,
    /// Texts can name these.
    pub values: BTreeMap<String, String>,
    /// What is connected in the file, for each page.
    pub connected: Vec<Connected>,
    pub report: Report,
}

struct Artist<'a, 'b> {
    common: Common<'a, 'b>,
    modules: HashMap<&'a str, &'a Node>,
    pages: Vec<Page>,
    /// The pages of modules, once they are drawn.
    of_module: HashMap<&'a str, usize>,
    connected: Vec<Connected>,
    names: HashSet<String>,
    /// How much is added to the numbers of the parts of a module, by the page and the key of its box.
    offsets: HashMap<(usize, String), i64>,
}

/// Draws all sheets. `drawing` is all that is in the file.
pub fn draw(drawing: &Node, footprint: FootprintNames) -> Option<Drawn> {
    let node = drawing.child("schematic")?;
    let mut values = BTreeMap::new();
    for a in node.list("attributes", "attribute") {
        values.insert(a.str("name").to_uppercase(), text(a.str("value")));
    }
    let layers = drawing.list("layers", "layer");
    let off = layers.filter(|l| l.yes("visible") == Some(false));
    let mut artist = Artist {
        common: Common {
            libraries: Libraries::of(node),
            globals: values.keys().cloned().collect(),
            hidden: off.filter_map(|l| u32::try_from(l.int("number")?).ok()).collect(),
            symbols: Symbols::default(),
            built: HashMap::new(),
            aliases: BTreeMap::new(),
            footprint,
            report: Report::default(),
        },
        modules: node.list("modules", "module").map(|m| (m.str("name"), m)).collect(),
        pages: Vec::new(),
        of_module: HashMap::new(),
        connected: Vec::new(),
        names: HashSet::new(),
        offsets: HashMap::new(),
    };
    let sheets: Vec<&Node> = node.list("sheets", "sheet").collect();
    let scope = artist.common.scope(node, &sheets, LabelKind::Global);
    artist.pages.resize_with(sheets.len(), Page::default);
    artist.connected.resize_with(sheets.len(), Connected::default);
    for (i, sheet) in sheets.iter().enumerate() {
        let name = sheet.child("description").map(|d| description(&d.text)).unwrap_or_default();
        let name = if name.is_empty() { format!("Sheet {}", i + 1) } else { name };
        let (page, connected) = artist.sheet(&scope, sheet, i, i);
        artist.pages[i] = Page { name: artist.unique(&name), number: (i + 1).to_string(), ..page };
        artist.connected[i] = connected;
    }

    let Artist { common, mut pages, mut connected, offsets, .. } = artist;
    let Common { symbols, aliases, mut report, hidden, .. } = common;
    tell_hidden(drawing, node, &hidden, &mut report);
    let framed = fit(&mut pages, &symbols.all);
    if pages.is_empty() {
        pages.push(Page { name: "Sheet 1".to_owned(), ..Page::default() });
        connected.push(Connected::default());
    }
    let mut schematic = Schematic {
        tops: (0..sheets.len().max(1)).collect(),
        pages,
        symbols: symbols.all,
        aliases: aliases.into_iter().collect(),
        variants: node
            .list("variantdefs", "variantdef")
            .map(|v| v.str("name").to_owned())
            .collect(),
        // Sheets have a frame of their own or none.
        frame: framed.then(|| frame(FrameLook { border: false, title: false, margin: 0 })),
    };
    schematic.number_power();
    name_uses(&mut schematic, &offsets);
    Some(Drawn { schematic, values, connected, report })
}

/// Says that drawings on layers that are switched off are left out.
fn tell_hidden(drawing: &Node, node: &Node, hidden: &HashSet<u32>, report: &mut Report) {
    let mut used = BTreeSet::new();
    let sheets = node.list("sheets", "sheet").flat_map(|s| s.all("plain"));
    for n in sheets.flat_map(|p| &p.children) {
        if hidden.contains(&n.layer()) {
            used.insert(n.layer());
        }
    }
    for l in drawing
        .list("layers", "layer")
        .filter(|l| used.iter().any(|u| Some(i64::from(*u)) == l.int("number")))
    {
        let text = "Drawings on layers that are switched off in the original are left out";
        report.item(Level::Info, text, l.str("name"));
    }
}

/// Chooses the sizes of the pages. Says whether there is a sheet with a frame of its own.
fn fit(pages: &mut [Page], symbols: &[Symbol]) -> bool {
    let has_pin = |s: &Symbol| s.items.iter().any(|i| matches!(i.thing, SymbolThing::Pin(_)));
    // A frame is a part without pins that is nearly as large as all that is on its sheet.
    let is_framed = |page: &Page, all: Rect| {
        let area = |r: Rect| {
            let (w, h) = r.size();
            w as f64 * h as f64
        };
        page.parts.iter().filter(|p| !has_pin(&symbols[p.symbol])).any(|p| {
            let own = symbols[p.symbol].bounds();
            let own = Rect::of([own.min, own.max].map(|q| p.at + p.turn.apply(q)));
            area(own) > area(all) * 0.6 && area(own) > 1e16
        })
    };
    let spaces: Vec<Rect> = pages.iter().map(|p| p.bounds(symbols)).collect();
    let framed = pages.iter().zip(&spaces).any(|(p, s)| is_framed(p, *s));
    for (page, space) in pages.iter_mut().zip(spaces) {
        page.fit(space, framed);
    }
    framed
}

/// Gives the parts of modules their names on the board, which differ for each use.
fn name_uses(s: &mut Schematic, offsets: &HashMap<(usize, String), i64>) {
    let uses = s.uses();
    for (i, u) in uses.iter().enumerate() {
        let mut above = Vec::new();
        let mut at = uses[i].parent;
        while let Some((parent, sheet)) = at {
            let page = uses[parent].page;
            let key = s.pages[page].sheets[sheet].key.clone();
            above.push((offsets.get(&(page, key.clone())).copied().unwrap_or(0), key));
            at = uses[parent].parent;
        }
        if above.is_empty() {
            continue;
        }
        let symbols = &s.symbols;
        for p in s.pages[u.page].parts.iter_mut().filter(|p| symbols[p.symbol].power == Power::No) {
            // The innermost module comes first.
            let own = p.field("Reference").to_owned();
            let name = above.iter().fold(own, |name, (offset, key)| in_module(&name, key, *offset));
            p.references.push((u.path.clone(), name));
        }
    }
}

/// The name of a part of a module on the board: `MODULE:R1`, or `R101` if the module counts from
/// 100 on.
fn in_module(name: &str, module: &str, offset: i64) -> String {
    let letters = name.trim_end_matches(|c: char| c.is_ascii_digit());
    match name[letters.len()..].parse::<i64>() {
        Ok(number) if offset > 0 => format!("{letters}{}", number.saturating_add(offset)),
        _ => format!("{module}:{name}"),
    }
}

impl<'a> Artist<'a, '_> {
    /// A name no other page has, also as a file.
    fn unique(&mut self, name: &str) -> String {
        let short: String = file_name(name).chars().take(60).collect();
        let short = short.trim().to_owned();
        let mut out = short.clone();
        for i in 2.. {
            if self.names.insert(out.to_lowercase()) {
                break;
            }
            out = format!("{short} {i}");
        }
        out
    }

    /// Draws a sheet, which is number `index` in its scope and goes to a page.
    fn sheet(
        &mut self,
        scope: &Scope<'a>,
        node: &'a Node,
        index: usize,
        on: usize,
    ) -> (Page, Connected) {
        let boxes = node.list("moduleinsts", "moduleinst").filter_map(|n| self.module(n, on));
        let boxes: Vec<Sheet> = boxes.collect();
        let mut maker = Maker::new(scope, index, &mut self.common.report);
        maker.page.sheets = boxes;
        maker.draw(node, &self.common.symbols.all);
        (maker.page, maker.connected)
    }

    /// The box for a module, whose page is drawn if it is not there yet.
    fn module(&mut self, n: &'a Node, on: usize) -> Option<Sheet> {
        let name = n.str("module");
        let Some(module) = self.modules.get(name).copied() else {
            let text = "Modules that are not in the file";
            self.common.report.item(Level::Lost, text, name);
            return None;
        };
        let page = match self.of_module.get(name) {
            Some(page) => *page,
            None => self.module_page(name, module),
        };
        let key = n.str("name").to_owned();
        self.offsets.insert((on, key.clone()), n.int("offset").unwrap_or(0));
        let turn = turn(n.rot());
        let half = pt(module.length("dx").unwrap_or(0) / 2, module.length("dy").unwrap_or(0) / 2);
        let around = Rect::of([turn.apply(half), turn.apply(pt(-half.x, -half.y))]);
        let port = |p: &Node| {
            let along = p.length("coord").unwrap_or(0);
            let (side, at) = match p.str("side") {
                "right" => (Way::Right, pt(half.x, -along)),
                "top" => (Way::Up, pt(along, -half.y)),
                "bottom" => (Way::Down, pt(along, half.y)),
                _ => (Way::Left, pt(-half.x, -along)),
            };
            let raw = p.str("name");
            SheetPin {
                name: port_name(raw),
                at: n.at() + turn.apply(at),
                side: side.turned(turn),
                direction: match p.str("direction") {
                    "in" => Direction::Input,
                    "out" => Direction::Output,
                    "hiz" => Direction::TriState,
                    "" | "io" => Direction::Bidirectional,
                    _ => Direction::Passive,
                },
                style: TextStyle::default(),
            }
        };
        let at = n.at() + around.min;
        let title = Field { value: key.clone(), at: at + pt(0, -600_000), ..Field::default() };
        let size = around.max - around.min;
        let below = TextStyle { v_align: VAlign::Top, ..TextStyle::default() };
        Some(Sheet {
            key,
            page,
            name: title,
            file: Field { at: at + pt(0, size.y + 600_000), style: below, ..Field::default() },
            at,
            size,
            pen: Pen::default(),
            fill: None,
            pins: module.list("ports", "port").map(port).collect(),
        })
    }

    /// Draws all sheets of a module next to each other on one page.
    fn module_page(&mut self, name: &'a str, module: &'a Node) -> usize {
        let page = self.pages.len();
        self.pages.push(Page::default());
        self.connected.push(Connected::default());
        self.of_module.insert(name, page);
        let sheets: Vec<&Node> = module.list("sheets", "sheet").collect();
        let scope = self.common.scope(module, &sheets, LabelKind::Hierarchical);
        let mut whole = Page::default();
        for (i, sheet) in sheets.iter().enumerate() {
            let (mut next, connected) = self.sheet(&scope, sheet, i, page);
            self.connected[page].append(connected);
            if i > 0 {
                let symbols = &self.common.symbols.all;
                let (all, own) = (whole.bounds(symbols), next.bounds(symbols));
                let grid = |v: i32| v.div_euclid(2_540_000) * 2_540_000;
                next.shift(pt(
                    grid(all.max.x - own.min.x) + 12_700_000,
                    grid(all.min.y - own.min.y),
                ));
            }
            append(&mut whole, next);
        }
        if sheets.len() > 1 {
            let text = "Modules with several sheets have them side by side on one page";
            self.common.report.item(Level::Changed, text, name);
        }
        whole.name = self.unique(name);
        self.pages[page] = whole;
        page
    }
}

/// Puts what is on one page on another one, too.
fn append(to: &mut Page, from: Page) {
    to.parts.extend(from.parts);
    to.wires.extend(from.wires);
    to.entries.extend(from.entries);
    to.junctions.extend(from.junctions);
    to.no_connects.extend(from.no_connects);
    to.labels.extend(from.labels);
    to.sheets.extend(from.sheets);
    to.figures.extend(from.figures);
    to.texts.extend(from.texts);
}

/// Ports can be nets or buses.
fn port_name(raw: &str) -> String {
    let bus = Bus::read(raw).filter(|b| b.members.len() > 1 || raw.contains(':'));
    bus.map_or_else(|| net(raw), |b| b.name)
}

#[cfg(test)]
mod tests;
