//! Footprints for all parts that have none, without asking for each of them.

use crate::app::App;
use crate::shelf::{self, Fit};
use ecad_schematic::Audience;
use ecad_sexpr::NodeId;
use std::collections::HashMap;
use std::path::Path;

impl App {
    /// Gives every part without a footprint the one that is usual for it: what parts like it have
    /// here already, or a size that can be bought everywhere and soldered by hand.
    pub(crate) fn usual_footprints(&mut self) {
        let Some(doc) = self.doc.as_ref().filter(|d| d.is_schematic()) else { return };
        let folder = doc.path.parent().map(Path::to_owned).unwrap_or_default();
        self.cancel_move();
        self.shelves.want(&folder, true, &self.compute, &self.wake);
        self.usual = true;
        self.give_usual();
    }

    /// Goes on with that once the libraries have been read.
    pub(crate) fn give_usual(&mut self) {
        if !self.usual {
            return;
        }
        let Some(shelf) = self.shelves.footprint_shelf() else { return };
        self.usual = false;
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let design = &pages.design;
        let used = shelf.named(&shelf::footprints(design, None));
        let mut chosen: HashMap<&str, Option<String>> = HashMap::new();
        let mut given: Vec<(usize, NodeId, String)> = Vec::new();
        let mut open: Vec<String> = Vec::new();
        let mut count = 0;
        for c in design.components(&pages.nets, Audience::Board) {
            if c.dnp || !c.footprint.is_empty() {
                continue;
            }
            let part = &design.parts[c.part];
            let symbol = design.symbol(part);
            let page = design.sheets[part.sheet].page;
            let footprint = chosen.entry(&symbol.lib_id).or_insert_with(|| {
                let fit = Fit::new(design, page, &[symbol.node]);
                let best = shelf.find_footprints(&used, "", &fit).into_iter().next()?;
                let known = shelf.known(&used, best.at);
                fit.is_sure(known).then(|| known.id.clone())
            });
            let Some(footprint) = footprint else {
                open.push(c.reference.clone());
                continue;
            };
            count += 1;
            for &p in &c.parts {
                let part = &design.parts[p];
                let page = design.sheets[part.sheet].page;
                given.push((page, design.symbol(part).node, footprint.clone()));
            }
        }
        // One symbol can stand for parts on several sheets.
        given.sort_by_key(|g| (g.0, g.1));
        given.dedup_by_key(|g| (g.0, g.1));
        if !given.is_empty() {
            self.change_design("Choose footprints", |all, _| {
                for (page, node, footprint) in given {
                    all.page(page).set_field(node, "Footprint", &footprint)?;
                }
                Ok(None)
            });
        }
        let parts = |n: usize| if n == 1 { "1 part has".into() } else { format!("{n} parts have") };
        let mut says = match (count, open.is_empty()) {
            (0, true) => "Every part has a footprint already".to_owned(),
            (0, false) => String::new(),
            (n, _) => format!("{} a footprint now. Ctrl Z takes it back", parts(n)),
        };
        if !open.is_empty() {
            let more = if open.len() > 4 { " and others" } else { "" };
            open.truncate(4);
            let gap = if says.is_empty() { "" } else { ". " };
            says += &format!("{gap}Choose one yourself for {}{more}", open.join(", "));
        }
        self.tell(says, false);
    }
}
