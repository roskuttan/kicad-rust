//! A library of another program.

use crate::board::{Board, Footprint, Layer, Text};
use crate::motion::Sides;
use crate::schematic::{Field, HAlign, Part, Power, Symbol, SymbolThing, VAlign};
use crate::write::{footprint_docs, library_name, symbol_doc};
use crate::{Import, Level, Models, Report, motion};
use ecad_geom::{Pt, Rect, pt};
use ecad_sexpr::Doc;
use std::collections::{BTreeMap, HashMap, HashSet};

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
    /// Gives the name that each of them has here.
    pub fn add_footprints(&mut self, mut board: Board, models: Models) -> Vec<String> {
        let names: Vec<(String, String)> = models
            .into_files()
            .into_iter()
            .map(|(name, content)| (name.clone(), self.models.add(&name, content)))
            .collect();
        let new = std::mem::take(&mut board.footprints);
        if self.board.footprints.is_empty() {
            self.board = board;
        }
        let mut out = Vec::new();
        for mut f in new {
            for m in &mut f.models {
                if let Some((_, ours)) = names.iter().find(|(n, _)| *n == m.file) {
                    m.file.clone_from(ours);
                }
            }
            let there = |name: &str| {
                self.board.footprints.iter().find(|o| o.name.eq_ignore_ascii_case(name))
            };
            if there(&f.name).is_some_and(|o| *o == f) {
                out.push(f.name);
                continue;
            }
            if there(&f.name).is_some() {
                let free = (2..).map(|i| format!("{}_{i}", f.name)).find(|n| there(n).is_none());
                let text = "Several footprints have the same name, so some got another one";
                let free = free.unwrap_or_default();
                self.report.item(Level::Changed, text, free.as_str());
                f.name = free;
            }
            out.push(f.name.clone());
            self.board.footprints.push(f);
        }
        out
    }

    /// Adds the parts of another library. Symbols get another name if theirs is there already.
    pub fn add(&mut self, other: Library) {
        let Library { symbols, board, models, report, .. } = other;
        let before: Vec<String> = board.footprints.iter().map(|f| f.name.clone()).collect();
        let after = self.add_footprints(board, models);
        let names: HashMap<String, String> = before.into_iter().zip(after).collect();
        for mut s in symbols {
            for f in s.fields.iter_mut().filter(|f| f.name == "Footprint") {
                if let Some(new) = names.get(&f.value) {
                    f.value.clone_from(new);
                }
            }
            let there =
                |name: &str| self.symbols.iter().find(|o| o.name.eq_ignore_ascii_case(name));
            if there(&s.name).is_some_and(|o| *o == s) {
                continue;
            }
            if there(&s.name).is_some() {
                let free = (2..).map(|i| format!("{}_{i}", s.name)).find(|n| there(n).is_none());
                s.name = free.unwrap_or_default();
            }
            self.symbols.push(s);
        }
        self.report.append(report);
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

impl Import {
    /// The parts of a design: every footprint once, and every symbol once for each footprint it is
    /// used with.
    pub fn into_library(self) -> Library {
        let mut out = Library { source: self.source, ..Library::default() };
        let mut names: HashMap<String, String> = HashMap::new();
        for mut board in self.board.into_iter().chain(self.footprints) {
            let sides = Sides::of(&board);
            let all: Vec<Footprint> = std::mem::take(&mut board.templates)
                .into_iter()
                .chain(std::mem::take(&mut board.footprints))
                // Holes and pads of the board itself are no parts.
                .filter(|f| !(f.board_only && f.not_in_bom) && !f.pads.is_empty())
                .collect();
            for f in all {
                let link = format!("{}:{}", f.library, f.name);
                if names.contains_key(&link) {
                    continue;
                }
                let mut own = f.for_library(&sides);
                own.library.clear();
                own.key.clone_from(&own.name);
                (own.sheet_name, own.sheet_file) = Default::default();
                (own.filters, own.units, own.classes) = Default::default();
                (own.board_only, own.not_fitted) = (false, false);
                for p in &mut own.pads {
                    p.net = 0;
                    (p.pin_name, p.pin_kind) = Default::default();
                }
                let one = Board {
                    footprints: vec![own],
                    layers: board.layers.clone(),
                    nets: vec![String::new()],
                    precision: board.precision,
                    ..Board::default()
                };
                let name = out.add_footprints(one, Models::default()).pop();
                names.insert(link, name.unwrap_or_default());
            }
        }
        for (name, content) in self.models {
            out.models.add(&name, content);
        }
        let Some(s) = self.schematic else { return out };
        let mut uses: BTreeMap<(usize, &str), Vec<&Part>> = BTreeMap::new();
        for p in s.pages.iter().flat_map(|p| &p.parts) {
            if s.symbols[p.symbol].power == Power::No {
                uses.entry((p.symbol, p.field("Footprint"))).or_default().push(p);
            }
        }
        // Parts that are on no board say less about a symbol than the others.
        let linked: HashSet<usize> =
            uses.keys().filter(|(_, link)| names.contains_key(*link)).map(|(s, _)| *s).collect();
        uses.retain(|(s, link), _| names.contains_key(*link) || !linked.contains(s));
        let mut taken = HashSet::new();
        for ((symbol, link), parts) in &uses {
            let mut own = s.symbols[*symbol].clone();
            let footprint = names.get(*link).cloned().unwrap_or_default();
            let several = uses.keys().filter(|(other, _)| other == symbol).count() > 1;
            if several && !footprint.is_empty() {
                own.name = format!("{} {footprint}", own.name);
            }
            let first = own.name.clone();
            for i in 2.. {
                if taken.insert(own.name.to_lowercase()) {
                    break;
                }
                own.name = format!("{first}_{i}");
            }
            own.not_in_bom = parts.iter().all(|p| p.not_in_bom);
            own.not_on_board = parts.iter().all(|p| p.not_on_board);
            // What all of them say is a part of the symbol.
            for f in parts[0].fields.iter().filter(|f| f.name != "Reference") {
                let same = parts.iter().all(|p| p.field(&f.name) == f.value);
                let value = match f.name.as_str() {
                    "Footprint" => footprint.clone(),
                    "Value" if !same => first.clone(),
                    _ if !same => continue,
                    _ => f.value.clone(),
                };
                match own.fields.iter_mut().find(|o| o.name == f.name) {
                    Some(o) => o.value = value,
                    None => own.fields.push(Field {
                        name: f.name.clone(),
                        value,
                        hidden: true,
                        ..Field::default()
                    }),
                }
            }
            out.symbols.push(own);
        }
        out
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
