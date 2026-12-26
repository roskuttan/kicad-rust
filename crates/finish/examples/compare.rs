//! Compares boards made from the same schematic, by asking the same questions about each of them:
//!
//!     compare BOARD OTHER...
//!
//! With `TELL=1` in the environment it also says what each tip is about.

use ecad_advice::Advisor;
use ecad_bench::{Bench, Settings, Work};
use ecad_board::{Board, Layer};
use ecad_drc::{Kind, Severity};
use ecad_guide::Level;
use ecad_heat::Body;
use ecad_intent::Intent;
use ecad_rules::{NoShapes, Rules};
use ecad_shape::Places;
use ecad_shape::closed::board_area;
use std::collections::BTreeMap;
use std::error::Error;
use ecad_arrange::{Options, heat::minds, measure::measure, problem::Problem, state::State};
use ecad_roles::{BondKind, Drawn, Roles};
use ecad_schematic::Design;
use std::path::Path;

/// What was counted, by name.
type Counts = Vec<(String, f64)>;

fn main() -> Result<(), Box<dyn Error>> {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    let boards: Vec<Counts> = paths.iter().map(|p| look(p)).collect::<Result<_, _>>()?;
    let mut names: Vec<&String> = Vec::new();
    for (name, _) in boards.iter().flatten() {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    // First what all boards have, then the kinds of faults by name.
    names.sort_by_key(|n| if n.contains(": ") { n.as_str() } else { "" });
    for name in names {
        let of = |all: &Counts| all.iter().find(|c| c.0 == *name).map_or(0.0, |c| c.1);
        let numbers: String = boards.iter().map(|b| format!("{:>9.0}", of(b))).collect();
        println!("{name:44}{numbers}");
    }
    Ok(())
}

/// How much warmer than the air parts get if all chips take their most: those that mind it, at their
/// place on the board, and the warmest one inside.
fn warmth(board: &Board, roles: &Roles, add: &mut dyn FnMut(&str, f64)) {
    let intent = Intent::of(board, roles, &Rules::load(board, &NoShapes));
    let settings = Settings::default();
    let bench = Bench::new(board, roles, &intent, &settings);
    let (Ok(mut state), Some(body)) = (bench.run(Work::Most), Body::new(board)) else { return };
    let warmth = bench.warm(&body, &mut state, None);
    let mind = board.footprints.iter().zip(&roles.parts).filter(|(f, r)| minds(f, r.kind).is_some());
    let above: Vec<f64> = mind.filter_map(|(f, _)| {
        Some(warmth.at(&body, f.transform.translate, f.side)? - settings.around)
    }).collect();
    add("parts that mind warmth", above.len() as f64);
    add("tenths of a degree above the air there", 10.0 * above.iter().sum::<f64>() / above.len().max(1) as f64);
    let hot = (0..roles.parts.len() as u32).map(|p| bench.celsius(&state, p)).fold(settings.around, f64::max);
    add("tenths of a degree above the air in the warmest part", 10.0 * (hot - settings.around));
}

fn look(path: &str) -> Result<Counts, Box<dyn Error>> {
    let mut board = Board::open(path.as_ref())?;
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e))?;
    let mut out: Counts = Vec::new();
    let mut add = |name: &str, n: f64| out.push((name.to_owned(), n));

    add("size in square millimetres", board_area(&board, 10_000).area.area().abs() / 1e12);
    add("copper layers", board.layers.iter().filter(|l| l.layer.is_copper()).count() as f64);
    let parts = || board.footprints.iter().filter(|f| !f.pads.is_empty());
    add("parts", parts().count() as f64);
    add("parts on the back", parts().filter(|f| f.side == Layer::B_CU).count() as f64);
    let tracks = board.tracks.iter().map(|t| t.start.distance(t.end) / 1e6);
    add("tracks in millimetres", tracks.sum());
    add("vias", board.vias.len() as f64);
    let is_area = |net| board.zones.iter().any(|z| z.net == net);
    let of_signals = board.vias.iter().filter(|v| !is_area(v.net)).count();
    add("vias of nets without an area", of_signals as f64);

    let hints = Design::load(&Path::new(path).with_extension("kicad_sch")).map(|d| Drawn::of(&d)).unwrap_or_default();
    let problem = Problem::new(&board, Roles::with_hints(&board, &hints), &Options { keep_angles: true, move_connectors: true, ..Options::default() });
    let mut state = State::new(&problem, problem.parts.iter().map(|p| p.start).collect());
    let near = measure(&problem, &mut state).reach(&[BondKind::Decoupling]);
    add("micrometres from capacitors to their pins", 1000.0 * near.unwrap_or(0.0));

    warmth(&board, &problem.roles, &mut add);

    let mut pads = vec![0usize; board.nets.len()];
    parts().flat_map(|f| &f.pads).for_each(|p| pads[p.net.0 as usize] += 1);
    add("connections", pads.iter().skip(1).map(|&n| n.saturating_sub(1)).sum::<usize>() as f64);
    let checked = ecad_drc::check(board.clone(), false);
    let is_open = |f: &&ecad_drc::Finding<Kind>| f.kind == Kind::UnconnectedItems;
    let told = || checked.findings.iter().filter(|f| f.excluded.is_none());
    add("open connections", told().filter(is_open).count() as f64);
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for f in told().filter(|f| !is_open(f) && f.severity == Severity::Error) {
        *kinds.entry(format!("rule: {}", f.kind.key())).or_default() += 1;
    }
    add("places that break a rule", kinds.values().sum::<usize>() as f64);

    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    let mut tips = advisor.places(&board);
    tips.extend(advisor.tracks(&board));
    tips.retain(|t| t.level != Level::Good);
    add("tips about signals and supplies", tips.len() as f64);
    for t in &tips {
        if std::env::var("TELL").is_ok() {
            eprintln!("{path}: {}\n    {}", t.title, t.says);
        }
        *kinds.entry(format!("tip: {}", t.key)).or_default() += 1;
    }
    out.extend(kinds.into_iter().map(|(kind, n)| (kind, n as f64)));
    Ok(out)
}
