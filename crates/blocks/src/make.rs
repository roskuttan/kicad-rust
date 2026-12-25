//! Turns chosen parts into a block.

use crate::cut::{Cutter, End, Plan, STEP, Sign, Tip};
use crate::draw::{Layout, Port, label, label_box};
use crate::{Refusal, file_name};
use ecad_edit::values::quoted;
use ecad_edit::{EditError, new_id};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_neat::picture::pieces;
use ecad_schematic::{Design, EditAll, Item, LabelKind, Nets, Page, Renumber, Strength, Wiring};
use ecad_sexpr::{Doc, NodeId};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A block that was made.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    /// The new page, in [`Design::pages`]. Its file is not written yet.
    pub page: usize,
    /// The page with the box, and any other that changed.
    pub changed: Vec<usize>,
    /// The box.
    pub symbol: NodeId,
    /// The names of its pins.
    pub pins: Vec<String>,
    /// Names other than those of supplies that are the same in the whole design. If the block is
    /// used twice, both uses share these nets.
    pub shared: Vec<String>,
}

/// Which pins are connected, with all uses of all pages. `skip` is left out of the paths.
pub(crate) fn joined(design: &Design, nets: &Nets, skip: &str) -> BTreeSet<Vec<(String, u32)>> {
    let mut all = BTreeSet::new();
    for net in &nets.all {
        let mut pins: Vec<(String, u32)> = Vec::new();
        for (_, item) in &net.items {
            let Item::Pin { part, pin } = *item else { continue };
            if design.is_virtual(part as usize) {
                continue;
            }
            let part = &design.parts[part as usize];
            pins.push((key(design, part, skip), pin));
        }
        pins.sort();
        pins.dedup();
        if pins.len() > 1 {
            all.insert(pins);
        }
    }
    all
}

fn key(design: &Design, part: &ecad_schematic::Part, skip: &str) -> String {
    let path = &design.sheets[part.sheet].path;
    let path = if skip.is_empty() { path.clone() } else { path.replace(&format!("/{skip}"), "") };
    format!("{path}/{}", design.symbol(part).uuid)
}

/// The names of nets that reach over the whole design, with whether a power symbol says so.
fn signs(wiring: &Wiring, sheets: &[usize]) -> Vec<String> {
    let islands = sheets.iter().flat_map(|s| &wiring.islands[*s]);
    let drivers = islands.flat_map(|i| &i.drivers);
    let names: BTreeSet<String> = drivers
        .filter(|d| d.strength == Strength::GlobalLabel)
        .map(|d| ecad_schematic::unescape(&d.name).to_string())
        .collect();
    names.into_iter().collect()
}

/// Gives the chosen items of a sheet a page of their own, in a file next to that of the page they
/// are on, and puts a box with pins in their place. Whatever is connected stays connected, and
/// all references stay.
///
/// `chosen` are items of that page: symbols, sheets, and also texts and drawings. Wires, labels
/// and power symbols come along where they are needed.
pub fn make(
    design: &mut Design,
    sheet: usize,
    chosen: &[NodeId],
    title: &str,
) -> Result<Made, Refusal> {
    let title = title.trim();
    if title.is_empty() {
        return Err(Refusal::No("the block needs a name"));
    }
    let parent = design.sheets[sheet].page;
    let page = design.page(sheet);
    let chosen: HashSet<NodeId> = ecad_edit::with_members(&page.doc, chosen).into_iter().collect();
    let parts = design.sheets[sheet].parts.clone();
    let has_part = parts
        .clone()
        .any(|p| !design.is_virtual(p) && chosen.contains(&design.symbol(&design.parts[p]).node));
    if !has_part && !page.sheets.iter().any(|s| chosen.contains(&s.node)) {
        return Err(Refusal::No("no part is chosen"));
    }
    if page.sheets.iter().any(|s| s.name.eq_ignore_ascii_case(title)) {
        return Err(Refusal::No("this page already has a block with that name"));
    }
    let file = file_name(title);
    let path = design.pages[parent].0.parent().unwrap_or(Path::new("")).join(&file);
    if !design.can_add_page(&path) {
        return Err(Refusal::Exists(path));
    }
    let wiring = Wiring::new(design);
    let plan = Cutter::new(design, &wiring, sheet, chosen).plan();
    let old = Old::of(design, &wiring.nets);
    let uuid = new_id();
    let uses = design.sheets.iter().filter(|s| s.page == parent);
    let moves: Vec<(String, String)> =
        uses.map(|s| (s.path.clone(), format!("{}/{uuid}", s.path))).collect();
    let text = page_text(design, sheet, &plan, &moves)?;
    let new = Page::parse(text).map_err(|e| Refusal::Read(path.clone(), e.to_string()))?;
    let work = Work {
        sheet,
        parent,
        plan: &plan,
        title,
        file: &file,
        path: &path,
        old: &old,
        uuid: &uuid,
        moves: &moves,
    };
    let mut why = None;
    let made = design.edit_all("Make a block", |all| work.carry_out(all, new, &mut why));
    made.map_err(|e| why.unwrap_or(Refusal::Edit(e)))
}

/// What must stay as it is.
struct Old {
    joined: BTreeSet<Vec<(String, u32)>>,
    /// The reference and the unit of each part.
    names: HashMap<String, (String, u32)>,
}

impl Old {
    fn of(design: &Design, nets: &Nets) -> Old {
        let names =
            design.parts.iter().map(|p| (key(design, p, ""), (p.reference.clone(), p.unit)));
        Old { joined: joined(design, nets, ""), names: names.collect() }
    }
}

/// The new page with what goes there unchanged.
fn page_text(
    design: &Design,
    sheet: usize,
    plan: &Plan,
    moves: &[(String, String)],
) -> Result<String, Refusal> {
    let page = design.page(sheet);
    let doc = &page.doc;
    let raw = |name: &str| {
        let node = doc.find(doc.root(), name)?;
        Some(doc.text(doc.arg(node, 0)?).into_owned())
    };
    let mut text = format!("(kicad_sch (version {})", page.version);
    for name in ["generator", "generator_version"] {
        if let Some(value) = raw(name) {
            text.push_str(&format!("({name} {})", quoted(&value)));
        }
    }
    let moved: HashSet<NodeId> = plan.moved.iter().copied().collect();
    let drawn = pieces(design, sheet);
    let drawn = drawn.iter().filter(|p| moved.contains(&p.owner) || moved.contains(&p.node));
    let drawn = drawn.fold(plan.area, |a, p| a.union(p.area));
    let labels = plan.links.iter().flat_map(|l| l.inside.iter().map(|e| (&l.name, e.spot)));
    let drawn = labels.fold(drawn, |a, (name, s)| a.union(label_box(name, true, s.at, s.out)));
    let paper = paper(design, sheet, drawn.max - drawn.min);
    text.push_str(&format!("(uuid \"{}\"){paper}", new_id()));
    let items = design.excerpt(sheet, &plan.moved);
    if !items.contains("(lib_symbols") {
        text.push_str("(lib_symbols)");
    }
    text.push_str(&items);
    text.push(')');
    // Numbers and variants are kept by the path of the sheet, which is another one now.
    let mut page = Page::parse(text).map_err(|e| Refusal::Read(PathBuf::new(), e.to_string()))?;
    let root = page.doc.root();
    let is_named = |n: &NodeId| matches!(page.doc.head(*n), Some("symbol" | "sheet"));
    let own: Vec<NodeId> = page.doc.args(root).filter(is_named).collect();
    for n in own {
        rename_paths(&mut page.doc, n, moves);
    }
    Ok(page.doc.write(Default::default()).to_string())
}

/// Changes the paths of sheets that moved, in what an item says about each of its uses.
fn rename_paths(doc: &mut Doc, item: NodeId, moves: &[(String, String)]) {
    let projects = doc.find(item, "instances").into_iter().flat_map(|i| doc.find_all(i, "project"));
    let paths: Vec<NodeId> = projects.flat_map(|p| doc.find_all(p, "path")).collect();
    let paths: Vec<NodeId> = paths.into_iter().filter_map(|p| doc.arg(p, 0)).collect();
    let mut found = false;
    for &a in &paths {
        let old = doc.text(a).into_owned();
        let new = moves.iter().find_map(|(from, to)| {
            let rest = old.strip_prefix(from.as_str())?;
            (rest.is_empty() || rest.starts_with('/')).then(|| format!("{to}{rest}"))
        });
        if let Some(new) = new {
            doc.set_str(a, &new);
            found = true;
        }
    }
    // Some files name another sheet than there is.
    if let ([only], [(_, to)], false) = (&paths[..], moves, found) {
        doc.set_str(*only, to);
    }
}

/// The smallest usual paper that this fits on, with room at the edges.
fn paper(design: &Design, sheet: usize, size: Pt) -> String {
    let edge = 2 * 20 * MM;
    for (name, x, y) in [("A4", 297, 210), ("A3", 420, 297), ("A2", 594, 420), ("A1", 841, 594)] {
        // The title block takes the lower right corner.
        if size.x + edge <= x * MM && size.y + edge + 25 * MM <= y * MM {
            return format!("(paper \"{name}\")");
        }
    }
    let p = &design.page(sheet).paper;
    if p.name == "User" {
        return format!("(paper \"User\" {} {})", p.size.x, p.size.y);
    }
    let is_upright = p.size.x < p.size.y;
    format!("(paper {}{})", quoted(&p.name), if is_upright { " portrait" } else { "" })
}

struct Work<'a> {
    sheet: usize,
    parent: usize,
    plan: &'a Plan,
    title: &'a str,
    file: &'a str,
    path: &'a Path,
    old: &'a Old,
    /// The box of the block.
    uuid: &'a str,
    /// The paths of the sheets that the parts were on, and those of the block on each.
    moves: &'a [(String, String)],
}

impl Work<'_> {
    fn carry_out(
        &self,
        all: &mut EditAll,
        new: Page,
        why: &mut Option<Refusal>,
    ) -> Result<Made, EditError> {
        let mut stop = |reason: &'static str| {
            *why = Some(Refusal::No(reason));
            EditError::Stopped
        };
        let (plan, parent) = (self.plan, self.parent);
        let sheet_path = all.design().sheets[self.sheet].path.clone();
        let find = |design: &Design, path: &str| design.sheets.iter().position(|s| s.path == path);

        // Signs are copied before their page changes.
        let mut signs: Vec<(&Tip, Page, Pt)> = Vec::new();
        for tip in &plan.tips {
            if let Sign::Symbol(node, at) = &tip.sign {
                let text = all.design().excerpt(self.sheet, &[*node]);
                let page = Page::from_excerpt(&text).map_err(|_| EditError::Stopped)?;
                signs.push((tip, page, *at));
            }
        }

        let Some(child) = all.add_page(self.path, new) else {
            return Err(stop("there already is a file with this name"));
        };
        let mut e = all.page(parent);
        let gone: Vec<NodeId> = plan.moved.iter().chain(&plan.gone).copied().collect();
        e.delete(&gone)?;
        for (line, is_bus) in &plan.outer {
            e.add_wire(line, *is_bus)?;
        }
        let mut ports = Vec::new();
        for link in &plan.links {
            let main = link.outside.iter().position(|o| o.spot.on_edge);
            let has_name = link.outside.iter().any(|o| o.label.is_some());
            let several = link.outside.len() > 1 || (link.by_name && !has_name);
            let needs_label = |o: &End| o.label.is_none();
            for (i, end) in link.outside.iter().enumerate() {
                if Some(i) != main && needs_label(end) {
                    e.add(&label("label", &link.name, None, end.spot.at, end.spot.out))?;
                }
            }
            let wire = main.map(|m| (link.outside[m].spot.at, -link.outside[m].spot.out));
            let own = main.is_some_and(|m| several && needs_label(&link.outside[m]));
            ports.push(Port { name: link.name.clone(), shape: link.shape, wire, label: own });
        }
        self.add_signs(all, parent, false, &signs)?;

        // The box goes where the parts were, if nothing is in the way.
        let design = all.refresh();
        let sheet = find(design, &sheet_path).ok_or(EditError::Stopped)?;
        let names = (self.title, self.file);
        let layout = Layout::find(design, sheet, plan.area, names, &ports).ok_or_else(|| {
            stop("there is no room for the block on this page; a larger paper would help")
        })?;
        let uuid = self.uuid;
        let mut numbers: HashSet<String> = design.sheets.iter().map(|s| s.number.clone()).collect();
        let mut uses = Vec::new();
        if design.version() >= 20221002 {
            for s in design.sheets.iter().filter(|s| s.page == parent) {
                let number = (1..).map(|n| n.to_string()).find(|n| !numbers.contains(n));
                let number = number.unwrap_or_default();
                numbers.insert(number.clone());
                uses.push((design.project.name.clone(), s.path.clone(), number));
            }
        }
        let mut e = all.page(parent);
        // The box is somewhere else, so the wires that led to it get labels.
        for (link, port) in plan.links.iter().zip(&ports) {
            if let (Some((at, out)), false) = (port.wire, layout.in_place)
                && !link.outside.iter().any(|o| o.spot.at == at && o.label.is_some())
            {
                e.add(&label("label", &link.name, None, at, -out))?;
            }
        }
        for w in &layout.wires {
            let pin = layout.pins.iter().find(|p| w.contains(&p.at));
            let link = plan.links.iter().find(|l| pin.is_some_and(|p| p.name == l.name));
            e.add_wire(w, link.is_some_and(|l| l.is_bus))?;
        }
        for (name, at, out) in &layout.labels {
            e.add(&label("label", name, None, *at, *out))?;
        }
        let symbol = e.add(&layout.text(self.title, self.file, uuid, &uses))?;
        all.refresh();

        self.fill(all, child, &signs)?;
        all.refresh();
        self.name(all, uuid)?;
        all.page(parent).tidy()?;
        all.page(child).tidy()?;
        self.arrange(all, child, &sheet_path, uuid)?;

        let design = all.refresh();
        let nets = Nets::new(design);
        if joined(design, &nets, uuid) != self.old.joined {
            return Err(stop("this would change what is connected"));
        }
        let same = design.parts.iter().enumerate().filter(|(i, _)| !design.is_virtual(*i)).all(
            |(_, p)| self.old.names.get(&key(design, p, uuid)).is_some_and(|n| n.0 == p.reference),
        );
        if !same {
            return Err(stop("this would change the numbers of parts"));
        }
        let inside: Vec<usize> = (0..design.sheets.len())
            .filter(|s| design.sheets[*s].path.contains(&format!("/{uuid}")))
            .collect();
        let changed: Vec<usize> = inside
            .iter()
            .map(|s| design.sheets[*s].page)
            .chain([parent])
            .filter(|p| *p != child)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        Ok(Made {
            page: child,
            changed,
            symbol,
            pins: plan
                .links
                .iter()
                .map(|l| ecad_schematic::unescape(&l.name).to_string())
                .collect(),
            shared: self::signs(&Wiring::new(design), &inside),
        })
    }

    /// Copies of power symbols, and global labels, for the half that has none left.
    fn add_signs(
        &self,
        all: &mut EditAll,
        page: usize,
        inside: bool,
        copies: &[(&Tip, Page, Pt)],
    ) -> Result<(), EditError> {
        let mut new = Vec::new();
        let mut e = all.page(page);
        for (tip, from, at) in copies.iter().filter(|c| c.0.inside == inside) {
            let nodes = e.paste(from)?;
            e.translate(&nodes, tip.spot.at - *at)?;
            new.extend(nodes);
        }
        for tip in self.plan.tips.iter().filter(|t| t.inside == inside) {
            if let Sign::Label(name) = &tip.sign {
                let shape = Some(ecad_schematic::Shape::Passive);
                e.add(&label("global_label", name, shape, tip.spot.at, tip.spot.out))?;
            }
        }
        if !new.is_empty() {
            all.number_symbols(page, &new, Renumber::Copies)?;
        }
        Ok(())
    }

    /// Wires, labels and signs of the new page.
    fn fill(
        &self,
        all: &mut EditAll,
        child: usize,
        copies: &[(&Tip, Page, Pt)],
    ) -> Result<(), EditError> {
        // The page is another file, so its items are found by their ids.
        let old = &all.design().pages[self.parent].1.doc;
        let mut ids: HashMap<NodeId, String> = HashMap::new();
        for end in self.plan.links.iter().flat_map(|l| &l.inside) {
            if let Some(node) = end.label {
                ids.insert(node, ecad_edit::id(old, node).unwrap_or_default());
            }
        }
        let labels: HashMap<String, NodeId> = {
            let page = &all.design().pages[child].1;
            page.labels.iter().map(|l| (l.uuid.clone(), l.node)).collect()
        };
        let mut e = all.page(child);
        for (line, is_bus) in &self.plan.inner {
            e.add_wire(line, *is_bus)?;
        }
        for link in &self.plan.links {
            for end in &link.inside {
                // The new label says it all, unless there are more with this name.
                if let Some(node) = end.label.and_then(|l| labels.get(&ids[&l])) {
                    let text = |n: NodeId| {
                        let all = &e.page().labels;
                        all.iter().find(|l| l.node == n).map(|l| l.text.clone())
                    };
                    let name = text(*node);
                    let count = e.page().labels.iter().filter(|l| Some(&l.text) == name.as_ref());
                    if count.count() == 1 {
                        e.delete(&[*node])?;
                    }
                }
                let (name, spot) = (&link.name, end.spot);
                e.add(&label("hierarchical_label", name, Some(link.shape), spot.at, spot.out))?;
            }
        }
        self.add_signs(all, child, true, copies)
    }

    /// Gives all parts that are in the block now the references that they had.
    fn name(&self, all: &mut EditAll, uuid: &str) -> Result<(), EditError> {
        let design = all.design();
        let mut names = Vec::new();
        let mut units = Vec::new();
        let mark = format!("/{uuid}");
        // Pages below the block, whose items list the path of each use.
        let mut below: BTreeMap<usize, Vec<(String, String)>> = BTreeMap::new();
        for s in design.sheets.iter().filter(|s| s.path.contains(&format!("{mark}/"))) {
            below.entry(s.page).or_default().push((s.path.replace(&mark, ""), s.path.clone()));
        }
        for (i, p) in design.parts.iter().enumerate() {
            let sheet = &design.sheets[p.sheet];
            if !sheet.path.contains(&mark) {
                continue;
            }
            match self.old.names.get(&key(design, p, uuid)) {
                Some((reference, unit)) => {
                    names.push((i, reference.clone()));
                    if *unit != p.unit {
                        units.push((sheet.page, design.symbol(p).node, sheet.path.clone(), *unit));
                    }
                }
                // Signs that were added here have their number already.
                None => names.push((i, p.reference.clone())),
            }
        }
        for (page, moves) in below {
            let own = &all.design().pages[page].1;
            let symbols = own.symbols.iter().map(|s| s.node);
            let items: Vec<NodeId> = symbols.chain(own.sheets.iter().map(|s| s.node)).collect();
            for item in items {
                all.page(page).change(item, |doc| rename_paths(doc, item, &moves))?;
            }
        }
        for (part, reference) in names {
            all.name(part, &reference)?;
        }
        for (page, node, path, unit) in units {
            all.page(page).set_unit(node, &path, unit)?;
        }
        Ok(())
    }

    /// Puts the drawing in the middle of a page of the right size.
    fn arrange(
        &self,
        all: &mut EditAll,
        child: usize,
        above: &str,
        uuid: &str,
    ) -> Result<(), EditError> {
        let design = all.refresh();
        let path = format!("{above}/{uuid}");
        let Some(sheet) = design.sheets.iter().position(|s| s.path == path) else {
            return Err(EditError::Stopped);
        };
        let drawn = pieces(design, sheet).iter().fold(Rect::EMPTY, |a, p| a.union(p.area));
        let lines = design.pages[child].1.lines.iter().flat_map(|l| [l.from, l.to]);
        let drawn = drawn.union(Rect::of(lines));
        let size = design.pages[child].1.paper.size;
        let size = pt((size.x * f64::from(MM)) as Nm, (size.y * f64::from(MM)) as Nm);
        let free = size - (drawn.max - drawn.min) - pt(0, 25 * MM);
        let target = pt((free.x / 2).max(12 * MM), (free.y / 2).max(12 * MM));
        let by = target - drawn.min;
        let whole = |v: Nm| v.div_euclid(2 * STEP) * 2 * STEP;
        let by = pt(whole(by.x), whole(by.y));
        let page = &design.pages[child].1;
        let fixed = ["version", "generator", "generator_version", "uuid", "paper", "lib_symbols"];
        let nodes: Vec<NodeId> = (page.doc.args(page.doc.root()))
            .filter(|n| page.doc.head(*n).is_some_and(|h| !fixed.contains(&h)))
            .collect();
        all.page(child).translate(&nodes, by)
    }
}

/// The names of the pins that a page asks for, with their shapes.
pub(crate) fn wanted(page: &Page) -> Vec<Port> {
    let mut seen = HashSet::new();
    let labels = page.labels.iter().filter(|l| l.kind == LabelKind::Hierarchical);
    let mut all: Vec<Port> = labels
        .filter(|l| seen.insert(l.text.clone()))
        .map(|l| Port {
            name: ecad_schematic::escape_net_name(&l.text).to_string(),
            shape: l.shape,
            wire: None,
            label: true,
        })
        .collect();
    all.sort_by(|a, b| ecad_schematic::natural_order(&a.name, &b.name));
    all
}
