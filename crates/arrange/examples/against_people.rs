//! Takes finished boards, removes the placement, and compares ours with the one that people made.
//!
//!     against_people [--all] [--tries N] [--starts N] [--verbose] [--brief] [--save DIR] BOARD...
//!
//! Connectors, switches and holes stay where people put them. `--all` places connectors and switches
//! too.

use ecad_arrange::{Options, Proposal};
use ecad_arrange::anneal::{Plan, Start, search};
use ecad_arrange::measure::{Report, measure};
use ecad_arrange::moves::Moves;
use ecad_arrange::problem::Problem;
use ecad_arrange::state::State;
use ecad_arrange::tidy::tidy;
use ecad_board::Board;
use ecad_roles::Roles;

fn show(name: &str, r: &Report) {
    println!(
        "  {name:<7} wires {:8.0}  length {:7.0}  fast {:5.0}  crossings {:6.0}  vias {:5.0}  missing {:6.0}  bonds {:7.0}  overlaps {:3}  outside {:2}",
        r.wires, r.length, r.fast, r.crossings, r.vias, r.overflow, r.pulls, r.overlaps, r.outside
    );
}

fn main() {
    let mut tries = 20_000.0;
    let mut tidy_tries = 1000.0;
    let mut plain = false;
    let mut all_move = false;
    let mut starts = 4;
    let mut verbose = false;
    let mut brief = false;
    let mut save = None;
    let mut boards = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--tries" => tries = args.next().unwrap().parse().unwrap(),
            "--tidy" => tidy_tries = args.next().unwrap().parse().unwrap(),
            "--plain" => plain = true,
            "--all" => all_move = true,
            "--starts" => starts = args.next().unwrap().parse().unwrap(),
            "--save" => save = args.next(),
            "--brief" => brief = true,
            "--verbose" => verbose = true,
            _ => boards.push(a),
        }
    }
    for path in boards {
        let board = Board::open(path.as_ref()).unwrap();
        let options = Options { keep_angles: true, move_connectors: all_move, ..Options::default() };
        let problem = Problem::new(&board, Roles::of(&board), &options);
        let mut state = State::new(&problem, problem.parts.iter().map(|p| p.start).collect());
        let people = measure(&problem, &mut state);
        let moves = Moves::new(&problem, false);
        println!("{path}: {} parts, {} move", people.parts, people.movable);
        show("people", &people);
        let start = std::time::Instant::now();
        let count = (tries * people.movable as f64) as u64;
        let found = search(&problem, &moves, &Plan { seed: 1, starts, tries: count }, &Start::Anywhere, &|_| true).unwrap();
        let searched = start.elapsed();
        let found: Vec<_> = found.into_iter().take(1).map(|f| {
            if !brief {
                let mut state = State::new(&problem, f.places.clone());
                show("untidy", &measure(&problem, &mut state));
            }
            tidy(&problem, &moves, &f, (tidy_tries * people.movable as f64) as u64, 1)
        }).collect();
        let took = start.elapsed();
        if !brief {
            println!("  searched {searched:.1?}, all {took:.1?}");
        }
        let mut all: Vec<_> = found.iter().map(|f| {
            let mut state = State::new(&problem, f.places.clone());
            (measure(&problem, &mut state), f)
        }).collect();
        all.sort_by(|a, b| (a.0.wires + a.0.pulls).total_cmp(&(b.0.wires + b.0.pulls)));
        if brief {
            let of = |r: &Report| (r.wires + r.pulls) / (people.wires + people.pulls);
            let count = all.len() as f64;
            let mean = all.iter().map(|a| of(&a.0)).sum::<f64>() / count;
            let spread = (all.iter().map(|a| (of(&a.0) - mean).powi(2)).sum::<f64>() / count).sqrt();
            let bad = all.iter().map(|a| a.0.overlaps + a.0.outside).sum::<usize>() as f64 / count;
            println!("SUM {:28} best {:.3} mean {mean:.3} spread {spread:.3} illegal {bad:.1} {took:.1?}", path.rsplit('/').next().unwrap(), of(&all[0].0));
            continue;
        }
        for (r, _) in &all {
            show("ours", r);
        }
        println!("  {count} tries each, {took:.1?}, {:.1} µs per try", took.as_secs_f64() * 1e6 / count as f64 / (starts as f64 / 4.0).ceil());
        if let Some(folder) = &save {
            let name = std::path::Path::new(&path).file_stem().unwrap().to_string_lossy().into_owned();
            let mut new = board;
            new.edit("Place", |e| Proposal::new(&problem, &all[0].1.places).apply(e)).unwrap();
            let again = Problem::new(&new, Roles::of(&new), &options);
            let state = State::new(&again, again.parts.iter().map(|p| p.start).collect());
            let (a, b) = (state.cost, all[0].1.cost);
            assert!((a.overlap - b.overlap).abs() + (a.outside - b.outside).abs() + (a.pulls - b.pulls).abs() < 1.0, "{a:?} {b:?}");
            let mut tracks: Vec<_> = new.tracks.iter().map(|t| t.node).collect();
            tracks.extend(new.vias.iter().map(|t| t.node));
            if plain {
                tracks.extend(new.zones.iter().map(|t| t.node));
            }
            new.edit("Remove tracks", |e| e.delete(&tracks)).unwrap();
            std::fs::write(format!("{folder}/{name}.kicad_pcb"), new.doc.write(Default::default())).unwrap();
        }
        if verbose {
            let state = &mut State::new(&problem, all[0].1.places.clone());
            for i in 0..problem.parts.len() {
                let p = &problem.parts[i];
                let others: Vec<_> = state.in_the_way(i).iter().map(|&j| problem.parts[j].reference.as_str()).collect();
                if !p.is_fixed && (!others.is_empty() || state.outside_of(i) > 0.0) {
                    print!("[{} with {}, outside {:.1}] ", p.reference, others.join(" "), state.outside_of(i));
                }
            }
            println!();
            for (name, r) in [("people", &people), ("ours", &all[0].0)] {
                println!("  {name}: {:.1?}", r.bonds);
            }
        }
    }
}
