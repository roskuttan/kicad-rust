//! The words for schematics.

mod draw;
mod follow;
mod net;
mod part;
mod way;

use crate::board::bounds;
use crate::values::*;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_library::Libraries;
use ecad_schematic::{Design, Edit, EditAll, EditError, Item, LabelKind, Page, unescape};
use ecad_sexpr::NodeId;
use follow::Go;
use kern_script::world::{Call, Datum, Refusal, Thing, Words, World};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;

const KINDS: [(&str, &str); 7] = [
    ("sheet", "a sheet"),
    ("part", "a part"),
    ("pin", "a pin"),
    ("net", "a net"),
    ("wire", "a wire"),
    ("label", "a label"),
    ("note", "a text on the sheet"),
];
const SHEET: u8 = 0;
const PART: u8 = 1;
const PIN: u8 = 2;
const NET: u8 = 3;
const WIRE: u8 = 4;
const LABEL: u8 = 5;
const NOTE: u8 = 6;

pub static WORDS: LazyLock<Words> = LazyLock::new(|| {
    Words::new(
        &KINDS,
        "
sheet(name:str|num=) sheet
sheets() list
on(sheet:sheet|str|num) +sheet
selected list
part(ref:str) part
parts(pattern:str|list=,value:str=,lib:str=,net:net|str=,sheet:sheet|str=) list
add(symbol:str,ref:str=,x:num|list=,y:num=,rot:num=,mirror:bool=,value:str=,footprint:str=,unit:num=) +part
symbols(pattern:str) list
net(name:str) net
nets(pattern:str=) list
wires(net:net|str=) list
labels(pattern:str=) list
texts() list
unconnected() list
overlaps() list
wire(*points:list|pin|label) +list
label(name:str,*at:pin|list,kind:str=,rot:num=) +label|list
power(name:str,*at:pin|list,rot:num=) +part|list
nc(*pins:pin|list) +none
text(text:str,x:num|list,y:num=,size:num=,rot:num=) +note
delete(*things:part|wire|label|note|list) +none

sheet|pin|wire|label.name() str
net.name() str
sheet.number() str
sheet.size() list
sheet.box() list
sheet.parts() list
sheet.pins() list
sheet.sheets() list

part.ref(to:str=) str/same
part.value(to:str=) str/same
part.footprint(to:str=) str/same
part.field(name:str) str
part.set(name:str,to:str|num) +same
part.lib() str
part.unit() num
part.units() list
part.sheet() sheet
part.pins(pattern:str=) list
part.pin(name:str|num) pin
part.nets() list
part.box() list
part.size() list
part.at(x:num|list|pin=,y:num=,rot:num=) list/same
part.rot(deg:num=) num/same
part.turn(deg:num) +same
part.mirror(on:bool=) bool/same
part.dnp(on:bool=) bool/same
part.bom(on:bool=) bool/same
part|label|note.move(dx:num|list=,dy:num=) +same
part|wire|label|note.delete() +none

pin.number() str
pin.kind() str
pin.part() part
pin.at() list
pin.out() list
pin.net() net
pin.nc(on:bool=) bool/same

net.pins() list
net.parts() list
net.wires() list
net.labels() list

wire.ends() list
wire|label.net() net
label.kind() str
label|note.text(to:str=) str/same
label|note.at(x:num|list|pin=,y:num=) list/same
label|note.rot() num
",
    )
});

/// One step of the grid that pins stand on, 50 mil. Scripts count in these.
pub const STEP: Nm = 1_270_000;
/// More than the largest paper.
const FAR: f64 = 2000.0;

/// Where scripts measure from, in the file's coordinates.
#[derive(Clone, Copy, Debug)]
struct Grid {
    origin: Pt,
}

impl Grid {
    /// The lower left corner of the paper, moved up to the grid of its upper left one.
    fn of(page: &Page) -> Grid {
        let height = ecad_geom::round(page.paper.size.y * ecad_geom::MM as f64);
        Grid { origin: pt(0, height / STEP * STEP) }
    }

    fn to_file(self, p: [f64; 2]) -> Result<Pt, Refusal> {
        if p.iter().any(|v| v.abs() > FAR) {
            let at = format!("[{},{}] is far off the sheet", short(p[0]), short(p[1]));
            return refuse(at, "count in steps of the grid, sheet().size says how many there are");
        }
        let nm = |v: f64| ecad_geom::round(v * STEP as f64);
        Ok(pt(self.origin.x + nm(p[0]), self.origin.y - nm(p[1])))
    }

    fn to_script(self, p: Pt) -> [f64; 2] {
        let steps = |a: Nm, b: Nm| (a as i64 - b as i64) as f64 / STEP as f64;
        [steps(p.x, self.origin.x), steps(self.origin.y, p.y)]
    }

    fn datum(self, p: Pt) -> Datum {
        numbers(self.to_script(p))
    }

    fn shown(self, p: Pt) -> String {
        let [x, y] = self.to_script(p);
        format!("{},{}", short(x), short(y))
    }

    /// `[x0,y0,x1,y1]`, lower left and upper right corner.
    fn box_of(self, r: &Rect) -> [f64; 4] {
        let (a, b) = (self.to_script(pt(r.min.x, r.max.y)), self.to_script(pt(r.max.x, r.min.y)));
        [a[0], a[1], b[0], b[1]]
    }
}

/// What a thing of a script stands for. Sheets are numbers in [`SheetWorld::paths`].
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Sheet(u32),
    /// A symbol, wire, label or text on a sheet, or a pin of a sheet's box.
    Item(u32, NodeId),
    /// A pin of a symbol, by its place in the library symbol.
    Pin(u32, NodeId, u32),
    Net(String),
}

/// A pin of a symbol or of a sheet's box.
#[derive(Clone)]
struct PinAt {
    sheet: usize,
    item: Item,
    at: Pt,
    /// The way out of the symbol, one step long.
    out: Pt,
    owner: String,
    number: String,
    name: String,
    kind: &'static str,
}

/// All nets, and which one an item is on.
struct Joined {
    nets: ecad_schematic::Nets,
    of: HashMap<(usize, Item), usize>,
}

pub struct SheetWorld<'e, 'd> {
    edit: &'e mut EditAll<'d>,
    /// The paths of sheets. New things go on the one with the number `here`.
    paths: Vec<String>,
    here: u32,
    selected: Vec<NodeId>,
    keys: Vec<Key>,
    ids: HashMap<Key, u64>,
    /// `None` when something has changed since.
    joined: Option<Joined>,
    /// Pages with new wires.
    untidy: BTreeSet<usize>,
    /// Symbols whose texts are to be placed beside them, by page.
    added: BTreeMap<usize, Vec<NodeId>>,
    turned: BTreeMap<usize, Vec<NodeId>>,
    libraries: Option<Libraries>,
    known: HashMap<String, ecad_library::SymbolLibrary>,
    pub changed: bool,
}

fn gone<T>() -> Result<T, Refusal> {
    refuse("this is not on the sheet any more", "do not use what was deleted")
}

/// A change that the schematic did not take.
fn failed(e: EditError) -> Refusal {
    (e.to_string(), "change something else about it".to_owned())
}

impl<'e, 'd> SheetWorld<'e, 'd> {
    pub fn new(edit: &'e mut EditAll<'d>, sheet: usize, selected: &[NodeId]) -> Self {
        let paths: Vec<String> = edit.design().sheets.iter().map(|s| s.path.clone()).collect();
        SheetWorld {
            edit,
            here: sheet.min(paths.len().saturating_sub(1)) as u32,
            paths,
            selected: selected.to_vec(),
            keys: Vec::new(),
            ids: HashMap::new(),
            joined: None,
            untidy: BTreeSet::new(),
            added: BTreeMap::new(),
            turned: BTreeMap::new(),
            libraries: None,
            known: HashMap::new(),
            changed: false,
        }
    }

    /// Makes everything neat that the script left. Call it at the end.
    pub fn finish(&mut self) -> Result<(), EditError> {
        self.join_wires()?;
        for (all, new) in [(std::mem::take(&mut self.added), true), (std::mem::take(&mut self.turned), false)] {
            for (page, mut nodes) in all {
                nodes.retain(|&n| kind_of(&self.edit.design().pages[page].1, n).is_some());
                if new {
                    ecad_scene::place_fields(self.edit, page, &nodes, true)?;
                } else {
                    ecad_scene::keep_fields_beside(self.edit, page, &nodes)?;
                }
            }
        }
        Ok(())
    }

    /// Gives wires their junctions, and takes those away that are not needed.
    fn join_wires(&mut self) -> Result<(), EditError> {
        for page in std::mem::take(&mut self.untidy) {
            self.edit.page(page).tidy()?;
            self.joined = None;
        }
        Ok(())
    }

    /// The schematic as it is now.
    fn design(&mut self) -> &Design {
        self.edit.refresh()
    }

    fn change(&mut self, page: usize) -> Edit<'_> {
        self.changed = true;
        self.joined = None;
        self.edit.page(page)
    }

    fn joined(&mut self) -> Result<&Joined, Refusal> {
        self.join_wires().map_err(failed)?;
        let design = self.edit.refresh();
        Ok(self.joined.get_or_insert_with(|| {
            let nets = ecad_schematic::Nets::new(design);
            let mut of = HashMap::new();
            for (i, n) in nets.all.iter().enumerate() {
                of.extend(n.items.iter().map(|&item| (item, i)));
            }
            Joined { nets, of }
        }))
    }

    // ---- things ----------------------------------------------------------------------------

    fn thing(&mut self, kind: u8, key: Key) -> Datum {
        let next = self.keys.len() as u64;
        let id = *self.ids.entry(key.clone()).or_insert(next);
        if id == next {
            self.keys.push(key);
        }
        Datum::Thing(Thing { kind, id })
    }

    /// An item on a sheet, by the sheet's place in the design.
    fn item(&mut self, kind: u8, sheet: usize, node: NodeId) -> Datum {
        let path = self.path_of(sheet);
        self.thing(kind, Key::Item(path, node))
    }

    fn items(&mut self, kind: u8, all: Vec<(usize, NodeId)>) -> Datum {
        list(all.into_iter().map(|(s, n)| self.item(kind, s, n)))
    }

    fn pin_thing(&mut self, p: &PinAt) -> Datum {
        let path = self.path_of(p.sheet);
        let design = self.edit.design();
        let page = design.page(p.sheet);
        let key = match p.item {
            Item::Pin { part, pin } => Key::Pin(path, design.symbol(&design.parts[part as usize]).node, pin),
            Item::SheetPin { sheet, pin } => {
                Key::Item(path, page.sheets[sheet as usize].pins[pin as usize].node)
            }
            _ => unreachable!("not a pin"),
        };
        self.thing(PIN, key)
    }

    fn pin_things(&mut self, all: Vec<PinAt>) -> Datum {
        list(all.iter().map(|p| self.pin_thing(p)))
    }

    fn sheet_thing(&mut self, sheet: usize) -> Datum {
        let path = self.path_of(sheet);
        self.thing(SHEET, Key::Sheet(path))
    }

    fn path_of(&mut self, sheet: usize) -> u32 {
        let path = &self.edit.design().sheets[sheet].path;
        let known = self.paths.iter().position(|p| p == path);
        known.unwrap_or_else(|| {
            self.paths.push(path.clone());
            self.paths.len() - 1
        }) as u32
    }

    /// The place of a sheet in the design as it is now.
    fn sheet_at(&mut self, path: u32) -> Result<usize, Refusal> {
        let path = &self.paths[path as usize];
        self.edit.refresh().sheets.iter().position(|s| s.path == *path).map_or_else(gone, Ok)
    }

    fn here(&mut self) -> Result<usize, Refusal> {
        self.sheet_at(self.here)
    }

    /// The sheet and the node of an item.
    fn place_of(&mut self, t: Thing) -> Result<(usize, NodeId), Refusal> {
        match self.keys[t.id as usize].clone() {
            Key::Item(path, node) => Ok((self.sheet_at(path)?, node)),
            _ => gone(),
        }
    }

    /// The place of a part in the design.
    fn part_at(&mut self, t: Thing) -> Result<usize, Refusal> {
        let (sheet, node) = self.place_of(t)?;
        self.part_of(sheet, node)
    }

    fn part_of(&self, sheet: usize, node: NodeId) -> Result<usize, Refusal> {
        let design = self.edit.design();
        let mut mine = design.sheets[sheet].parts.clone();
        mine.find(|&i| design.symbol(&design.parts[i]).node == node).map_or_else(gone, Ok)
    }

    fn grid(&self, sheet: usize) -> Grid {
        Grid::of(self.edit.design().page(sheet))
    }

    // ---- places ----------------------------------------------------------------------------

    /// The point that `x` and `y` give together, on this sheet. What is left out stays as it is
    /// `now`.
    fn point(&mut self, c: &mut Call, sheet: usize, now: Option<Pt>) -> Result<Option<Pt>, Refusal> {
        let grid = self.grid(sheet);
        let y = c.num("y");
        let x = match c.take("x") {
            Some(d @ (Datum::Thing(_) | Datum::List(_))) if y.is_none() => {
                return self.spot(&d, sheet).map(|s| Some(s.0));
            }
            Some(Datum::Num(x)) => Some(x),
            None => None,
            _ => return refuse("a point and also y", "write x,y or [x,y]"),
        };
        let now = now.map(|p| grid.to_script(p));
        match (x.or(now.map(|n| n[0])), y.or(now.map(|n| n[1]))) {
            _ if x.is_none() && y.is_none() => Ok(None),
            (Some(x), Some(y)) => grid.to_file([x, y]).map(Some),
            _ => refuse("a point needs x and y", c.usage()),
        }
    }

    /// Where a point, a pin or a label is, and for a pin the way out of its part.
    fn spot(&mut self, d: &Datum, sheet: usize) -> Result<(Pt, Option<Pt>), Refusal> {
        let (other, at, out) = match d {
            Datum::List(l) => {
                let Some(p) = pair(l) else {
                    return refuse("this is not a point", "write [x,y] with two numbers");
                };
                return Ok((self.grid(sheet).to_file(p)?, None));
            }
            Datum::Thing(t) if t.kind == PIN => {
                let p = self.pin(*t)?;
                (p.sheet, p.at, Some(p.out))
            }
            Datum::Thing(t) if t.kind == LABEL => {
                let (other, node) = self.place_of(*t)?;
                let page = self.edit.design().page(other);
                let Some(l) = page.labels.iter().find(|l| l.node == node) else { return gone() };
                (other, l.at, None)
            }
            _ => return refuse("this is not one point", "give [x,y], a pin or a label"),
        };
        if other != sheet {
            let name = shown_sheet(self.edit.design(), other);
            return refuse(
                format!("this is on another sheet, {name}"),
                format!("start with on(\"{name}\"), and join sheets by a label with kind=\"global\""),
            );
        }
        Ok((at, out))
    }

    // ---- words -----------------------------------------------------------------------------

    fn all(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        match c.word() {
            "selected" => {
                let sheet = self.here()?;
                let nodes = self.selected.clone();
                let page = self.edit.design().page(sheet);
                let kind = |n: &NodeId| {
                    let kind = kind_of(page, *n)?;
                    Some((kind, *n))
                };
                let all: Vec<(u8, NodeId)> = nodes.iter().filter_map(kind).collect();
                Ok(list(all.into_iter().map(|(k, n)| self.item(k, sheet, n))))
            }
            "sheets" => {
                let count = self.design().sheets.len();
                Ok(list((0..count).map(|s| self.sheet_thing(s))))
            }
            "sheet" | "on" => {
                let sheet = match c.take("name").or_else(|| c.take("sheet")) {
                    Some(d) => self.sheet_named(d)?,
                    None => self.here()?,
                };
                if c.word() == "on" {
                    self.here = self.path_of(sheet);
                }
                Ok(self.sheet_thing(sheet))
            }
            "delete" => {
                let mut things = Vec::new();
                std::mem::take(&mut c.rest).into_iter().for_each(|d| flatten(d, &mut things));
                let mut all = Vec::new();
                for d in things {
                    match d {
                        Datum::Thing(t) if matches!(t.kind, PART | WIRE | LABEL | NOTE) => {
                            all.push(self.place_of(t)?);
                        }
                        _ => return refuse("this cannot be deleted", "give parts, wires, labels or texts"),
                    }
                }
                self.remove(all)
            }
            "part" | "parts" | "add" | "symbols" | "power" | "overlaps" => self.part_words(c),
            "net" | "nets" | "wires" | "unconnected" => self.net_words(c),
            _ => self.draw_words(c),
        }
    }

    fn remove(&mut self, all: Vec<(usize, NodeId)>) -> Result<Datum, Refusal> {
        let mut pages: HashMap<usize, Vec<NodeId>> = HashMap::new();
        for (sheet, node) in all {
            let page = self.design().sheets[sheet].page;
            if kind_of(&self.edit.design().pages[page].1, node).is_none() {
                return gone();
            }
            let nodes = pages.entry(page).or_default();
            if !nodes.contains(&node) {
                nodes.push(node);
            }
        }
        for (page, nodes) in pages {
            self.change(page).delete(&nodes).map_err(failed)?;
            self.untidy.insert(page);
        }
        Ok(Datum::None)
    }

    fn sheet_named(&mut self, d: Datum) -> Result<usize, Refusal> {
        let name = match d {
            Datum::Thing(t) => {
                let Key::Sheet(path) = self.keys[t.id as usize] else { return gone() };
                return self.sheet_at(path);
            }
            Datum::Num(n) => short(n),
            Datum::Text(t) => t.to_string(),
            _ => String::new(),
        };
        named_sheet(self.design(), &name)
    }

    fn of_sheet(&mut self, t: Thing, c: &Call) -> Result<Datum, Refusal> {
        let Key::Sheet(path) = self.keys[t.id as usize] else { return gone() };
        let s = self.sheet_at(path)?;
        let grid = self.grid(s);
        let design = self.edit.design();
        Ok(match c.word() {
            "number" => text(&design.sheets[s].number),
            "size" => {
                let size = design.page(s).paper.size;
                let steps = |mm: f64| (mm * ecad_geom::MM as f64 / STEP as f64).floor();
                numbers([size.x, size.y].map(steps))
            }
            "box" => {
                let boxes = design.sheets[s].parts.clone().map(|p| part::extent(design, p, true));
                let page = design.page(s);
                let ends = page.lines.iter().flat_map(|l| [l.from, l.to]);
                let ends = ends.chain(page.labels.iter().map(|l| l.at));
                let all = boxes.fold(Rect::of(ends), Rect::union);
                let sheets = page.sheets.iter().map(|b| Rect::of([b.at, b.at + b.size]));
                let all = sheets.fold(all, Rect::union);
                if all.is_empty() { numbers([0.0; 4]) } else { numbers(grid.box_of(&all)) }
            }
            "sheets" => {
                let below = |i: &usize| design.sheets[*i].parent.is_some_and(|(p, _)| p == s);
                let all: Vec<usize> = (0..design.sheets.len()).filter(below).collect();
                list(all.into_iter().map(|s| self.sheet_thing(s)))
            }
            "pins" => {
                let all = self.sheet_pins(s);
                self.pin_things(all)
            }
            "parts" => {
                let all = design.sheets[s].parts.clone();
                let all = all.filter(|&p| !design.parts[p].reference.starts_with('#')).collect();
                self.part_things(all)
            }
            _ => text(shown_sheet(design, s)),
        })
    }

    fn show_sheet(&mut self, s: usize, full: bool) -> Result<String, Refusal> {
        let name = shown_sheet(self.edit.design(), s);
        if !full {
            return Ok(name);
        }
        let open = self.open_pins(Some(s))?.len();
        let design = self.edit.design();
        let (sheet, page) = (&design.sheets[s], design.page(s));
        let size = [page.paper.size.x, page.paper.size.y]
            .map(|mm| short((mm * ecad_geom::MM as f64 / STEP as f64).floor()));
        let parts = &design.parts[sheet.parts.clone()];
        let count = parts.iter().filter(|p| !p.reference.starts_with('#')).count();
        Ok(format!(
            "{name} page {}, {} x {} steps, {}, {}, {}, {}",
            sheet.number,
            size[0],
            size[1],
            many(count, "part"),
            many(page.lines.len(), "wire"),
            many(page.labels.len(), "label"),
            many(open, "unconnected pin"),
        ))
    }

    /// Moves something by a distance in the file's coordinates.
    fn slide(&mut self, t: Thing, by: Pt) -> Result<Datum, Refusal> {
        let (sheet, node) = self.place_of(t)?;
        let page = self.edit.design().sheets[sheet].page;
        if t.kind == PART {
            let i = self.part_of(sheet, node)?;
            self.go(i, Go { by, quarters: 0, mirror: false })?;
        } else if by != pt(0, 0) {
            self.change(page).translate(&[node], by).map_err(failed)?;
            self.untidy.insert(page);
        }
        Ok(Datum::Thing(t))
    }
}

/// The name of a sheet as people read it, `/Power/Charger`.
fn shown_sheet(design: &Design, sheet: usize) -> String {
    let name = unescape(&design.sheets[sheet].name);
    if name == "/" { name } else { name.trim_end_matches('/').to_owned() }
}

/// Where a place in a script is in the file.
pub fn place(design: &Design, sheet: usize, at: [f64; 2]) -> Result<Pt, Refusal> {
    Grid::of(design.page(sheet)).to_file(at)
}

/// The place in [`Design::sheets`] of a sheet, by its path, its own name or its page number.
pub fn named_sheet(design: &Design, name: &str) -> Result<usize, Refusal> {
    let full = |s: usize| shown_sheet(design, s);
    let plain = |s: usize| full(s).trim_matches('/').to_lowercase();
    let wanted = name.trim_matches('/').to_lowercase();
    let all = || 0..design.sheets.len();
    let found = all().find(|&s| full(s) == name || plain(s) == wanted);
    let found = found.or_else(|| {
        all().find(|&s| {
            design.sheets[s].own_name.to_lowercase() == wanted || design.sheets[s].number == name
        })
    });
    let names: Vec<String> = all().take(40).map(full).collect();
    found.map_or_else(
        || refuse(format!("there is no sheet {name}"), format!("there are {}", names.join(" "))),
        Ok,
    )
}

fn kind_of(page: &Page, node: NodeId) -> Option<u8> {
    if page.symbols.iter().any(|s| s.node == node) {
        Some(PART)
    } else if page.lines.iter().any(|l| l.node == node) {
        Some(WIRE)
    } else if page.labels.iter().any(|l| l.node == node) {
        Some(LABEL)
    } else {
        page.drawings.iter().any(|d| d.node == node && draw::note(d).is_some()).then_some(NOTE)
    }
}

/// `1 pin`, `2 pins`
fn many(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

fn label_kind(k: LabelKind) -> &'static str {
    match k {
        LabelKind::Local => "local",
        LabelKind::Hierarchical => "hier",
        LabelKind::Global => "global",
    }
}

impl World for SheetWorld<'_, '_> {
    fn words(&self) -> &'static Words {
        &WORDS
    }

    fn call(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        let Some(Datum::Thing(t)) = c.on else { return self.all(c) };
        match (t.kind, c.word()) {
            (SHEET, _) => return self.of_sheet(t, &c),
            (NET, _) => return self.of_net(t, &c),
            (PIN, "name") => return Ok(text(&part::plain(&self.pin(t)?.name))),
            (_, "name") => return Ok(text(self.show(t, false))),
            (_, "delete") => {
                let place = self.place_of(t)?;
                return self.remove(vec![place]);
            }
            (_, "move") => {
                let by = match (c.take("dx"), c.num("dy")) {
                    (Some(Datum::List(l)), None) => pair(&l),
                    (Some(Datum::Num(x)), y) => Some([x, y.unwrap_or(0.0)]),
                    (None, Some(y)) => Some([0.0, y]),
                    _ => None,
                };
                let Some(by) = by else {
                    return refuse("this is not a distance", "write .move(dx,dy) or .move([dx,dy])");
                };
                let by = Grid { origin: pt(0, 0) }.to_file(by)?;
                return self.slide(t, by);
            }
            _ => {}
        }
        match t.kind {
            PART => self.of_part(t, c),
            PIN => self.of_pin(t, c),
            WIRE => self.of_wire(t, &c),
            LABEL => self.of_label(t, c),
            _ => self.of_note(t, c),
        }
    }

    fn show(&mut self, t: Thing, full: bool) -> String {
        let shown = match t.kind {
            SHEET => match self.keys[t.id as usize] {
                Key::Sheet(path) => self.sheet_at(path).and_then(|s| self.show_sheet(s, full)),
                _ => gone(),
            },
            PART => self.show_part(t, full),
            PIN => self.show_pin(t, full),
            NET => self.show_net(t, full),
            WIRE => self.show_wire(t, full),
            LABEL => self.show_label(t, full),
            _ => self.show_note(t, full),
        };
        shown.unwrap_or_else(|_| "deleted".to_owned())
    }
}

/// The folder of the project.
fn folder(design: &Design) -> &Path {
    design.pages.first().and_then(|(p, _)| p.parent()).unwrap_or(Path::new(""))
}
