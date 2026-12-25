//! A library of another program.

use crate::board::{Board, Footprint, Layer, Text};
use crate::schematic::{HAlign, Symbol, SymbolThing, VAlign};
use crate::write::{footprint_docs, library_name, symbol_doc};
use crate::{Level, Models, Report, motion};
use ecad_geom::{Pt, Rect, pt};
use ecad_sexpr::Doc;

/// Symbols and footprints that belong to no design.
#[derive(Clone, Debug, Default)]
pub struct Library {
    /// The program it comes from.
    pub source: String,
    /// A symbol names its footprint without a library.
    pub symbols: Vec<Symbol>,
    /// The footprints. The board is only there for its layers.
    pub board: Board,
    pub models: Models,
    pub report: Report,
}

impl Library {
    /// Adds the footprints of a board that was made of a library. Those with a name that is there
    /// already get another one, unless they are the same.
    pub fn add_footprints(&mut self, board: Board, models: Models) {
        let names: Vec<(String, String)> = models
            .into_files()
            .into_iter()
            .map(|(name, content)| (name.clone(), self.models.add(&name, content)))
            .collect();
        let mut new = board.footprints;
        for f in &mut new {
            for m in &mut f.models {
                if let Some((_, ours)) = names.iter().find(|(n, _)| *n == m.file) {
                    m.file.clone_from(ours);
                }
            }
        }
        if self.board.footprints.is_empty() {
            self.board = Board { footprints: new, ..Board { footprints: Vec::new(), ..board } };
            return;
        }
        for mut f in new {
            let there = |name: &str| {
                self.board.footprints.iter().find(|o| o.name.eq_ignore_ascii_case(name))
            };
            if there(&f.name).is_some_and(|o| *o == f) {
                continue;
            }
            if there(&f.name).is_some() {
                let free = (2..).map(|i| format!("{}_{i}", f.name)).find(|n| there(n).is_none());
                let text = "Several footprints have the same name, so some got another one";
                let free = free.unwrap_or_default();
                self.report.item(Level::Changed, text, free.as_str());
                f.name = free;
            }
            self.board.footprints.push(f);
        }
    }

    /// The symbols by their names in KiCad's way of writing them, each in a library of its own.
    pub fn symbol_docs(&self) -> Vec<(String, Doc)> {
        self.symbols.iter().map(|s| (library_name(&s.name), symbol_doc(s))).collect()
    }

    /// The footprints by their names. They name their 3D models without a folder.
    pub fn footprint_docs(&self) -> Vec<(String, Doc)> {
        footprint_docs(&self.board)
    }
}

/// How far these texts are from the footprint, to the middle of their letters.
const GAP: i32 = 1_000_000;

impl Symbol {
    /// The space its lines and pins take.
    pub fn bounds(&self) -> Rect {
        let mut around = Rect::EMPTY;
        for i in &self.items {
            let own = match &i.thing {
                SymbolThing::Pin(p) => Rect::of([p.at, p.at + p.way.point(p.length)]),
                SymbolThing::Text(t) => Rect::of([t.at]),
                SymbolThing::Box(b) => Rect::of([b.at, b.at + b.size]),
                SymbolThing::Figure(f) => f.shape.bounds(),
            };
            around = around.union(own);
        }
        if around.is_empty() { Rect::of([Pt::default()]) } else { around }
    }

    /// Puts fields that are nowhere near the symbol next to it. They may only be `off` by so much.
    pub fn bring_texts(&mut self, off: Pt) {
        let around = self.bounds();
        let near = around.grown(FAR);
        let mut above = around.min.y;
        let mut below = around.max.y;
        for f in self.fields.iter_mut().filter(|f| !near.contains(f.at)) {
            if near.contains(f.at - off) {
                f.at = f.at - off;
                continue;
            }
            f.vertical = false;
            (f.style.h_align, f.style.v_align) = (HAlign::Left, VAlign::Bottom);
            let step = f.style.size.y / 2 * 3;
            if f.name == "Reference" {
                f.at = pt(around.min.x, above - GAP);
                above -= step;
            } else {
                below += step;
                f.at = pt(around.min.x, below + GAP);
            }
        }
    }
}

/// Texts of a symbol that are further away than this are not where anybody wants them.
const FAR: i32 = 60_000_000;

impl Footprint {
    /// Shows the reference above the footprint and the value below it, if they have no place yet.
    pub fn place_texts(&mut self) {
        let mut around = Rect::EMPTY;
        for p in &self.pads {
            let hole = p.hole.map_or(0, |h| h.size.x.max(h.size.y) / 2);
            around = around.union(Rect::of([p.position]).grown(hole));
            for l in [Layer::F_CU, Layer::B_CU] {
                let area = p.area_on(l);
                if !area.is_empty() {
                    around = around.union(area.bounds());
                }
            }
        }
        for d in &self.drawings {
            around = around.union(motion::bounds(&d.geometry).grown(d.width / 2));
        }
        if around.is_empty() {
            around = Rect::of([Pt::default()]);
        }
        let middle = ((around.min.x as i64 + around.max.x as i64) / 2) as i32;
        for (i, layer) in [Layer::F_SILK, Layer::F_FAB].into_iter().enumerate() {
            let Some(field) = self.fields.get_mut(i).filter(|f| !f.text.visible) else { continue };
            let y = if i == 0 { around.min.y - GAP } else { around.max.y + GAP };
            field.text = Text {
                keep_upright: true,
                ..Text::new(field.text.text.as_str(), pt(middle, y), layer)
            };
        }
    }
}
