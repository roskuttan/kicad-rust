//! What a finished board is like in numbers, to compare it with others of the same schematic.

use crate::doubts::CURVES;
use ecad_advice::Advisor;
use ecad_bench::{Bench, Settings, Work};
use ecad_board::{Board, Layer, PadKind};
use ecad_drc::{Kind, Severity};
use ecad_geom::{MM, Nm};
use ecad_guide::Level;
use ecad_heat::Body;
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_rules::{NoShapes, Rules};
use ecad_shape::Places;
use ecad_shape::closed::board_area;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Facts {
    /// Width and height in millimetres.
    pub size: [f64; 2],
    /// In square millimetres.
    pub area: f64,
    /// Copper layers.
    pub layers: usize,
    /// Parts that are soldered on the back.
    pub on_back: usize,
    /// Tracks in millimetres.
    pub length: f64,
    pub vias: usize,
    /// The smallest hole of a via, and the thinnest track.
    pub hole: Option<Nm>,
    pub thinnest: Option<Nm>,
    pub open: usize,
    /// Places that break a rule, and parts that are not where or as low as a person wants them.
    pub faults: usize,
    /// Tips about signals and supplies.
    pub tips: usize,
    pub warmth: Option<Warmth>,
}

/// How warm it gets in degrees above the air, if all chips take their most without a pause.
#[derive(Clone, PartialEq, Debug)]
pub struct Warmth {
    /// Inside of the warmest part.
    pub part: f64,
    pub name: String,
    /// The warmest place of the board itself.
    pub board: f64,
}

impl Facts {
    pub fn of(board: &Board, roles: &Roles) -> Facts {
        let area = board_area(board, CURVES).area;
        let mm = f64::from(MM);
        let (w, h) = area.bounds().size();
        let is_soldered = |f: &&ecad_board::Footprint| {
            f.side == Layer::B_CU && f.pads.iter().any(|p| p.kind == PadKind::Smd)
        };
        let checked = ecad_drc::check(board.clone(), false);
        let told = || checked.findings.iter().filter(|f| f.excluded.is_none() && f.severity == Severity::Error);
        let open = told().filter(|f| f.kind == Kind::UnconnectedItems).count();
        let rules = Rules::load(board, &Places::new(board));
        let advisor = Advisor::new(board, &rules);
        let tips = advisor.places(board).into_iter().chain(advisor.tracks(board));
        // A circle is made of short lines, so its size is a little off.
        let round = |v: i64| (v as f64 / mm * 100.0).round() / 100.0;
        Facts {
            size: [round(w.into()), round(h.into())],
            area: area.area().abs() / mm.powi(2),
            layers: board.layers.iter().filter(|l| l.layer.is_copper()).count(),
            on_back: board.footprints.iter().filter(is_soldered).count(),
            length: board.tracks.iter().map(|t| t.start.distance(t.end)).sum::<f64>() / mm,
            vias: board.vias.len(),
            hole: board.vias.iter().map(|v| v.drill).min(),
            thinnest: board.tracks.iter().map(|t| t.width).min(),
            open,
            faults: told().count() - open + ecad_arrange::broken(board).len(),
            tips: tips.filter(|t| t.level != Level::Good).count(),
            warmth: warmth(board, roles),
        }
    }
}

fn warmth(board: &Board, roles: &Roles) -> Option<Warmth> {
    let intent = Intent::of(board, roles, &Rules::load(board, &NoShapes));
    let settings = Settings::default();
    let bench = Bench::new(board, roles, &intent, &settings);
    let mut state = bench.run(Work::Most).ok()?;
    let body = Body::new(board)?;
    let warmth = bench.warm(&body, &mut state, None);
    let above = |p: u32| bench.celsius(&state, p) - settings.around;
    let hottest = (0..roles.parts.len() as u32).max_by(|&a, &b| above(a).total_cmp(&above(b)))?;
    let sides = [Layer::F_CU, Layer::B_CU].into_iter().filter_map(|l| warmth.warmest(&body, l));
    Some(Warmth {
        part: above(hottest).max(0.0),
        name: roles.parts[hottest as usize].reference.clone(),
        board: sides.map(|s| s.1 - settings.around).fold(0.0, f64::max),
    })
}

/// What each part turns into heat if all chips take their most, in watts, by the name of the part.
/// Nothing if the board cannot be simulated.
pub(crate) fn watts(board: &Board, roles: &Roles) -> Option<Vec<(String, f64)>> {
    let intent = Intent::of(board, roles, &Rules::load(board, &NoShapes));
    let state = Bench::new(board, roles, &intent, &Settings::default()).run(Work::Most).ok()?;
    let names = roles.parts.iter().map(|p| p.reference.clone());
    Some(names.zip(state.watts).collect())
}
