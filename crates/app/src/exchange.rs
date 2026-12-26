//! Another footprint for parts that are on the board already.

use crate::app::App;
use crate::document::{Document, Target};
use crate::shelf::Fit;
use ecad_board::Board;
use ecad_sexpr::{Doc, NodeId};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The footprints that a board has, those that are used most first.
pub(crate) fn used(board: &Board) -> Vec<(String, usize)> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for f in board.footprints.iter().filter(|f| f.lib_id.contains(':')) {
        *count.entry(&f.lib_id).or_default() += 1;
    }
    let mut all: Vec<_> = count.into_iter().map(|(id, n)| (id.to_owned(), n)).collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    all
}

/// What suits these parts of a board.
pub(crate) fn fit(board: &Board, parts: &[u32]) -> Fit {
    let mut fit = Fit::default();
    for &p in parts {
        let f = &board.footprints[p as usize];
        let filters = ecad_update::filters(&board.doc, f.node).1;
        fit.filters = filters.split_whitespace().map(str::to_lowercase).collect();
        fit.pins = numbers(f).len();
    }
    fit
}

fn numbers(f: &ecad_board::Footprint) -> HashSet<&str> {
    f.pads.iter().map(|p| &*p.number).filter(|n| !n.is_empty()).collect()
}

impl Document {
    /// The parts of a board that are selected, or that something selected belongs to.
    pub(crate) fn chosen_parts(&self) -> Vec<u32> {
        let part = |t: &Target| match *t {
            Target::Part(p) => Some(p),
            Target::Item(i) => self.part_of(i),
            Target::Net(_) => None,
        };
        let mut all: Vec<u32> = self.selection.iter().filter_map(part).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Puts another footprint in the place of these. Gives the pads that are missing now, though
    /// something was connected to them.
    fn exchange(&mut self, parts: &[u32], source: &Doc, id: &str) -> Result<Vec<String>, String> {
        let all = &self.board.footprints;
        let old: Vec<NodeId> = parts.iter().map(|&p| all[p as usize].node).collect();
        let joined = |&p: &u32| {
            let f = &all[p as usize];
            let pads = f.pads.iter().filter(|p| p.net != ecad_board::NetId::NONE);
            pads.map(|p| (f.reference().to_owned(), p.number.clone())).collect::<HashSet<_>>()
        };
        let before: HashSet<(String, String)> = parts.iter().flat_map(joined).collect();
        let mut new = Vec::new();
        let label = if parts.len() == 1 { "Change the footprint" } else { "Change footprints" };
        self.change(label, |e| {
            for node in old {
                new.push(e.replace_footprint(node, source, id)?);
            }
            Ok(Some(new.clone()))
        })
        .map_err(|e| format!("This did not work: {e}"))?;
        let now = self.board.footprints.iter().filter(|f| new.contains(&f.node));
        let has: HashSet<(&str, &str)> =
            now.flat_map(|f| numbers(f).into_iter().map(|n| (f.reference(), n))).collect();
        let lost = before.iter().filter(|(r, n)| !has.contains(&(r, n)));
        let mut lost: Vec<String> = lost.map(|(r, n)| format!("{r}.{n}")).collect();
        lost.sort();
        Ok(lost)
    }

    /// Writes into a schematic that these parts have this footprint.
    fn note_footprint(&mut self, parts: &HashSet<String>, id: &str) -> bool {
        let Some(pages) = &self.pages else { return false };
        let design = &pages.design;
        let mut nodes: Vec<(usize, NodeId)> = (design.parts.iter())
            .filter(|p| parts.contains(&p.reference))
            .map(|p| (design.sheets[p.sheet].page, design.symbol(p).node))
            .collect();
        nodes.sort_unstable();
        nodes.dedup();
        let done = self.change_design("Change the footprint", |all, _| {
            for (page, node) in nodes {
                all.page(page).set_field(node, "Footprint", id)?;
            }
            Ok(None)
        });
        done.is_ok()
    }
}

impl App {
    /// Gives the selected parts of a board another footprint, in the schematic as well.
    pub(crate) fn exchange_footprints(&mut self, id: &str) {
        if self.refuses() {
            return;
        }
        let Some(doc) = &mut self.doc else { return };
        let parts = doc.chosen_parts();
        if parts.iter().any(|&p| doc.is_locked(Target::Part(p))) {
            return self.tell("This is locked. Press L to unlock it".to_owned(), true);
        }
        let folder = doc.path.parent().unwrap_or(Path::new("")).to_owned();
        let source = match crate::shelf::libraries(&folder, self.own_parts.as_deref()).footprint(id)
        {
            Ok(f) => f.doc,
            Err(e) => return self.tell(format!("This footprint cannot be read: {e}"), true),
        };
        let names = |components: &[ecad_schematic::Component], board: &Board, parts: &[u32]| {
            let is_one = |n: NodeId| parts.iter().any(|&p| board.footprints[p as usize].node == n);
            let links = ecad_update::links(board, components).into_iter();
            let chosen = links.filter(|l| is_one(l.footprint));
            chosen.map(|l| components[l.component].reference.clone()).collect::<HashSet<_>>()
        };
        let half = self.other.as_mut().map(|o| &mut o.doc).filter(|d| d.is_schematic());
        let known = half.as_ref().map(|h| names(&h.components(), &doc.board, &parts));
        let lost = match doc.exchange(&parts, &source, id) {
            Ok(lost) => lost,
            Err(why) => return self.tell(why, true),
        };
        let mut noted = false;
        if let (Some(half), Some(known)) = (half, known)
            && !known.is_empty()
        {
            noted = half.note_footprint(&known, id);
            // Other uses of the same page have it now as well, though not on the board.
            let components = half.components();
            let differs = |l: &ecad_update::Link| {
                let f = doc.board.footprints.iter().find(|f| f.node == l.footprint);
                f.is_some_and(|f| f.lib_id != components[l.component].footprint)
            };
            self.behind |= ecad_update::links(&doc.board, &components).iter().any(differs);
        }
        self.after_change();
        let name = id.rsplit(':').next().unwrap_or(id);
        let place = if noted { ", in the schematic too" } else { "" };
        match lost.as_slice() {
            [] => self.tell(format!("Now {name}{place}"), false),
            all => {
                let more = if all.len() > 4 { " and more" } else { "" };
                let pads = all[..all.len().min(4)].join(", ");
                let text = format!("{name} has no pad for {pads}{more}. Ctrl Z takes it back");
                self.tell(text, true);
            }
        }
    }
}
