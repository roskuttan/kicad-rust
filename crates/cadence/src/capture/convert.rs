//! Puts the pages of a design together. Blocks stand for folders, which can be in other files.

use super::design::{Design, Page, Scope};
use super::nets;
use super::records::Block;
use super::sheet::{Job, Names, Placements, direction, draw};
use super::shelf::Shelf;
use super::variants;
use ecad_import::schematic::{Direction, LabelKind, Page as Sheet, Schematic};
use ecad_import::{
    Compound, FrameLook, Import, Level, Library, Member, PageNames, Report, Symbols, frame, labels,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub const PROGRAM: &str = "OrCAD Capture";

/// Finds files by the paths that programs on Windows write.
pub type Finder<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// A folder of one of the designs.
pub type Place = (usize, usize);

/// A design and those in other files that it is made of.
struct Designs {
    all: Vec<Design>,
    /// What their files are called, without the ending.
    names: Vec<String>,
    /// Which one a path in a design leads to.
    links: HashMap<(usize, String), Option<usize>>,
}

/// The name of a file without its folder and ending.
fn stem(path: &str) -> &str {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |n| n.0)
}

/// What a block stands for.
enum Goal {
    Folder(Place),
    /// Something that is not there.
    Missing(String),
    Nothing,
}

impl Designs {
    fn load(name: &str, main: Design, files: Finder) -> Designs {
        let mut out =
            Designs { all: vec![main], names: vec![stem(name).to_owned()], links: HashMap::new() };
        let mut known: HashMap<String, Option<usize>> = HashMap::new();
        let mut folders = vec![String::new()];
        let mut at = 0;
        while at < out.all.len() {
            let pages = out.all[at].folders.iter().flat_map(|f| &f.pages);
            let paths: BTreeSet<String> =
                pages.flat_map(|p| &p.blocks).map(|b| b.file.trim().to_owned()).collect();
            for path in paths.into_iter().filter(|p| !p.is_empty()) {
                let same = |n: &String| n.eq_ignore_ascii_case(stem(&path));
                let own = out.names.get(at).filter(|n| same(n)).map(|_| at);
                let own = own.or_else(|| same(&out.names[0]).then_some(0));
                let found = own.or_else(|| {
                    // From the file that names it, from the first one, or wherever else a part
                    // of the path leads.
                    let mut tries = vec![format!("{}{path}", folders[at]), path.clone()];
                    let cuts = path.match_indices(['\\', '/']).map(|(i, _)| i + 1);
                    tries.extend(cuts.map(|i| path[i..].to_owned()));
                    for t in &tries {
                        if let Some(known) = known.get(&t.to_lowercase()) {
                            return *known;
                        }
                        let Some(data) = files(t) else { continue };
                        let read = || Design::read(&Compound::read(&data)?);
                        let Some(design) = read() else { continue };
                        let cut = t.rfind(['\\', '/']).map_or(0, |i| i + 1);
                        folders.push(t[..cut].to_owned());
                        out.all.push(design);
                        out.names.push(stem(t).to_owned());
                        known.insert(t.to_lowercase(), Some(out.all.len() - 1));
                        return Some(out.all.len() - 1);
                    }
                    None
                });
                out.links.insert((at, path), found);
            }
            at += 1;
        }
        out
    }

    fn goal(&self, design: usize, b: &Block) -> Goal {
        let (file, folder) = (b.file.trim(), b.folder.trim());
        let design = match file.is_empty() {
            true => Some(design),
            false => self.links.get(&(design, file.to_owned())).copied().flatten(),
        };
        let Some(d) = design else { return Goal::Missing(stem(file).to_owned()) };
        let all = &self.all[d];
        let found = all.folders.iter().position(|f| f.name.eq_ignore_ascii_case(folder));
        match found {
            Some(f) => Goal::Folder((d, f)),
            None if file.is_empty() && folder.is_empty() => Goal::Nothing,
            None if !file.is_empty() && all.top < all.folders.len() => Goal::Folder((d, all.top)),
            None => Goal::Missing(folder.to_owned()),
        }
    }

    fn pages(&self, place: Place) -> &[Page] {
        &self.all[place.0].folders[place.1].pages
    }

    /// What a folder is called. Most files have only one that is called like all others.
    fn name(&self, place: Place) -> &str {
        let design = &self.all[place.0];
        if place.0 > 0 && place.1 == design.top {
            return &self.names[place.0];
        }
        &design.folders[place.1].name
    }
}

/// What a page of the result is.
pub enum Slot {
    /// A page of a folder.
    Page(Place, usize),
    /// A page with a box for each page of a folder.
    Group(Place),
    /// In place of something that is not there.
    Missing(String),
}

/// All pages, and where the blocks on them lead.
#[derive(Default)]
struct Plan {
    slots: Vec<Slot>,
    tops: Vec<usize>,
    /// The page that stands for a folder.
    of: HashMap<Place, usize>,
    /// By page and number of the block. `None` leads back to a folder above.
    blocks: HashMap<(usize, u32), Option<usize>>,
    empty: Vec<String>,
    missing: Vec<String>,
}

impl Plan {
    fn new(designs: &Designs, top: Place) -> Plan {
        let mut out = Plan::default();
        let first = out.add_pages(designs, top);
        out.tops = first.clone().collect();
        out.below(designs, top, first, &mut vec![top]);
        out
    }

    fn add_pages(&mut self, designs: &Designs, place: Place) -> std::ops::Range<usize> {
        let first = self.slots.len();
        self.slots.extend((0..designs.pages(place).len()).map(|i| Slot::Page(place, i)));
        first..self.slots.len()
    }

    fn stand_in(&mut self, name: &str) -> usize {
        self.slots.push(Slot::Missing(name.to_owned()));
        self.slots.len() - 1
    }

    fn below(
        &mut self,
        designs: &Designs,
        place: Place,
        pages: std::ops::Range<usize>,
        above: &mut Vec<Place>,
    ) {
        for (page, index) in designs.pages(place).iter().zip(pages) {
            for b in &page.blocks {
                let goal = match designs.goal(place.0, b) {
                    Goal::Folder(to) if above.contains(&to) => None,
                    Goal::Folder(to) => Some(self.folder(designs, to, above)),
                    Goal::Missing(name) => {
                        self.missing.push(name.clone());
                        Some(self.stand_in(&name))
                    }
                    Goal::Nothing => {
                        let own = if b.reference.is_empty() { &b.name } else { &b.reference };
                        self.empty.push(own.clone());
                        Some(self.stand_in(own))
                    }
                };
                self.blocks.insert((index, b.id), goal);
            }
        }
    }

    fn folder(&mut self, designs: &Designs, place: Place, above: &mut Vec<Place>) -> usize {
        if let Some(known) = self.of.get(&place) {
            return *known;
        }
        let count = designs.pages(place).len();
        let own = self.slots.len();
        if count == 0 {
            self.empty.push(designs.name(place).to_owned());
            return self.stand_in(designs.name(place));
        }
        if count > 1 {
            self.slots.push(Slot::Group(place));
        }
        self.of.insert(place, own);
        let pages = self.add_pages(designs, place);
        above.push(place);
        self.below(designs, place, pages, above);
        above.pop();
        own
    }
}

/// How far the names of ports and off-page connectors of a folder reach.
struct Reach {
    is_top: bool,
    /// Those of ports, which connect to the pins of its blocks.
    ports: BTreeMap<String, Direction>,
    /// Those that several pages have.
    shared: BTreeSet<String>,
    /// For each page all it has.
    by_page: Vec<BTreeMap<String, Direction>>,
}

impl Reach {
    fn of(pages: &[Page], shelf: &Shelf, names: &Names, is_top: bool) -> Reach {
        let mut out =
            Reach { is_top, ports: BTreeMap::new(), shared: BTreeSet::new(), by_page: Vec::new() };
        let mut count: BTreeMap<String, usize> = BTreeMap::new();
        for page in pages {
            let mut here = BTreeMap::new();
            for (list, is_port) in [(&page.ports, true), (&page.links, false)] {
                for g in list {
                    let name = names.get(&g.name);
                    let kind = shelf.kind(g).map_or(Direction::Bidirectional, direction);
                    if is_port {
                        out.ports.entry(name.clone()).or_insert(kind);
                    }
                    here.entry(name).or_insert(kind);
                }
            }
            here.remove("");
            here.keys().for_each(|n| *count.entry(n.clone()).or_default() += 1);
            out.by_page.push(here);
        }
        out.ports.remove("");
        out.shared = count.into_iter().filter(|(_, n)| *n > 1).map(|(name, _)| name).collect();
        out
    }

    fn leads_on(&self, name: &str) -> bool {
        self.ports.contains_key(name) || self.shared.contains(name)
    }

    fn kind(&self, name: &str) -> LabelKind {
        match (self.is_top, self.leads_on(name)) {
            (true, _) => LabelKind::Global,
            (_, true) => LabelKind::Hierarchical,
            _ => LabelKind::Local,
        }
    }

    /// The boxes for the pages of the folder on a page above them.
    fn members(&self, pages: &[Page], first: usize) -> Vec<Member> {
        let member = |(i, (page, all)): (usize, (&Page, &BTreeMap<String, Direction>))| {
            let ports = all.iter().filter(|(n, _)| self.leads_on(n));
            Member {
                page: first + i,
                name: page.name.replace('/', "-"),
                ports: ports.map(|(n, d)| (n.clone(), *d)).collect(),
            }
        };
        pages.iter().zip(&self.by_page).enumerate().map(member).collect()
    }
}

/// The scope of each use of a page, in the order of [`Schematic::uses`].
pub fn scopes<'a>(
    schematic: &Schematic,
    slots: &[Slot],
    top: Option<&'a Scope>,
) -> Vec<Option<&'a Scope>> {
    let uses = schematic.uses();
    let mut out: Vec<Option<&Scope>> = Vec::with_capacity(uses.len());
    for u in &uses {
        let own = u.parent.map_or(top, |(above, i)| {
            let page = uses[above].page;
            match slots[page] {
                Slot::Page(..) => below(out[above]?, &schematic.pages[page].sheets[i].key),
                _ => out[above],
            }
        });
        out.push(own);
    }
    out
}

/// What is in a block.
fn below<'a>(scope: &'a Scope, block: &str) -> Option<&'a Scope> {
    scope.blocks.iter().find(|b| b.0.to_string() == block).map(|b| &b.2)
}

impl Plan {
    /// The scope of the first use of each page.
    fn first_scopes<'a>(&self, designs: &Designs, top: &'a Scope) -> HashMap<usize, &'a Scope> {
        let mut out: HashMap<usize, &Scope> = HashMap::new();
        let mut open: Vec<(usize, &Scope)> = self.tops.iter().rev().map(|t| (*t, top)).collect();
        while let Some((index, scope)) = open.pop() {
            if out.contains_key(&index) {
                continue;
            }
            out.insert(index, scope);
            match &self.slots[index] {
                Slot::Page(place, i) => {
                    for b in designs.pages(*place)[*i].blocks.iter().rev() {
                        let to = self.blocks.get(&(index, b.id)).copied().flatten();
                        let inner = below(scope, &b.id.to_string());
                        open.extend(to.zip(inner));
                    }
                }
                Slot::Group(place) => {
                    let count = designs.pages(*place).len();
                    open.extend((1..=count).rev().map(|i| (index + i, scope)));
                }
                Slot::Missing(_) => {}
            }
        }
        out
    }
}

/// A design from one of its folders on.
fn make(name: &str, designs: &Designs, top: Place, scope: Option<&Scope>) -> (Import, Plan) {
    let mut report = Report::default();
    let plan = Plan::new(designs, top);
    let names = Names::of(&designs.all);
    let mut shelves: Vec<Shelf> = designs.all.iter().map(Shelf::new).collect();
    let mut symbols = Symbols::default();
    let placements: Vec<Placements> = plan
        .slots
        .iter()
        .map(|s| match s {
            Slot::Page(place, i) => {
                let page = &designs.pages(*place)[*i];
                Placements::find(page, &mut shelves[place.0], &mut symbols)
            }
            _ => Placements::default(),
        })
        .collect();
    let mut reach: HashMap<Place, Reach> = HashMap::new();
    for s in &plan.slots {
        if let Slot::Page(place, 0) = s {
            let pages = designs.pages(*place);
            let own = Reach::of(pages, &shelves[place.0], &names, *place == top);
            reach.insert(*place, own);
        }
    }
    let empty = Scope::default();
    let first = plan.first_scopes(designs, scope.unwrap_or(&empty));

    let mut titles = PageNames::default();
    let mut pages: Vec<Sheet> = Vec::new();
    for (i, slot) in plan.slots.iter().enumerate() {
        let page = match slot {
            Slot::Page(place, index) => {
                let all = designs.pages(*place);
                let page = &all[*index];
                let title = match (*place == top, all.len()) {
                    (true, _) => page.name.clone(),
                    (_, 1) => designs.name(*place).to_owned(),
                    _ => format!("{} {}", designs.name(*place), page.name),
                };
                let title = titles.take(&title);
                let job = Job {
                    design: &designs.all[place.0],
                    page,
                    title: &title,
                    shelf: &shelves[place.0],
                    symbols: &symbols.all,
                    placements: &placements[i],
                    names: &names,
                    kind: &|name| reach[place].kind(name),
                    target: &|b| plan.blocks.get(&(i, b.id)).copied().flatten(),
                    scope: first.get(&i).copied(),
                };
                let mut out = draw(&job, &mut report);
                out.name = title;
                out
            }
            Slot::Group(place) => {
                let reach = &reach[place];
                let members = reach.members(designs.pages(*place), i + 1);
                Sheet::group(&titles.take(designs.name(*place)), &members, &reach.ports)
            }
            Slot::Missing(name) => Sheet { name: titles.take(name), ..Sheet::default() },
        };
        pages.push(page);
    }
    for (i, slot) in plan.slots.iter().enumerate() {
        if let Slot::Missing(_) = slot {
            pages[i] = Sheet::stand_in(&pages[i].name, i, &pages);
        }
    }
    pages.iter_mut().for_each(|p| labels::move_to_ends(p, &symbols.all));
    for name in &plan.missing {
        let text = "Files or folders that blocks stand for are not there. Their blocks lead to empty sheets. Put the files next to this one and open it again";
        report.item(Level::Lost, text, name.as_str());
    }
    for name in &plan.empty {
        let text = "Blocks with nothing below them, in the original too. They lead to empty sheets";
        report.item(Level::Info, text, name.as_str());
    }

    let mut tops = plan.tops.clone();
    if pages.is_empty() {
        // Not one page could be read, and there is no schematic without any.
        pages.push(Sheet { name: titles.take(designs.name(top)), ..Sheet::default() });
        tops.push(0);
    }
    let mut schematic = Schematic { pages, tops, symbols: symbols.all, ..Schematic::default() };
    let border = designs.pages(top).iter().any(|p| p.paper.border);
    schematic.frame = Some(frame(FrameLook { border, title: false, margin: 0 }));
    schematic.number_power();
    let scopes = scopes(&schematic, &plan.slots, scope);
    refer(&mut schematic, &scopes, &mut report);
    if scope.is_some() && !designs.all[0].variants.is_empty() {
        variants::add(&mut schematic, &scopes, &designs.all[0].variants);
    }

    let mut out = Import {
        name: name.to_owned(),
        source: PROGRAM.to_owned(),
        schematic: Some(schematic),
        report,
        ..Import::default()
    };
    let numbers = |page: usize, part: usize, slot: usize| {
        let Some(Slot::Page(place, _)) = plan.slots.get(page) else { return None };
        shelves[place.0].number(placements[page].parts[part].as_ref()?, slot)
    };
    let content = |page: usize| match plan.slots.get(page)? {
        Slot::Page(place, i) => Some(&designs.pages(*place)[*i]),
        _ => None,
    };
    nets::check(&mut out, &plan.slots, &content, &numbers);
    (out, plan)
}

/// Pages that are used several times have other designators each time.
fn refer(schematic: &mut Schematic, scopes: &[Option<&Scope>], report: &mut Report) {
    let uses = schematic.uses();
    let mut count = vec![0; schematic.pages.len()];
    uses.iter().for_each(|u| count[u.page] += 1);
    let mut differ: BTreeSet<String> = BTreeSet::new();
    for (u, scope) in uses.iter().zip(scopes) {
        let Some(scope) = scope.filter(|_| count[u.page] > 1) else { continue };
        for p in &mut schematic.pages[u.page].parts {
            let own = p.key.parse().ok().and_then(|id: u32| scope.parts.get(&id));
            let Some(own) = own.filter(|o| !o.reference.trim().is_empty()) else { continue };
            p.references.push((u.path.clone(), own.reference.trim().to_owned()));
            let is_other = |(name, value): &(String, String)| {
                let known = p.fields.iter().find(|f| f.name.eq_ignore_ascii_case(name));
                known.is_some_and(|f| f.name != "Reference" && f.value.trim() != value.trim())
            };
            if own.props.iter().any(is_other) {
                differ.insert(own.reference.trim().to_owned());
            }
        }
    }
    for name in differ {
        let text = "Sheets that are used several times have the same values each time here. These parts had others";
        report.item(Level::Changed, text, name);
    }
}

/// A design with all that belongs to it. `None` if the file is something else.
pub fn import(name: &str, main: Design, files: Finder) -> Option<Import> {
    let designs = Designs::load(name, main, files);
    let main = &designs.all[0];
    if main.folders.is_empty() {
        return None;
    }
    let (mut out, plan) = make(name, &designs, (0, main.top), Some(&main.scope));
    for (design, file) in designs.all.iter().zip(&designs.names) {
        for (path, lost) in &design.gaps {
            let text = "Places in the file that could not be read, so something can be missing";
            out.report.item(Level::Lost, text, format!("{path} of {file}, {lost} bytes"));
        }
    }

    // Folders that nothing leads to are designs of their own.
    let mut seen: HashSet<usize> = plan
        .slots
        .iter()
        .filter_map(|s| match s {
            Slot::Page((0, f), _) => Some(*f),
            _ => None,
        })
        .collect();
    let used = |f: usize| {
        let blocks = main.folders.iter().enumerate().filter(move |(i, _)| *i != f);
        let mut blocks = blocks.flat_map(|(_, o)| &o.pages).flat_map(|p| &p.blocks);
        blocks.any(|b| matches!(designs.goal(0, b), Goal::Folder(to) if to == (0, f)))
    };
    let mut order: Vec<usize> = (0..main.folders.len()).collect();
    order.sort_by_key(|f| used(*f));
    for f in order {
        if main.folders[f].pages.is_empty() || !seen.insert(f) {
            continue;
        }
        let (mut other, plan) = make(&main.folders[f].name, &designs, (0, f), None);
        seen.extend(plan.slots.iter().filter_map(|s| match s {
            Slot::Page((0, f), _) => Some(*f),
            _ => None,
        }));
        other.report.add(
            Level::Info,
            "This folder of the design is not below its top folder, so OrCAD has its designators only as they are on the page",
        );
        out.more.push(other);
    }
    Some(out)
}

/// The parts of a library, or those that a design has in it.
pub fn import_library(design: &Design) -> Library {
    let mut out = Library { source: PROGRAM.to_owned(), ..Library::default() };
    let mut symbols = Symbols::default();
    for name in Shelf::new(design).all(&mut symbols) {
        out.report.item(Level::Lost, "Parts without a drawing, so they have no symbol", name);
    }
    for (path, lost) in &design.gaps {
        let text = "Places in the file that could not be read, so something can be missing";
        out.report.item(Level::Lost, text, format!("{path}, {lost} bytes"));
    }
    out.symbols = symbols.all;
    out
}

/// Asks for all files that a design is made of.
pub fn visit(name: &str, main: Design, files: Finder) {
    Designs::load(name, main, files);
}
