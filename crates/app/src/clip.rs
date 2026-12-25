//! Copying what is selected and putting it somewhere else: on this design, in another window, or
//! in KiCad. The clipboard holds text as KiCad writes it.

use crate::app::{App, Request};
use crate::change::{Kept, middle, nearest};
use crate::document::{Document, Target};
use ecad_board::Board;
use ecad_geom::{Pt, Rect, pt};
use ecad_schematic::{Page, Renumber};
use ecad_sexpr::NodeId;
use std::collections::HashSet;

/// What was copied or pasted on a page or board. The next copy goes beside it, not on top.
#[derive(Default)]
pub(crate) struct Laid {
    page: usize,
    nodes: Vec<Vec<NodeId>>,
}

/// Things from the clipboard.
enum Clip {
    Board(Box<Board>),
    Page(Box<Page>),
}

fn read(text: &str) -> Option<Clip> {
    let text = text.trim_start();
    let starts = |words: &[&str]| words.iter().any(|w| text.starts_with(w));
    if starts(&["(kicad_pcb"]) {
        let board = Board::parse(text).ok()?;
        let has_some = !board.footprints.is_empty() || !ecad_scene::build(&board).items.is_empty();
        return has_some.then_some(Clip::Board(Box::new(board)));
    }
    // Any other text can be on the clipboard, too.
    if !starts(&["(kicad_sch", "(lib_symbols", "(symbol", "(wire", "(bus", "(junction"])
        && !starts(&["(label", "(global_label", "(hierarchical_label", "(no_connect", "(text"])
        && !starts(&["(polyline", "(rectangle", "(circle", "(arc", "(image", "(netclass_flag"])
    {
        return None;
    }
    let page = Page::from_excerpt(text).ok()?;
    (!span(&page).is_empty()).then(|| Clip::Page(Box::new(page)))
}

/// The box around what is on a page, without texts of parts.
fn span(p: &Page) -> Rect {
    let mut all: Vec<Pt> = p.symbols.iter().map(|s| s.at).collect();
    all.extend(p.lines.iter().flat_map(|l| [l.from, l.to]));
    all.extend(p.bus_entries.iter().flat_map(|l| [l.from, l.to]));
    all.extend(p.junctions.iter().chain(&p.no_connects).map(|m| m.at));
    all.extend(p.labels.iter().map(|l| l.at));
    all.extend(p.directives.iter().map(|l| l.at));
    if all.is_empty() {
        // Only drawings.
        return match p.drawings.is_empty() && p.others.is_empty() {
            true => Rect::EMPTY,
            false => Rect::of([pt(0, 0)]),
        };
    }
    Rect::of(all)
}

impl Document {
    fn page_shown(&self) -> usize {
        self.pages.as_ref().map_or(0, |p| p.design.sheets[p.sheet].page)
    }

    /// The boxes of what was copied and pasted here, as far as it is still there.
    fn laid(&self) -> Vec<Rect> {
        if self.laid.page != self.page_shown() {
            return Vec::new();
        }
        let place = |nodes: &Vec<NodeId>| self.bounds_of(&self.those(nodes));
        self.laid.nodes.iter().map(place).filter(|r| !r.is_empty()).collect()
    }

    fn those(&self, nodes: &[NodeId]) -> Vec<Target> {
        match self.is_schematic() {
            true => self.nodes_on_page(nodes),
            false => self.found(&nodes.iter().map(|n| Kept::Node(*n)).collect::<Vec<_>>()),
        }
    }
}

impl App {
    /// Puts the selection on the clipboard. Says whether there was anything.
    pub(crate) fn copy(&mut self) -> bool {
        let Some(doc) = self.doc.as_mut().filter(|_| !self.at_start) else { return false };
        let mut problem = "Select something first";
        let (nodes, text) = if let Some(pages) = &doc.pages {
            let mut nodes = doc.wiring(&doc.selection);
            nodes.extend(doc.editable_on_page(&doc.selection, true).nodes);
            let all = nodes.len();
            let sheets = &pages.page().sheets;
            nodes.retain(|n| !sheets.iter().any(|s| s.node == *n));
            if nodes.len() < all {
                problem = "A sheet cannot be copied. Ctrl D uses its page once more";
            }
            let text = (!nodes.is_empty()).then(|| pages.design.excerpt(pages.sheet, &nodes));
            (nodes, text)
        } else {
            let mut nodes = doc.routes(&doc.selection);
            nodes.extend(doc.editable(&doc.selection, true).nodes);
            let text = (!nodes.is_empty()).then(|| doc.board.excerpt(&nodes));
            (nodes, text)
        };
        let Some(text) = text else {
            self.tell(problem.to_owned(), false);
            return false;
        };
        doc.laid = Laid { page: doc.page_shown(), nodes: vec![nodes] };
        self.requests.push(Request::Copy(text));
        let keys = self.keys_for(crate::app::Command::Paste);
        self.tell(format!("Copied. {keys} puts it where the pointer is"), false);
        true
    }

    pub(crate) fn cut(&mut self) {
        if self.copy() {
            self.delete();
            let keys = self.keys_for(crate::app::Command::Paste);
            self.tell(format!("Cut out. {keys} puts it where the pointer is"), false);
        }
    }

    /// Puts what is on the clipboard at the pointer, or in the middle of what is seen.
    pub(crate) fn paste(&mut self, text: &str) {
        let Some(doc) = self.doc.as_ref().filter(|_| !self.at_start) else { return };
        let is_page = doc.is_schematic();
        let clip = match (read(text), is_page) {
            (Some(Clip::Board(_)), true) => {
                return self.tell("This is from a board. Go to a board to paste it".into(), false);
            }
            (Some(Clip::Page(_)), false) => {
                let text = "This is from a schematic. Go to a schematic to paste it";
                return self.tell(text.to_owned(), false);
            }
            (Some(clip), _) => clip,
            (None, _) => {
                let text = "Nothing to paste. Copy parts, wires or tracks first";
                return self.tell(text.to_owned(), false);
            }
        };
        let (bounds, anchor) = match &clip {
            Clip::Page(p) => {
                let r = span(p);
                (r, r.min)
            }
            Clip::Board(b) => {
                let r = ecad_scene::build(b).bounds;
                let part = b.footprints.first().map(|f| f.transform.translate);
                (r, part.or(b.tracks.first().map(|t| t.start)).unwrap_or(r.min))
            }
        };
        let step = self.snap_step();
        let at = match self.pointer.filter(|_| !self.over_ui()) {
            Some(p) => self.board_point(p),
            None => {
                let (o, s) = (self.insets(), self.camera.size());
                let mid = [(o[0] + s[0] - o[2]) / 2.0, (o[1] + s[1] - o[3]) / 2.0];
                self.board_point(mid)
            }
        };
        let to = at - middle(bounds);
        // Things of a page are on its grid already, and what is on a board should be afterwards.
        let on_grid = |from: i32, by: i32| match is_page {
            true => nearest(by as f64, step),
            false => nearest(from as f64 + by as f64, step) - from,
        };
        let mut by = pt(on_grid(anchor.x, to.x), on_grid(anchor.y, to.y));
        // Never on top of what it was copied from.
        let room = nearest(if is_page { 5_080_000.0 } else { 1_000_000.0 }, step);
        let mut laid = doc.laid();
        laid.sort_by_key(|r| r.min.x);
        for r in &laid {
            let new = Rect { min: bounds.min + by, max: bounds.max + by };
            if new.touches(r) {
                let past = r.max.x as f64 - new.min.x as f64 + room as f64;
                by.x = by.x.saturating_add(((past / step).ceil() * step) as i32);
            }
        }
        let (mut nodes, mut left_out) = (Vec::new(), 0);
        match clip {
            Clip::Page(page) => self.change_design("Paste", |all, here| {
                let design = all.refresh();
                let shown = design.sheets.iter().filter(|s| s.page == here).count();
                let taken: HashSet<String> =
                    design.parts.iter().map(|p| p.reference.clone()).collect();
                let mut e = all.page(here);
                nodes = e.paste(&page)?;
                e.translate(&nodes, by)?;
                // The name that a part brings stays if nothing else here has it.
                let design = all.refresh();
                let again: Vec<NodeId> = design
                    .parts
                    .iter()
                    .filter(|p| design.sheets[p.sheet].page == here)
                    .filter(|p| shown > 1 || taken.contains(&p.reference))
                    .map(|p| design.symbol(p).node)
                    .filter(|n| nodes.contains(n))
                    .collect();
                all.number_symbols(here, &again, Renumber::Copies)?;
                all.page(here).tidy()?;
                Ok(Some(nodes.clone()))
            }),
            Clip::Board(board) => self.change("Paste", |e| {
                let pasted = e.paste(&board)?;
                e.translate(&pasted.nodes, by)?;
                e.number_copies(&pasted.nodes)?;
                (nodes, left_out) = (pasted.nodes, pasted.left_out);
                Ok(Some(nodes.clone()))
            }),
        }
        let Some(doc) = self.doc.as_mut().filter(|_| !nodes.is_empty()) else {
            if left_out > 0 {
                let text = "This board has none of the layers that this is on";
                self.tell(text.to_owned(), false);
            }
            return;
        };
        let page = doc.page_shown();
        if doc.laid.page != page {
            doc.laid = Laid { page, nodes: Vec::new() };
        }
        doc.laid.nodes.push(nodes);
        let new = doc.bounds_of(&doc.selection);
        let seen = Rect::of([self.board_point([0.0, 0.0]), self.board_point(self.camera.size())]);
        if !new.touches(&seen) {
            self.zoom_to_selection();
        }
        let keys = self.keys_for(crate::app::Command::Move);
        let text = match left_out {
            0 => format!("Pasted. {keys} moves it"),
            1 => "Pasted, but for one thing on a layer that this board does not have".to_owned(),
            n => format!("Pasted, but for {n} things on layers that this board does not have"),
        };
        self.tell(text, false);
    }
}
