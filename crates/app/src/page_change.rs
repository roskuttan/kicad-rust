//! Changes to an open schematic, taking them back, and saving its pages.

use crate::change::{Editable, Stamp, middle, nearest, write};
use crate::document::{Document, Target};
use crate::joins::Rewired;
use crate::moving::Step;
use crate::pages::{Owner, PAGE_GRID, Pages, What};
use crate::trial::Attempt;
use ecad_geom::{Pt, pt};
use ecad_scene::Source;
use ecad_schematic::{Design, DrawingKind, Edit, EditAll, EditError, Mirror, Renumber};
use ecad_sexpr::{NodeId, Style};
use std::collections::HashSet;

/// Something selected, by a name that outlives a change.
enum Kept {
    Node(NodeId),
    Pin(NodeId, u32),
    Net(String),
}

/// How things go from where they are to where they are put.
#[derive(Clone, Default)]
pub(crate) struct Route {
    pub nodes: Vec<NodeId>,
    pub copy: bool,
    /// Wires stay joined to what moves.
    pub follow: bool,
    /// Something that can be joined to a net is among them, so wires are made neat afterwards.
    pub wired: bool,
    pub steps: Vec<Step>,
    pub about: Pt,
    pub by: Pt,
    /// New references for the copies of symbols: the original, the sheet's path, and the name.
    pub names: Vec<(NodeId, String, String)>,
}

impl Attempt for Route {
    /// Gives what was moved, which are the copies if there are any.
    fn apply(&self, e: &mut Edit) -> Result<Vec<NodeId>, EditError> {
        let nodes = if self.copy { self.copies(e)? } else { self.nodes.clone() };
        let still = self.by == pt(0, 0);
        if !still && self.follow && !self.copy {
            e.drag(&nodes, self.by)?;
        } else if !still {
            e.translate(&nodes, self.by)?;
        }
        let about = self.about + self.by;
        for step in &self.steps {
            match *step {
                Step::Turn(n) => {
                    for _ in 0..n.rem_euclid(4) {
                        e.rotate(&nodes, about, true)?;
                    }
                }
                Step::Flip => e.mirror(&nodes, about, Mirror::LeftRight)?,
                Step::Over => e.mirror(&nodes, about, Mirror::UpsideDown)?,
            }
        }
        if self.wired {
            e.tidy()?;
        }
        Ok(nodes)
    }

    fn settle(&self, all: &mut EditAll, page: usize, new: &[NodeId]) -> Result<(), EditError> {
        match self.steps.is_empty() {
            true => Ok(()),
            false => ecad_scene::keep_fields_beside(all, page, new),
        }
    }

    fn idle(&self) -> Option<Vec<NodeId>> {
        let idle = self.by == pt(0, 0) && self.steps.is_empty() && !self.copy;
        idle.then(|| self.nodes.clone())
    }

    fn is_wired(&self) -> bool {
        self.wired
    }

    /// Things that move without their wires come off their nets.
    fn judge(&self, mut r: Rewired) -> Rewired {
        if !self.follow || self.copy {
            r.cut.clear();
        }
        r
    }
}

impl Route {
    fn copies(&self, e: &mut Edit) -> Result<Vec<NodeId>, EditError> {
        let mut copies = Vec::new();
        for &node in &self.nodes {
            let new = e.duplicate(&[node])?;
            let is_symbol = e.page().symbols.iter().any(|s| s.node == node);
            for &copy in new.iter().filter(|_| is_symbol) {
                e.clear_reference(copy)?;
                for (_, path, name) in self.names.iter().filter(|n| n.0 == node) {
                    // Files before KiCad 7 have no place for this. There the copy stays `R?`.
                    let _ = e.set_reference(copy, path, name);
                }
            }
            copies.extend(new);
        }
        Ok(copies)
    }
}

/// References for copies of these symbols, counted on as KiCad does.
pub(crate) fn new_names(
    design: &Design,
    page: usize,
    nodes: &[NodeId],
) -> Vec<(NodeId, String, String)> {
    let is_symbol = |n: &&NodeId| design.pages[page].1.symbols.iter().any(|s| s.node == **n);
    let symbols: Vec<NodeId> = nodes.iter().filter(is_symbol).copied().collect();
    let copies = numbered(design, page, Renumber::Copies, |e| {
        // A copy of a symbol is one symbol, so they stay in order.
        symbols.iter().try_fold(Vec::new(), |mut all, n| {
            all.extend(e.duplicate(&[*n])?);
            Ok(all)
        })
    });
    let original = |(i, path, name): (usize, String, String)| (symbols[i], path, name);
    copies.into_iter().map(original).collect()
}

/// The references that new symbols get. `add` makes the symbols. Gives the place of each in what
/// `add` gave, the path of a sheet, and the reference there. The design stays as it is.
pub(crate) fn numbered(
    design: &Design,
    page: usize,
    which: Renumber,
    add: impl FnOnce(&mut Edit) -> Result<Vec<NodeId>, EditError>,
) -> Vec<(usize, String, String)> {
    let found = design.clone().edit_all("Number", |all| {
        let new = add(&mut all.page(page))?;
        all.number_symbols(page, &new, which)?;
        let design = all.refresh();
        let here = design.parts.iter().filter(|p| design.sheets[p.sheet].page == page);
        let named = here.filter_map(|p| {
            let node = design.symbol(p).node;
            let i = new.iter().position(|n| *n == node)?;
            Some((i, design.sheets[p.sheet].path.clone(), p.reference.clone()))
        });
        Ok(named.collect())
    });
    // Without numbers they can still be put down, and stay `R?`.
    found.unwrap_or_default()
}

impl Document {
    /// Makes one change to the page that is shown. `f` gives what is selected afterwards, or
    /// `None` to keep the selection.
    pub fn change_page(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut Edit) -> Result<Option<Vec<NodeId>>, EditError>,
    ) -> Result<(), EditError> {
        self.change_design(label, |all, page| f(&mut all.page(page)))
    }

    /// The same for changes that need to know the whole design. They get the page as well.
    pub(crate) fn change_design(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut EditAll, usize) -> Result<Option<Vec<NodeId>>, EditError>,
    ) -> Result<(), EditError> {
        let kept = self.kept_on_page();
        let Some(pages) = &mut self.pages else { return Ok(()) };
        let page = pages.design.sheets[pages.sheet].page;
        let chosen = pages.edit(label, |all| f(all, page))?;
        self.changed_pages(&[page]);
        self.versions.went_on();
        let kept = chosen.map_or(kept, |c| c.into_iter().map(Kept::Node).collect());
        self.selection = self.found_on_page(&kept);
        Ok(())
    }

    /// Goes on with a copy of the design that has one more change, on these pages.
    pub(crate) fn take_design(&mut self, new: Design, changed: &[usize]) {
        let kept = self.kept_on_page();
        let Some(pages) = &mut self.pages else { return };
        pages.replace(new);
        self.changed_pages(changed);
        self.versions.went_on();
        self.selection = self.found_on_page(&kept);
    }

    /// Takes a change back or makes it again, and shows a sheet with one of its pages.
    pub(crate) fn step_page(&mut self, back: bool) -> Option<String> {
        let kept = self.kept_on_page();
        let pages = self.pages.as_mut()?;
        let (changed, label) = pages.step(back)?;
        self.changed_pages(&changed);
        self.selection = self.found_on_page(&kept);
        Some(label)
    }

    /// Shows the design as it is in a variant. Tells whether there is such a one.
    pub(crate) fn choose_on_pages(&mut self, name: &str) -> bool {
        let kept = self.kept_on_page();
        let Some(pages) = &mut self.pages else { return false };
        if !pages.choose_variant(name) {
            return false;
        }
        self.redraw();
        self.selection = self.found_on_page(&kept);
        true
    }

    /// Changes pages of any sheets. Keeps the selection.
    pub(crate) fn change_many(
        &mut self,
        label: &str,
        changed: &[usize],
        f: impl FnOnce(&mut EditAll) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        let kept = self.kept_on_page();
        let Some(pages) = &mut self.pages else { return Ok(()) };
        pages.edit(label, f)?;
        self.changed_pages(changed);
        self.versions.went_on();
        self.selection = self.found_on_page(&kept);
        Ok(())
    }

    fn changed_pages(&mut self, pages: &[usize]) {
        self.touched.extend(pages);
        self.redraw();
    }

    pub(crate) fn page_stamps(&self) -> Vec<Option<Stamp>> {
        let pages = self.pages.iter().flat_map(|p| &p.design.pages);
        pages.map(|(path, _)| Stamp::of(path)).collect()
    }

    /// Whether another program has written a page that is to be saved, or a file with its name.
    pub(crate) fn pages_changed_elsewhere(&self) -> bool {
        let now = self.page_stamps();
        let before = &self.versions.page_stamps;
        let is_new = |p: usize| {
            matches!((now.get(p), before.get(p)),
            (Some(Some(a)), Some(b)) if Some(a) != b.as_ref())
        };
        self.touched.iter().any(|&p| self.is_in_design(p) && is_new(p))
    }

    fn is_in_design(&self, page: usize) -> bool {
        self.pages.as_ref().is_some_and(|p| p.design.is_used(page))
    }

    /// Writes the pages that were changed. What could not be written stays unsaved.
    pub(crate) fn save_pages(&mut self) -> std::io::Result<()> {
        let Some(pages) = &self.pages else { return Ok(()) };
        self.versions.page_stamps.resize(pages.design.pages.len(), None);
        let mut touched: Vec<usize> = self.touched.iter().copied().collect();
        touched.sort_unstable();
        for page in touched {
            // Its sheet was taken back. It may come again, so it is not forgotten.
            if !pages.design.is_used(page) {
                continue;
            }
            let (path, content) = &pages.design.pages[page];
            let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
            write(&path, content.doc.write(Style::Normal).as_bytes())?;
            self.versions.page_stamps[page] = Stamp::of(&path);
            self.touched.remove(&page);
        }
        if self.names_changed {
            pages.design.save_variants()?;
            self.names_changed = false;
        }
        Ok(())
    }

    fn kept_on_page(&self) -> Vec<Kept> {
        let kept = |t: &Target| match *t {
            Target::Net(n) => Kept::Net(self.net_name(n).to_owned()),
            Target::Item(i) => match self.item(i).source {
                Source::Pin { pin, .. } => Kept::Pin(self.node(*t), pin),
                _ => Kept::Node(self.node(*t)),
            },
            Target::Part(_) => Kept::Node(self.node(*t)),
        };
        self.selection.iter().map(kept).collect()
    }

    pub(crate) fn nodes_on_page(&self, nodes: &[NodeId]) -> Vec<Target> {
        self.found_on_page(&nodes.iter().map(|n| Kept::Node(*n)).collect::<Vec<_>>())
    }

    /// Those of these things that are still there.
    fn found_on_page(&self, kept: &[Kept]) -> Vec<Target> {
        let Some(pages) = &self.pages else { return Vec::new() };
        let mut nodes = HashSet::new();
        let mut pins = HashSet::new();
        let mut out = Vec::new();
        for k in kept {
            match k {
                Kept::Node(n) => drop(nodes.insert(*n)),
                Kept::Pin(symbol, pin) => drop(pins.insert((*symbol, *pin))),
                Kept::Net(name) => out.extend(self.net_named(name).map(Target::Net)),
            }
        }
        if nodes.is_empty() && pins.is_empty() {
            return out;
        }
        let symbols = &pages.page().symbols;
        let mut seen = HashSet::new();
        for (i, item) in (0u32..).zip(&self.scene.items) {
            let found = match item.source {
                Source::Node(n) => nodes.contains(&n),
                Source::Pin { symbol, pin } => pins.contains(&(symbols[symbol as usize].node, pin)),
                _ => false,
            };
            let target = pages.target(item.source, i);
            if found && seen.insert(target) {
                out.push(target);
            }
        }
        out
    }

    /// What of these can be edited on a page. Pins count as their symbol. For copies, fields and
    /// sheet pins count as what they belong to.
    pub(crate) fn editable_on_page(&self, targets: &[Target], copy: bool) -> Editable {
        let mut out = Editable::default();
        let mut seen = HashSet::new();
        for &t in targets {
            let whole = match t {
                Target::Net(_) => continue,
                Target::Item(i) => match self.part_of(i) {
                    Some(p) if copy || matches!(self.item(i).source, Source::Pin { .. }) => {
                        Target::Part(p)
                    }
                    _ => t,
                },
                Target::Part(_) => t,
            };
            if seen.insert(whole) {
                out.targets.push(whole);
                out.nodes.push(self.node(whole));
            }
        }
        out
    }

    /// The wires of the selected nets on this sheet, with their dots.
    pub(crate) fn wiring(&self, targets: &[Target]) -> Vec<NodeId> {
        let Some(pages) = &self.pages else { return Vec::new() };
        let nets = targets.iter().filter_map(|t| match t {
            Target::Net(n) => Some(*n),
            _ => None,
        });
        nets.flat_map(|n| self.net_items(n))
            .filter_map(|&i| match self.item(i).source {
                Source::Node(n) => Some(n),
                _ => None,
            })
            .filter(|&n| {
                let what = pages.what(n);
                matches!(what, Some(What::Line(_) | What::BusEntry(_) | What::Junction(_)))
            })
            .collect()
    }

    /// The point of something that should lie on the grid. For wires, the end nearer to `near`.
    pub(crate) fn anchor_on_page(&self, pages: &Pages, t: Target, near: Pt) -> Pt {
        let page = pages.page();
        let nearer = |x: Pt, y: Pt| if x.distance(near) <= y.distance(near) { x } else { y };
        // Things that have no such point move by whole steps of the grid.
        let round = |p: Pt| pt(nearest(p.x as f64, PAGE_GRID), nearest(p.y as f64, PAGE_GRID));
        let rough = || round(middle(self.bounds_of(&[t])));
        let source = match t {
            Target::Part(p) => {
                return match pages.owner(p) {
                    Owner::Sheet(i) => page.sheets[i as usize].at,
                    Owner::Symbol(i) => page.symbols[i as usize].at,
                    Owner::Label(i) => page.labels[i as usize].at,
                    Owner::Directive(i) => page.directives[i as usize].at,
                };
            }
            Target::Item(i) => self.item(i).source,
            Target::Net(_) => return rough(),
        };
        let what = match source {
            Source::Node(n) => pages.what(n),
            _ => None,
        };
        match what {
            Some(What::Line(i)) => {
                let l = &page.lines[i as usize];
                nearer(l.from, l.to)
            }
            Some(What::BusEntry(i)) => {
                let e = &page.bus_entries[i as usize];
                nearer(e.from, e.to)
            }
            Some(What::Junction(i)) => page.junctions[i as usize].at,
            Some(What::NoConnect(i)) => page.no_connects[i as usize].at,
            Some(What::SheetPin(s, p)) => page.sheets[s as usize].pins[p as usize].at,
            Some(What::Field(o, i)) => pages.parts_of(o).1[i as usize].at,
            Some(What::Drawing(i)) => match &page.drawings[i as usize].kind {
                DrawingKind::Note(n) => n.at,
                _ => rough(),
            },
            _ => rough(),
        }
    }
}
