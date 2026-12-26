//! Where a person wants a part: here, at an edge, on the back. Automatic placement works around it.
//! The board and the schematic both keep it, so a board that is made again has it too.

use crate::app::App;
use crate::document::{Document, Target};
use crate::facts::Unit;
use crate::icons::Icon;
use crate::settings::Setting;
use crate::theme;
use crate::ui::Area;
use ecad_arrange::wish::{Spot, wish};
use ecad_arrange::{FIELD, Here, Wish};
use ecad_board::{EditError, Footprint, Layer};
use ecad_geom::MM;
use ecad_sexpr::{Doc, NodeId};
use std::collections::HashMap;

pub(crate) const FREE: &str = "wherever it fits";
pub(crate) const HERE: &str = "here";
pub(crate) const TYPED: &str = "type a place…";
const SPOTS: [(&str, Spot); 5] = [
    ("left edge", Spot::Edge(2, None)),
    ("right edge", Spot::Edge(0, None)),
    ("top edge", Spot::Edge(1, None)),
    ("bottom edge", Spot::Edge(3, None)),
    ("middle", Spot::Middle),
];
const SIDES: [&str; 2] = ["on the front", "on the back"];
/// Shown in the empty field while one types a place.
pub(crate) const HINT: &str = "left edge 12, or at 10 5";
const LABEL: &str = "Say where a part has to be";
/// Width of the sign at a part, and the least size of a part on screen that gets one.
const SIGN: f32 = 14.0;
const SMALLEST: f32 = 12.0;

/// What the schematic got with a version of the board.
pub(crate) struct Noted {
    version: usize,
    label: String,
    all: Vec<Change>,
}

/// Of a field in the schematic.
#[derive(Clone)]
struct Change {
    page: usize,
    symbol: NodeId,
    from: String,
    to: String,
}

/// What one can choose for a part. The last one opens a field.
pub(crate) fn choices(on_board: bool) -> Vec<String> {
    let here = on_board.then_some(HERE);
    let spots = SPOTS.iter().map(|s| s.0);
    let all = [FREE].into_iter().chain(here).chain(spots).chain(SIDES).chain([TYPED]);
    all.map(str::to_owned).collect()
}

/// The choice that stands for a wish.
pub(crate) fn choice_of(text: &str) -> &'static str {
    let Ok(wish) = text.parse::<Wish>() else { return TYPED };
    let spot = |s: Spot| SPOTS.iter().find(|n| n.1 == s).map_or(HERE, |n| n.0);
    match wish {
        Wish { spot: Some(s), .. } => spot(s),
        Wish { side: Some(side), .. } => SIDES[side],
        _ => FREE,
    }
}

/// A wish for people to read.
pub(crate) fn words(text: &str, unit: Unit) -> String {
    let Ok(wish) = text.parse::<Wish>() else { return text.to_owned() };
    let length = |mm: f64| unit.length(mm * f64::from(MM));
    let spot = wish.spot.map(|s| match s {
        Spot::Edge(quarter, along) => {
            let edge = Wish { spot: Some(Spot::Edge(quarter, None)), ..Wish::default() };
            along.map_or(edge.to_string(), |a| format!("{edge}, {}", length(a)))
        }
        Spot::At(x, y) => {
            let x = length(x);
            format!("at {}, {}", x.trim_end_matches(unit.name()).trim_end(), length(y))
        }
        Spot::Middle => "middle".to_owned(),
    });
    let side = match (wish.side, &spot) {
        (Some(0), Some(_)) | (None, _) => None,
        (Some(side), _) => Some(SIDES[side].to_owned()),
    };
    let all: Vec<String> = spot.into_iter().chain(side).collect();
    if all.is_empty() { FREE.to_owned() } else { all.join(", ") }
}

/// What a footprint says about its place.
pub(crate) fn field_of(f: &Footprint) -> &str {
    f.field(FIELD).unwrap_or_default()
}

/// Whether a wish names one place exactly, and not only an edge or a side.
fn is_exact(w: &Wish) -> bool {
    w.turned.is_some() || matches!(w.spot, Some(Spot::At(..) | Spot::Edge(_, Some(_))))
}

/// Takes the field away.
fn remove(doc: &mut Doc, footprint: NodeId) {
    doc.remove_where(footprint, |doc, n| {
        let is_field = doc.head(n) == Some("property");
        is_field && doc.arg(n, 0).is_some_and(|a| doc.text(a) == FIELD)
    });
}

impl Document {
    /// The parts among these that are where they are wanted, with what is wanted.
    fn held(&self, nodes: &[NodeId]) -> Vec<(NodeId, Wish)> {
        if self.is_schematic() {
            return Vec::new();
        }
        let wished = self.board.footprints.iter().filter(|f| nodes.contains(&f.node));
        let wished = wished.filter_map(|f| Some((f, wish(f)?.ok()?)));
        let mut wished = wished.peekable();
        if wished.peek().is_none() {
            return Vec::new();
        }
        let Some(here) = Here::of(&self.board) else { return Vec::new() };
        wished.filter(|(f, w)| here.holds(f, w)).map(|(f, w)| (f.node, w)).collect()
    }

    /// The symbols of these footprints, for which the schematic says something else. A page that is
    /// used several times can't say it, as each time its parts are somewhere else.
    fn symbols_to_tell(&self, board: &Document, all: &[(NodeId, String)]) -> Vec<Change> {
        let Some(pages) = &self.pages else { return Vec::new() };
        let design = &pages.design;
        let components = self.components();
        let mut uses: HashMap<(usize, NodeId), usize> = HashMap::new();
        let place = |p: &ecad_schematic::Part| (design.sheets[p.sheet].page, design.symbol(p).node);
        design.parts.iter().for_each(|p| *uses.entry(place(p)).or_default() += 1);
        let mut out = Vec::new();
        for link in ecad_update::links(&board.board, &components) {
            let Some((_, to)) = all.iter().find(|a| a.0 == link.footprint) else { continue };
            for &p in &components[link.component].parts {
                let part = &design.parts[p];
                let (page, symbol) = place(part);
                let from = design.symbol(part).field(FIELD).unwrap_or_default().to_owned();
                if uses[&(page, symbol)] == 1 && from != *to {
                    out.push(Change { page, symbol, from, to: to.clone() });
                }
            }
        }
        out
    }

    /// Writes into a schematic what the board says now, or said before.
    fn note_places(&mut self, label: &str, all: &[Change], back: bool) {
        let Some(pages) = &self.pages else { return };
        let mut todo = Vec::new();
        for c in all {
            let (from, to) = if back { (&c.to, &c.from) } else { (&c.from, &c.to) };
            let Some((_, page)) = pages.design.pages.get(c.page) else { continue };
            let Some(symbol) = page.symbols.iter().find(|s| s.node == c.symbol) else { continue };
            // Somebody may have said something else meanwhile.
            if symbol.field(FIELD).unwrap_or_default() == from {
                let field = symbol.fields.iter().find(|f| f.name == FIELD).map(|f| f.node);
                todo.push((c.page, c.symbol, field, to));
            }
        }
        if todo.is_empty() {
            return;
        }
        // The board says it in any case, and the schematic can be told again.
        let _ = self.change_design(label, |all, _| {
            for (page, symbol, field, to) in todo {
                let mut e = all.page(page);
                match field.filter(|_| to.is_empty()) {
                    Some(field) => e.delete(&[field])?,
                    None => e.set_field(symbol, FIELD, to)?,
                }
            }
            Ok(None)
        });
    }
}

impl App {
    /// The parts of a board that are selected.
    pub(crate) fn picked(&self) -> Vec<NodeId> {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return Vec::new() };
        let part = |t: &Target| match *t {
            Target::Part(p) => Some(doc.board.footprints[p as usize].node),
            _ => None,
        };
        doc.selection.iter().filter_map(part).collect()
    }

    /// Keeps the selected parts where they are, or lets them go again.
    pub(crate) fn keep_or_free(&mut self) {
        let nodes = self.picked();
        if nodes.is_empty() {
            return self.tell("Select parts first".to_owned(), false);
        }
        let is_kept = self.doc.as_ref().is_some_and(|d| {
            let held = d.held(&nodes);
            held.len() == nodes.len() && held.iter().all(|h| h.1.spot.is_some())
        });
        self.set_place(if is_kept { FREE } else { HERE });
    }

    /// Whether what is selected has a place of its own.
    pub(crate) fn has_place(&self) -> bool {
        let nodes = self.picked();
        let Some(doc) = &self.doc else { return false };
        let is_kept = |f: &&Footprint| wish(f).is_some_and(|w| w.is_ok_and(|w| w.spot.is_some()));
        let own = doc.board.footprints.iter().filter(|f| nodes.contains(&f.node));
        !nodes.is_empty() && own.filter(is_kept).count() == nodes.len()
    }

    /// Takes one of the choices, or a place that was typed. Gives `false` if that cannot be done.
    pub fn set_place(&mut self, new: &str) -> bool {
        if self.refuses() {
            return false;
        }
        let Some(doc) = &self.doc else { return false };
        let new = new.trim();
        let old = |text: &str| text.parse::<Wish>().unwrap_or_default();
        let merged = |text: &str| -> Result<Wish, String> {
            let old = old(text);
            if new == FREE {
                return Ok(Wish::default());
            }
            if let Some(s) = SPOTS.iter().find(|s| s.0 == new) {
                return Ok(Wish { spot: Some(s.1), side: old.side, turned: None });
            }
            match SIDES.iter().position(|s| *s == new) {
                // An exact place is one on a side, too, and the angle looks other from there.
                Some(side) => {
                    let spot = old.spot.filter(|_| !is_exact(&old));
                    Ok(Wish { spot, side: Some(side), turned: None })
                }
                None => new.parse(),
            }
        };
        if doc.is_schematic() {
            let all = doc.selection.iter().map(|t| doc.setting(*t, &Setting::Place, self.unit));
            let mut all: Vec<String> = all.collect();
            all.dedup();
            return match merged(if let [one] = &*all { one } else { "" }) {
                Ok(wish) => self.set_directly(&Setting::Place, &wish.to_string()),
                Err(why) => {
                    self.tell(why, true);
                    false
                }
            };
        }
        let nodes = self.picked();
        let is_here = new.eq_ignore_ascii_case(HERE);
        let here = Here::of(&doc.board);
        if is_here && here.is_none() {
            let text = "The board needs an edge first, as places are measured from it. Press O";
            self.tell(text.to_owned(), true);
            return false;
        }
        let mut all = Vec::new();
        for f in doc.board.footprints.iter().filter(|f| nodes.contains(&f.node)) {
            let wish = match (is_here, &here) {
                (true, Some(here)) => Ok(here.wish(f)),
                _ => merged(field_of(f)),
            };
            match wish {
                Ok(wish) => all.push((f, wish)),
                Err(why) => {
                    self.tell(why, true);
                    return false;
                }
            }
        }
        // What has to go somewhere else for that.
        let is_there = |f: &Footprint, w: &Wish| here.as_ref().is_some_and(|h| h.holds(f, w));
        let has_to_go = all.iter().any(|(f, w)| !is_there(f, w));
        let is_open = ecad_finish::is_open(&doc.board);
        let name = match &*all {
            [(f, _)] => f.reference().to_owned(),
            all => format!("{} parts", all.len()),
        };
        let one = all.len() == 1;
        let wishes = all.iter().map(|(f, w)| (f.node, w.to_string())).collect();
        self.write_places(LABEL, wishes, false);
        let (goes, stays) = if one { ("goes", "stays") } else { ("go", "stay") };
        let text = match new {
            FREE => {
                format!("{name} {goes} wherever {} best", if one { "it fits" } else { "they fit" })
            }
            _ if !has_to_go => {
                format!("{name} {stays} here. Automatic placement works around that")
            }
            _ if is_open => format!("{name} {goes} there when the parts are placed"),
            _ => {
                self.put_there();
                return true;
            }
        };
        self.tell(text, false);
        true
    }

    /// Lets the selected parts go where they are wanted, around all others.
    pub(crate) fn put_there(&mut self) {
        let nodes = self.picked();
        let Some(doc) = &self.doc else { return };
        let mut own = doc.board.footprints.iter().filter(|f| nodes.contains(&f.node));
        if own.any(|f| f.locked) {
            let text = "This is locked, so it stays here. Press Shift L to unlock it";
            return self.tell(text.to_owned(), true);
        }
        self.place_all();
    }

    /// Writes where these footprints have to be, on the board and in the schematic. `along` if this
    /// belongs to the last change.
    fn write_places(&mut self, label: &str, mut all: Vec<(NodeId, String)>, along: bool) {
        let Some(doc) = &mut self.doc else { return };
        let now = |n: NodeId| doc.board.footprints.iter().find(|f| f.node == n).map(field_of);
        all.retain(|(n, to)| now(*n).is_some_and(|now| now != to));
        if all.is_empty() {
            return;
        }
        let put = |e: &mut ecad_board::Edit| -> Result<Option<Vec<NodeId>>, EditError> {
            for (node, to) in &all {
                match to.is_empty() {
                    true => e.change(*node, |doc| remove(doc, *node))?,
                    false => e.set_field(*node, FIELD, to)?,
                }
            }
            Ok(None)
        };
        let done = if along { doc.change_along(label, put) } else { doc.change(label, put) };
        if let Err(e) = done {
            return self.tell(format!("{label} did not work: {e}"), true);
        }
        let version = doc.versions.now();
        self.noted.retain(|n| n.version < version);
        if let Some(half) = self.other.as_mut().map(|o| &mut o.doc) {
            let told = half.symbols_to_tell(doc, &all);
            half.note_places(label, &told, false);
            self.noted.push(Noted { version, label: label.to_owned(), all: told });
        }
        self.after_change();
    }

    /// Which of the parts that are about to be moved by hand have a place of their own.
    pub(crate) fn held(&self, nodes: &[NodeId]) -> Vec<(NodeId, Wish)> {
        self.doc.as_ref().map_or(Vec::new(), |d| d.held(nodes))
    }

    /// A hand counts more than what was said before: parts it moved away have their new place now.
    pub(crate) fn keep_up(&mut self, label: &str, held: Vec<(NodeId, Wish)>) {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        let version = doc.versions.now();
        self.noted.retain(|n| n.version < version);
        if held.is_empty() {
            return;
        }
        let Some(here) = Here::of(&doc.board) else { return };
        let mut all = Vec::new();
        for (node, old) in held {
            let f = doc.board.footprints.iter().find(|f| f.node == node);
            let Some(f) = f.filter(|f| !here.holds(f, &old)) else { continue };
            let new = match old.spot {
                Some(_) => here.wish(f),
                None => Wish { side: Some(usize::from(f.side == Layer::B_CU)), ..Wish::default() },
            };
            all.push((node, new.to_string()));
        }
        let count = all.len();
        self.write_places(label, all, true);
        if count > 0 {
            self.tell("Its new place is kept".to_owned(), false);
        }
    }

    /// After an undo or redo on the board: the schematic goes along.
    pub(crate) fn places_go_along(&mut self, label: &str, back: bool) {
        if self.on_schematic() {
            return;
        }
        let now = self.doc.as_ref().map_or(0, |d| d.versions.now()) + usize::from(back);
        let noted = self.noted.iter().find(|n| n.version == now && n.label == label);
        let Some(all) = noted.map(|n| n.all.clone()) else { return };
        if let Some(half) = self.other.as_mut().map(|o| &mut o.doc) {
            half.note_places(label, &all, back);
        }
    }

    /// Draws a pin at every part that has a place of its own.
    pub(crate) fn place_signs(&mut self, window: Area) {
        if self.on_schematic() || self.shows_live() || self.in_space() {
            return;
        }
        let Some(doc) = self.doc.as_ref() else { return };
        let mut signs = Vec::new();
        for (i, f) in (0..).zip(&doc.board.footprints) {
            let is_seen = (f.side == Layer::B_CU) == self.camera.flipped();
            let is_kept = wish(f).is_some_and(|w| w.is_ok_and(|w| w.spot.is_some()));
            if !is_kept || !is_seen {
                continue;
            }
            let body = self.on_screen(doc.body(i));
            if body.w.max(body.h) >= SMALLEST {
                let x = body.x + body.w / 2.0;
                signs.push(Area::new(x - SIGN / 2.0, body.y - SIGN / 2.0, SIGN, SIGN));
            }
        }
        let design = self.rooms(window).design;
        for sign in signs {
            self.ui.clipped(design, |ui| {
                let disc = Area::new(sign.x - 2.0, sign.y - 2.0, SIGN + 4.0, SIGN + 4.0);
                ui.fill(disc, SIGN / 2.0 + 2.0, theme::PANEL);
                ui.icon(sign, Icon::Pin, SIGN, theme::TEXT);
            });
        }
    }
}
