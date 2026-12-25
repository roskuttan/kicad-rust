//! Drill files in the Gerber format, and files for how vias are closed.

use super::attribute::{Function, Meta, Owner};
use super::writer::Writer;
use super::{aperture::Kind, header};
use crate::drill::{From, Hole, Run, Span, SpanKind, Use, pair_name, spans};
use crate::{File, Job};
use ecad_board::{Board, Layer, Via};
use ecad_geom::{Nm, Pt, pt};
use ecad_sexpr::NodeId;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct GerberDrillOptions {
    /// What becomes 0, 0 in the files.
    pub origin: Pt,
    /// Also lists the vias that solder mask covers.
    pub tenting: bool,
}

/// What can be done to a via, on the whole or on one side.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Closing {
    Filling,
    Capping,
    Covering(Side),
    Plugging(Side),
    Tenting(Side),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Front,
    Back,
}

impl Side {
    fn word(self) -> &'static str {
        if self == Side::Front { "front" } else { "back" }
    }

    fn layer(self) -> Layer {
        if self == Side::Front { Layer::F_CU } else { Layer::B_CU }
    }
}

/// Plated and unplated holes are always in different files. There is none without holes.
pub fn gerber_drills(job: &Job, options: &GerberDrillOptions) -> Vec<File> {
    let board = job.board;
    let mut files = Vec::new();
    let mut all_vias: Vec<&Via> = Vec::new();
    let close = |files: &mut Vec<File>, closing: Closing, vias: &[&Via], between: &str| {
        let holes: Vec<_> = vias.iter().filter(|v| closing.is_done(board, v)).collect();
        if holes.is_empty() {
            return;
        }
        let mut w = Writer::new(options.origin);
        for v in holes {
            let size = closing.size(v);
            let meta = Meta::of(closing.function());
            w.flash(v.position, Kind::Circle, pt(size, size), 0, 0.0, &meta);
        }
        let (kind, side) = closing.words();
        let place = side.map_or(between, |s| s.word());
        let what = match side {
            Some(Side::Front) => format!("Other,{kind}-Front"),
            Some(Side::Back) => format!("Other,{kind}-Back"),
            None => format!("Other,{kind}"),
        };
        files.push(File {
            name: format!("{}-{}-{place}.gbr", job.name, kind.to_lowercase()),
            text: w.finish(header(job, &what, "Positive")),
        });
    };
    for span in spans(board).into_iter().chain([Span::through(SpanKind::Bare)]) {
        let run = Run::new(board, span);
        if run.holes.is_empty() {
            continue;
        }
        files.push(drills(job, options, &run));
        if span.kind == SpanKind::Plated {
            let vias: Vec<&Via> = run.holes.iter().filter_map(via_of).collect();
            let between = pair_name(span.pair());
            close(&mut files, Closing::Filling, &vias, &between);
            close(&mut files, Closing::Capping, &vias, &between);
            all_vias.extend(vias);
        }
    }
    for closing in [Closing::Covering, Closing::Plugging, Closing::Tenting] {
        for side in [Side::Back, Side::Front] {
            let closing = closing(side);
            if options.tenting || closing != Closing::Tenting(side) {
                close(&mut files, closing, &all_vias, "");
            }
        }
    }
    files
}

fn via_of<'a>(hole: &Hole<'a>) -> Option<&'a Via> {
    match hole.from {
        From::Via(v) => Some(v),
        From::Pad { .. } => None,
    }
}

fn drills(job: &Job, options: &GerberDrillOptions, run: &Run) -> File {
    let board = job.board;
    let mut w = Writer::new(options.origin);
    for h in &run.holes {
        let function = match h.usage {
            Use::Via | Use::BuriedVia => Function::ViaDrill,
            Use::ViaBackdrill | Use::PadBackdrill => Function::BackDrill,
            Use::Castellated => Function::CastellatedDrill,
            Use::PressFit => Function::PressFitDrill,
            Use::Pad if h.slot => Function::PadSlot,
            Use::Pad => Function::PadDrill,
            Use::Mechanical if h.slot => Function::MechanicalSlot,
            Use::Mechanical => Function::MechanicalDrill,
        };
        let part = match h.from {
            From::Via(_) => {
                w.forget_owner();
                None
            }
            From::Pad { footprint, .. } => Some(board.footprints[footprint].reference()),
        };
        let meta = Meta { function, owner: Owner { part, ..Owner::default() } };
        let diameter = h.diameter();
        if !h.slot {
            w.flash(h.at, Kind::Circle, pt(diameter, diameter), 0, 0.0, &meta);
        } else if diameter > 0 {
            let (a, b) = h.ends();
            w.segment(b, a, diameter, &meta);
        }
    }
    let has = |slot| run.holes.iter().any(|h| h.slot == slot);
    let work = match (has(false), has(true)) {
        (true, true) => "Mixed",
        (false, true) => "Rout",
        _ => "Drill",
    };
    let function = format!("{},{work}", run.span.function(board));
    File {
        name: format!("{}{}-drl.gbr", job.name, run.span.suffix(board)),
        text: w.finish(header(job, &function, "Positive")),
    }
}

impl Closing {
    fn words(self) -> (&'static str, Option<Side>) {
        match self {
            Closing::Filling => ("Filling", None),
            Closing::Capping => ("Capping", None),
            Closing::Covering(side) => ("Covering", Some(side)),
            Closing::Plugging(side) => ("Plugging", Some(side)),
            Closing::Tenting(side) => ("Tenting", Some(side)),
        }
    }

    fn function(self) -> Function {
        match self {
            Closing::Filling => Function::Filling,
            Closing::Capping => Function::Capping,
            Closing::Covering(_) => Function::Covering,
            Closing::Plugging(_) => Function::Plugging,
            Closing::Tenting(_) => Function::Tenting,
        }
    }

    /// The hole, or the whole via if it is covered.
    fn size(self, v: &Via) -> Nm {
        match self {
            Closing::Covering(side) | Closing::Tenting(side) => v.size_on(side.layer()),
            _ => v.drill,
        }
    }

    fn is_done(self, board: &Board, v: &Via) -> bool {
        let doc = &board.doc;
        let flag = |parent: NodeId, side: Option<Side>| {
            let name = self.words().0.to_lowercase();
            let n = doc.find(parent, &name)?;
            let n = side.map_or(Some(n), |s| doc.find(n, s.word()))?;
            match doc.arg(n, 0).map(|a| doc.raw(a))? {
                "yes" | "true" => Some(true),
                "no" | "false" => Some(false),
                _ => None,
            }
        };
        let (_, side) = self.words();
        let end = side.map(|s| if s == Side::Front { v.top } else { v.bottom });
        if end != side.map(Side::layer) {
            return false;
        }
        if let Closing::Tenting(side) = self {
            let front = side == Side::Front;
            let (own, all) = match front {
                true => (v.tented.0, board.tented.0),
                false => (v.tented.1, board.tented.1),
            };
            return own.unwrap_or(all);
        }
        let setup = || flag(doc.find(doc.root(), "setup")?, side);
        flag(v.node, side).or_else(setup).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Stamp;

    #[test]
    fn covered_via_is_listed_with_its_whole_size() {
        let text = "(kicad_pcb (version 20250901) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal))
            (setup (filling yes))
            (via (at 10 10) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\")
                (covering (front yes) (back no)) (filling none)))";
        let board = Board::parse(text.to_owned()).unwrap();
        let stamp = Stamp::at(0);
        let job = Job { board: &board, name: "a", stamp: &stamp };
        let files = gerber_drills(&job, &GerberDrillOptions::default());
        let named = |end: &str| files.iter().find(|f| f.name.ends_with(end));
        assert!(named("-covering-back.gbr").is_none());
        assert!(named("-covering-front.gbr").unwrap().text.contains("C,0.600000*"));
        assert!(named("-filling-front-back.gbr").unwrap().text.contains("C,0.300000*"));
    }
}
