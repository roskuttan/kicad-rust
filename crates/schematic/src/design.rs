use ecad_sexpr::markup::escape_net_name;
use crate::model::*;
use crate::netlist::natural_order;
use crate::Project;
use crate::read::ReadError;
use ecad_geom::Pt;
use ecad_project::{Frame, has_variable};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

/// All pages of a project, and the places in the hierarchy where they are used.
#[derive(Debug, Clone)]
pub struct Design {
    pub project: Project,
    pub frame: Frame,
    pub pages: Vec<(PathBuf, Page)>,
    /// In the order of the page numbers. A page that is used twice is here twice.
    pub sheets: Vec<Sheet>,
    pub parts: Vec<Part>,
    pub warnings: Vec<String>,
    /// The file is one of KiCad 5 or older. All pages have the paths that they should be saved
    /// at, and none is there yet.
    pub is_converted: bool,
    /// The chosen variant, or nothing.
    pub(crate) variant: String,
    tops: Vec<Top>,
    /// Pages that are not read from their files. Only while loading.
    known: Vec<(PathBuf, Page)>,
    /// Which pages each change was made on, for undo and redo.
    pub(crate) undo: Vec<Vec<usize>>,
    pub(crate) redo: Vec<Vec<usize>>,
    /// Pages that were added, with how long `undo` was with that change.
    pub(crate) made: Vec<(usize, usize)>,
}

/// A page that is on no other page.
#[derive(Debug, Clone)]
struct Top {
    page: usize,
    name: String,
    uuid: String,
    /// Whether there are others.
    several: bool,
}

/// One use of a page.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub page: usize,
    /// The sheet this one is on, and which of the sheet symbols there it is.
    pub parent: Option<(usize, usize)>,
    /// The identifiers from the top page down to here: `/uuid/uuid`.
    pub path: String,
    /// The names from the top page down to here, `/Power/Charger/`, which starts net names.
    pub name: String,
    pub own_name: String,
    pub number: String,
    pub depth: usize,
    /// The parts on this sheet, as a range in `Design::parts`.
    pub parts: std::ops::Range<usize>,
    /// The box that stands for it, if the chosen variant changes it.
    pub(crate) own: Option<Box<SheetSymbol>>,
}

/// A symbol on a sheet, with what depends on the sheet.
#[derive(Debug, Clone)]
pub struct Part {
    pub sheet: usize,
    pub symbol: usize,
    pub reference: String,
    pub unit: u32,
    /// The value with its text variables replaced.
    pub value: String,
    /// The symbol and the value without a variant, if the chosen one changes the part.
    pub(crate) own: Option<Box<Symbol>>,
    pub(crate) plain_value: Option<String>,
}

/// A pin of a part, where it is on the page.
#[derive(Debug, Clone, Copy)]
pub struct PlacedPin<'a> {
    pub pin: &'a LibPin,
    /// Index into the pins of the library symbol.
    pub index: usize,
    pub at: Pt,
    /// The name and the kind, which an alternate function changes.
    pub name: &'a str,
    pub kind: PinKind,
    pub shape: PinShape,
}

#[derive(Debug)]
pub enum LoadError {
    Io(PathBuf, std::io::Error),
    Read(PathBuf, ReadError),
    /// A schematic of KiCad 5 or older.
    Old(ecad_legacy::Failure),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io(p, e) => write!(f, "{}: {e}", p.display()),
            LoadError::Read(p, e) => write!(f, "{}: {e}", p.display()),
            LoadError::Old(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LoadError {}

fn load(path: &Path) -> Result<Page, LoadError> {
    let bytes = std::fs::read(path).map_err(|e| LoadError::Io(path.to_owned(), e))?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Page::parse(text).map_err(|e| LoadError::Read(path.to_owned(), e))
}

/// By its name, whether a file is a schematic of KiCad 5 or older.
pub fn is_old(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sch"))
}

const NO_UUID: &str = "00000000-0000-0000-0000-000000000000";

impl Design {
    fn empty(project: Project) -> Design {
        Design {
            project,
            frame: Frame::empty(),
            pages: Vec::new(),
            sheets: Vec::new(),
            parts: Vec::new(),
            warnings: Vec::new(),
            is_converted: false,
            variant: String::new(),
            tops: Vec::new(),
            known: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            made: Vec::new(),
        }
    }

    /// A schematic whose only top page is this one. Nothing is read from or written to `path`,
    /// except for the project that may be next to it.
    pub fn new(path: &Path, page: Page) -> Design {
        let mut d = Design::empty(Project::beside(path));
        d.pages.push((path.to_owned(), page));
        d.tops.push(Top { page: 0, name: "Root".to_owned(), uuid: String::new(), several: false });
        d.arrange();
        let folder = path.parent().unwrap_or(Path::new(""));
        d.frame = Frame::load(&d.project.page_frame, folder, &d.project, &[&d.pages[0].1.doc]);
        d
    }

    /// Reads the schematic at `path`, its project, and every page below it. It may be a `.sch`
    /// file of KiCad 5 or older, see [`Design::is_converted`].
    pub fn load(path: &Path) -> Result<Design, LoadError> {
        if is_old(path) {
            let mut known = Vec::new();
            for (path, text) in ecad_legacy::schematic(path).map_err(LoadError::Old)? {
                let page = Page::parse(text).map_err(|e| LoadError::Read(path.clone(), e))?;
                known.push((path, page));
            }
            // The first is the root.
            let root = known[0].0.clone();
            let mut design = Design::load_with(&root, known)?;
            design.is_converted = true;
            return Ok(design);
        }
        Design::load_with(path, Vec::new())
    }

    /// The same, but with these pages in place of what is in their files.
    pub fn load_with(path: &Path, known: Vec<(PathBuf, Page)>) -> Result<Design, LoadError> {
        Design::assemble(Project::beside(path), path, known)
    }

    /// The same, but for files that may not be there yet, not even that of the project.
    pub fn assemble(
        project: Project,
        path: &Path,
        known: Vec<(PathBuf, Page)>,
    ) -> Result<Design, LoadError> {
        let mut d = Design::empty(project);
        d.known = known;
        let folder = path.parent().unwrap_or(Path::new("")).to_owned();
        let file = path.file_name().unwrap_or_default();
        // The other top pages only belong to it if the project knows this page at all.
        let tops = d.project.top_sheets.clone();
        let named = tops.iter().find(|t| Path::new(&t.file).file_name() == Some(file)).cloned();
        if tops.len() > 1 && named.is_some() {
            for top in tops {
                let path = folder.join(&top.file);
                if path.exists() || d.known.iter().any(|(known, _)| *known == path) {
                    d.add_top(&path, &top.name, &top.uuid, true)?;
                }
            }
        } else {
            let name = named.map_or(String::new(), |t| t.name);
            d.add_top(path, if name.is_empty() { "Root" } else { &name }, "", false)?;
        }
        d.arrange();
        let docs: Vec<_> = d.tops.iter().map(|t| &d.pages[t.page].1.doc).collect();
        d.frame = Frame::load(&d.project.page_frame, &folder, &d.project, &docs);
        d.known.clear();
        Ok(d)
    }

    /// Works out the sheets and parts from the pages.
    pub(crate) fn arrange(&mut self) {
        self.sheets.clear();
        self.warnings.clear();
        for i in 0..self.tops.len() {
            let Top { page, name, uuid, several } = self.tops[i].clone();
            let own = &self.pages[page].1.uuid;
            let uuid = if uuid.is_empty() || uuid == NO_UUID { own.clone() } else { uuid };
            let start = if several { format!("/{}/", escape_net_name(&name)) } else { "/".to_owned() };
            self.add_sheet(Sheet {
                page,
                parent: None,
                path: format!("/{uuid}"),
                name: start,
                own_name: name,
                number: String::new(),
                depth: 1,
                parts: 0..0,
                own: None,
            });
        }
        self.sort_sheets();
        if !self.variant.is_empty() {
            self.vary_sheets();
        }
        self.place_parts();
    }

    pub fn page(&self, sheet: usize) -> &Page {
        &self.pages[self.sheets[sheet].page].1
    }

    /// The version of the top page's file.
    pub fn version(&self) -> u32 {
        self.tops.first().map_or(0, |t| self.pages[t.page].1.version)
    }

    /// The symbol of a part, as it is in the chosen variant.
    pub fn symbol<'a>(&'a self, part: &'a Part) -> &'a Symbol {
        part.own.as_deref().unwrap_or(&self.page(part.sheet).symbols[part.symbol])
    }

    /// The sheet behind the sheet symbol with this index.
    pub fn below(&self, sheet: usize, symbol: usize) -> Option<usize> {
        self.sheets.iter().position(|s| s.parent == Some((sheet, symbol)))
    }

    /// The pins of the unit that this part is, in the order of the library.
    pub fn pins<'a>(&'a self, part: &'a Part) -> impl Iterator<Item = PlacedPin<'a>> {
        let page = self.page(part.sheet);
        let symbol = self.symbol(part);
        let (unit, body) = (part.unit, symbol.body);
        let pins = page.lib(symbol).map_or(&[][..], |l| &l.pins);
        let on_part = move |p: &LibPin| {
            (p.unit == 0 || unit == 0 || p.unit == unit) && (p.body == 0 || p.body == body)
        };
        let all = pins.iter().enumerate().filter(move |(_, p)| on_part(p));
        all.map(move |(index, pin)| symbol.place(index, pin))
    }

    /// The pin at `index` in the library symbol.
    pub fn pin<'a>(&'a self, part: &'a Part, index: usize) -> Option<PlacedPin<'a>> {
        let page = self.page(part.sheet);
        let symbol = self.symbol(part);
        Some(symbol.place(index, page.lib(symbol)?.pins.get(index)?))
    }

    /// The pad or stack of pads that a pin goes to, which its symbol may map to other numbers.
    pub fn pad(&self, part: &Part, number: &str) -> String {
        let page = self.page(part.sheet);
        let symbol = self.symbol(part);
        let choice = &symbol.pin_map;
        let of_pin = |entries: &[(String, String)]| {
            entries.iter().find(|(pin, _)| pin == number).map(|(_, pad)| pad.clone())
        };
        let Some(lib) = page.lib(symbol).filter(|_| !choice.none) else {
            return number.to_owned();
        };
        let named = |name: &str| lib.pin_maps.iter().find(|m| m.name == name);
        let fitting = || {
            let (_, map) = lib.footprints.first().and_then(|_| {
                let footprint = self.symbol_value(symbol, symbol.field("Footprint")?, part.sheet);
                lib.footprints.iter().find(|(name, _)| *name == footprint)
            })?;
            named(map)
        };
        of_pin(&choice.entries)
            .or_else(|| {
                let map = choice.map.as_deref().and_then(named).or_else(fitting)?;
                of_pin(&map.entries)
            })
            .unwrap_or_else(|| number.to_owned())
    }

    /// The reference with the unit behind it, if the part is one of several units.
    pub fn reference_with_unit(&self, part: &Part) -> String {
        let page = self.page(part.sheet);
        let Some(lib) = page.lib(self.symbol(part)).filter(|l| l.units > 1) else {
            return part.reference.clone();
        };
        let own = lib.unit_names.iter().find(|(u, _)| *u == part.unit).map(|(_, n)| n.clone());
        let unit = own.unwrap_or_else(|| self.project.unit_name(part.unit));
        let separator = self.project.unit_separator.map_or(String::new(), String::from);
        format!("{}{separator}{unit}", part.reference)
    }

    fn add_top(&mut self, path: &Path, name: &str, uuid: &str, several: bool) -> Result<(), LoadError> {
        let page = self.open(path)?;
        self.tops.push(Top { page, name: name.to_owned(), uuid: uuid.to_owned(), several });
        Ok(())
    }

    fn open(&mut self, path: &Path) -> Result<usize, LoadError> {
        let path = path.canonicalize().unwrap_or(path.to_owned());
        if let Some(i) = self.pages.iter().position(|(p, _)| *p == path) {
            return Ok(i);
        }
        let page = match self.known.iter().position(|(p, _)| *p == path) {
            Some(i) => self.known.swap_remove(i).1,
            None => load(&path)?,
        };
        self.pages.push((path, page));
        Ok(self.pages.len() - 1)
    }

    fn add_sheet(&mut self, sheet: Sheet) {
        let page = sheet.page;
        let index = self.sheets.len();
        self.sheets.push(sheet);
        let folder = self.pages[page].0.parent().unwrap_or(Path::new("")).to_owned();
        // Where numbers are missing, this order counts.
        let symbols = &self.pages[page].1.sheets;
        let mut order: Vec<usize> = (0..symbols.len()).collect();
        order.sort_by_key(|&i| (symbols[i].at.x, symbols[i].at.y, &symbols[i].uuid));
        for i in order {
            let symbol = &self.pages[page].1.sheets[i];
            let (file, uuid, name) = (symbol.file.clone(), symbol.uuid.clone(), symbol.name.clone());
            // Windows paths appear in shared projects.
            let child = match self.open(&folder.join(file.replace('\\', "/"))) {
                Ok(child) => child,
                Err(e) => {
                    self.warnings.push(e.to_string());
                    continue;
                }
            };
            if self.is_above(child, index) {
                self.warnings.push(format!("{file} contains itself"));
                continue;
            }
            let above = &self.sheets[index];
            let own_name = self.shown(&name, index, &[]);
            let sheet = Sheet {
                page: child,
                parent: Some((index, i)),
                path: format!("{}/{uuid}", above.path),
                name: format!("{}{}/", above.name, escape_net_name(&own_name)),
                own_name,
                number: String::new(),
                depth: above.depth + 1,
                parts: 0..0,
                own: None,
            };
            self.add_sheet(sheet);
        }
    }

    /// Whether `page` is the page of `sheet` or of a sheet above it.
    fn is_above(&self, page: usize, sheet: usize) -> bool {
        let mut at = Some(sheet);
        while let Some(i) = at {
            if self.sheets[i].page == page {
                return true;
            }
            at = self.sheets[i].parent.map(|(p, _)| p);
        }
        false
    }

    /// Whether the page of this sheet is also used by others.
    pub(crate) fn is_shared(&self, sheet: usize) -> bool {
        let page = self.sheets[sheet].page;
        self.sheets.iter().filter(|s| s.page == page).count() > 1
    }

    fn sort_sheets(&mut self) {
        let old_numbers = self.pages[self.sheets[0].page].1.page_numbers.clone();
        let mut own_numbers = Vec::new();
        for i in 0..self.sheets.len() {
            let s = &self.sheets[i];
            // Newer files keep the number in the sheet symbol, by the path of the page it is on.
            let below_root = s.path[1..].find('/').map_or("/", |at| &s.path[at + 1..]);
            let of = |all: &[(String, String)], path: &str| {
                all.iter().find(|(p, _)| p == path).map(|(_, n)| n.clone())
            };
            let own = s.parent.and_then(|(parent, symbol)| {
                of(&self.page(parent).sheets[symbol].page_numbers, &self.sheets[parent].path)
            });
            own_numbers.push(own.clone().unwrap_or_default());
            let number = own.or_else(|| of(&old_numbers, below_root)).unwrap_or_default();
            self.sheets[i].number = number;
        }
        let mut order: Vec<usize> = (0..self.sheets.len()).collect();
        order.sort_by(|&a, &b| page_order(&own_numbers[a], &own_numbers[b]));
        self.repair_numbers(&order);
        order.sort();
        order.sort_by(|&a, &b| {
            page_order(&self.sheets[a].number, &self.sheets[b].number).then(a.cmp(&b))
        });
        let mut new_index = vec![0; order.len()];
        order.iter().enumerate().for_each(|(new, &old)| new_index[old] = new);
        self.sheets = order.iter().map(|&old| self.sheets[old].clone()).collect();
        for s in &mut self.sheets {
            s.parent = s.parent.map(|(p, symbol)| (new_index[p], symbol));
        }
    }

    /// Sheets without a number, or with that of an earlier sheet, get the lowest free one.
    fn repair_numbers(&mut self, order: &[usize]) {
        let mut taken: HashSet<String> = self.sheets.iter().map(|s| s.number.clone()).collect();
        let mut seen = HashSet::new();
        let mut next = 1;
        for &i in order {
            let s = &mut self.sheets[i];
            if !s.number.is_empty() && seen.insert(s.number.clone()) {
                continue;
            }
            while !taken.insert(next.to_string()) {
                next += 1;
            }
            s.number = next.to_string();
            seen.insert(s.number.clone());
        }
    }

    /// The page that has the references of all parts, as files before KiCad 7 do.
    pub(crate) fn page_with_references(&self) -> Option<usize> {
        let top = self.sheets.iter().find(|s| s.parent.is_none()).map_or(0, |s| s.page);
        (self.pages[top].1.version < 20221002).then_some(top)
    }

    fn place_parts(&mut self) {
        // Values must not look at parts that may be gone.
        self.parts.clear();
        let top = self.sheets.iter().find(|s| s.parent.is_none()).map_or(0, |s| s.page);
        let root = &self.pages[top].1;
        let old: HashMap<&str, &SymbolInstance> = if self.page_with_references().is_some() {
            root.symbol_instances.iter().map(|i| (i.path.as_str(), i)).collect()
        } else {
            HashMap::new()
        };
        let mut parts: Vec<Part> = Vec::new();
        let mut ranges = Vec::new();
        // Values that may name another part, which has to be there first.
        let mut late = Vec::new();
        for i in 0..self.sheets.len() {
            let first = parts.len();
            let path = &self.sheets[i].path;
            let below_root = path[1..].find('/').map_or("", |at| &path[at + 1..]);
            for (k, s) in self.page(i).symbols.iter().enumerate() {
                let old = old.get(format!("{below_root}/{}", s.uuid).as_str());
                let new = s.instances.iter().find(|i| i.path == *path);
                // Without data for this very sheet, that of another one is the best there is.
                let other = || {
                    let is_old = self.page(i).version <= 20200310 && !self.is_shared(i);
                    let own = s.instances.iter().find(|i| i.project == self.project.name);
                    own.or(s.instances.first()).filter(|_| !is_old)
                };
                let instance = old.copied().or(new).or_else(other);
                let mut reference = instance.map_or("", |i| i.reference.as_str());
                if reference.is_empty() {
                    reference = s.field("Reference").unwrap_or("");
                }
                let given = instance.map_or("", |i| i.value.as_str());
                let lib = self.page(i).lib(s);
                // Before KiCad 8 it was the hidden pin that named the net of a power symbol.
                let pin = lib.filter(|l| l.power == Power::Global && root.version < 20230221);
                let pin = pin.and_then(|l| l.pins.first());
                let pin = pin.filter(|p| p.hidden && p.kind == PinKind::PowerIn);
                let value = |s: &Symbol| {
                    let value = match pin {
                        Some(pin) => &pin.name,
                        None if given.is_empty() => s.field("Value").unwrap_or(""),
                        None => given,
                    };
                    value.to_owned()
                };
                let differs = new.filter(|_| !self.variant.is_empty()).and_then(|n| {
                    n.variants.iter().find(|d| d.variant == self.variant)
                });
                let own = differs.map(|d| Box::new(self.varied(i, s, d)));
                let plain_value = own.is_some().then(|| value(s));
                let value = value(own.as_deref().unwrap_or(s));
                if [Some(&value), plain_value.as_ref()].into_iter().flatten().any(|v| has_variable(v)) {
                    late.push(parts.len());
                }
                parts.push(Part {
                    sheet: i,
                    symbol: k,
                    reference: reference.to_owned(),
                    unit: instance.map_or(s.unit, |i| i.unit),
                    value,
                    plain_value,
                    own,
                });
            }
            ranges.push(first..parts.len());
        }
        for (sheet, range) in self.sheets.iter_mut().zip(ranges) {
            sheet.parts = range;
        }
        self.parts = parts;
        for i in late {
            let part = &self.parts[i];
            let own = &self.page(part.sheet).symbols[part.symbol];
            let value = self.symbol_value(self.symbol(part), &part.value, part.sheet);
            let plain = part.plain_value.as_ref().map(|v| self.symbol_value(own, v, part.sheet));
            self.parts[i].value = value;
            self.parts[i].plain_value = plain;
        }
    }
}

/// Numbers come first, then everything else.
fn page_order(a: &str, b: &str) -> Ordering {
    match (a.parse::<i64>(), b.parse::<i64>()) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => natural_order(a, b),
    }
}

impl Design {
    /// The symbols and the footprints that the design has from libraries, named `Library:Name`,
    /// with those of its variants.
    pub fn from_libraries(&self) -> [BTreeSet<String>; 2] {
        let (mut symbols, mut footprints) = (BTreeSet::new(), BTreeSet::new());
        for part in &self.parts {
            let symbol = self.symbol(part);
            let others: Vec<_> = symbol.instances.iter().flat_map(|i| &i.variants).collect();
            symbols.insert(symbol.lib_id.clone());
            symbols.extend(others.iter().filter_map(|d| d.symbol.clone()));
            let fields = others.iter().flat_map(|d| &d.fields);
            let named = fields.filter(|(name, _)| name == "Footprint").map(|(_, value)| &**value);
            for footprint in symbol.field("Footprint").into_iter().chain(named) {
                footprints.insert(self.symbol_value(symbol, footprint, part.sheet).trim().into());
            }
        }
        [symbols, footprints].map(|mut all| {
            all.retain(|id: &String| id.contains(':'));
            all
        })
    }

    /// Whether neither this sheet nor one above it is left out of the board.
    pub fn is_on_board(&self, sheet: usize) -> bool {
        let mut at = sheet;
        while let Some((above, _)) = self.sheets[at].parent {
            if !self.sheet_symbol(at).is_some_and(|s| s.on_board) {
                return false;
            }
            at = above;
        }
        true
    }
}

impl Symbol {
    /// Pin `index` of its library symbol, where it is on the page.
    pub fn place<'a>(&'a self, index: usize, pin: &'a LibPin) -> PlacedPin<'a> {
        let chosen = self.alternates.iter().find(|(number, _)| *number == pin.number);
        let other = chosen.and_then(|(_, a)| pin.alternates.iter().find(|(name, ..)| name == a));
        let (name, kind, shape) = other.map_or((&pin.name, pin.kind, pin.shape), |(n, k, s)| {
            (n, *k, *s)
        });
        let at = self.turn.apply(pin.at);
        PlacedPin { pin, index, at: self.at + at, name, kind, shape }
    }
}
