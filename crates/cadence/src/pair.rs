//! Schematics of Capture and boards of Allegro that belong together. Neither file names the other,
//! so what both call their parts and nets has to tell.

use crate::allegro::blocks::Block;
use crate::allegro::file::{File, Role};
use crate::capture::{Design, Scope};
use ecad_import::{Import, Level, Report, join};
use std::collections::{BTreeSet, HashMap};

/// What the parts and nets of a design are called, in capital letters.
#[derive(Clone, Debug, Default)]
pub struct Names {
    is_board: bool,
    parts: BTreeSet<String>,
    nets: BTreeSet<String>,
}

fn large(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_uppercase())
}

impl Names {
    /// The names in a schematic or a board. `None` if the file is something else.
    pub fn read(data: &[u8]) -> Option<Names> {
        if let Some(design) = crate::open(data) {
            return design.settings.design.then(|| Names::of_design(&design));
        }
        if !crate::allegro::is_one(data) {
            return None;
        }
        File::read(data).filter(|f| f.head.role != Role::Footprint).map(|f| Names::of_board(&f))
    }

    fn of_board(file: &File) -> Names {
        let mut out = Names { is_board: true, ..Names::default() };
        for (_, b) in file.all() {
            match b {
                Block::Instance(i) => out.parts.extend(large(file.string(i.reference))),
                Block::Net(n) => out.nets.extend(large(file.string(n.name))),
                _ => {}
            }
        }
        out
    }

    fn of_design(design: &Design) -> Names {
        let mut out = Names::default();
        out.add(&design.scope);
        if out.parts.is_empty() {
            let parts = design.folders.iter().flat_map(|f| &f.pages).flat_map(|p| &p.parts);
            out.parts.extend(parts.filter_map(|p| large(&p.reference)));
        }
        out
    }

    fn add(&mut self, scope: &Scope) {
        self.parts.extend(scope.parts.values().filter_map(|u| large(&u.reference)));
        self.nets.extend(scope.nets.values().filter_map(|n| large(n)));
        scope.blocks.iter().for_each(|b| self.add(&b.2));
    }

    pub fn is_board(&self) -> bool {
        self.is_board
    }

    /// How much is the same if these are the schematic and the board of one design. `is_named` if
    /// their files have the same name.
    pub fn likeness(&self, other: &Names, is_named: bool) -> Option<f64> {
        // Any two designs have an R1 and a net GND, so much has to be the same.
        let share = |a: &BTreeSet<String>, b: &BTreeSet<String>| {
            a.intersection(b).count() as f64 / a.len().max(b.len()).max(1) as f64
        };
        let (parts, nets) = (share(&self.parts, &other.parts), share(&self.nets, &other.nets));
        let is_same = if is_named { parts > 0.5 } else { parts > 0.7 && nets > 0.5 };
        (self.is_board != other.is_board && is_same).then_some(parts + nets)
    }
}

/// Adds the board to the schematic it was made of.
pub fn add(out: &mut Import, board: Import) {
    let Some(schematic) = out.schematic.as_mut() else { return };
    out.report.append(board.report);
    let Some(mut own) = board.board else { return };
    let mut report = Report::default();

    let links: HashMap<String, String> = own
        .footprints
        .iter()
        .filter_map(|f| Some((large(f.reference())?, format!("{}:{}", f.library, f.name))))
        .collect();
    for u in schematic.uses() {
        for i in 0..schematic.pages[u.page].parts.len() {
            let part = &schematic.pages[u.page].parts[i];
            let link = large(schematic.reference(part, &u.path)).and_then(|r| links.get(&r));
            let part = &mut schematic.pages[u.page].parts[i];
            let field = part.fields.iter_mut().find(|f| f.name == "Footprint");
            if let (Some(link), Some(field)) = (link, field) {
                field.value.clone_from(link);
            }
        }
    }

    out.rules = board.rules;
    match (out.circuit(), &out.schematic) {
        (Ok(circuit), Some(schematic)) => {
            let old = own.nets.clone();
            let places = schematic.places(own.footprints.iter().map(|f| f.reference()));
            let joined = join(&circuit, schematic, &mut own, &places, &mut report);
            let new = old.into_iter().zip(joined.nets.iter().map(|n| own.nets[*n].clone()));
            out.rules.rename_nets(&new.collect());
        }
        (Err(e), _) => {
            let text = "The board and the schematic could not be compared";
            report.item(Level::Lost, text, e);
        }
        _ => {}
    }
    out.source = "OrCAD".to_owned();
    out.board = Some(own);
    out.models.extend(board.models);
    out.severities.extend(board.severities);
    out.report.append(report);
}
