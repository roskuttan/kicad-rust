//! Compares our placement of finished boards with that of people, by routing both with the same
//! router. Takes the folder of KiCad's source and a list of boards in it.
//!
//!     routed ROOT LIST [--only TEXT] [--seconds N] [--effort N] [--save DIR]
//!
//! Tracks and small pours are taken off first, as the pours lie where people had their parts.
//! `fixed`: connectors, switches and holes stay where people put them. `free`: only holes do.

use ecad_arrange::{Options, arrange};
use ecad_autoroute::{Outcome, route, strip};
use ecad_board::Board;
use ecad_compute::{Choice, Compute, Watch};
use ecad_roles::Roles;
use ecad_rules::Rules;
use ecad_shape::closed::board_area;
use ecad_shape::item::ring_of;
use ecad_shape::Places;
use std::path::Path;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn try_route(board: &mut Board, compute: &Compute, most: Duration) -> (Outcome, Duration) {
    let start = Instant::now();
    let rules = Rules::load(board, &Places::new(board));
    let watch = Watch::default();
    let found = std::thread::scope(|s| {
        let (finished, wait) = channel::<()>();
        let watch = &watch;
        s.spawn(move || if wait.recv_timeout(most) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) { watch.stop() });
        let _finished = finished;
        route(board, &rules, compute, watch)
    });
    found.copper.add_to(board).unwrap();
    (found, start.elapsed())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(root), Some(list)) = (args.next(), args.next()) else { return eprintln!("usage: routed ROOT LIST") };
    let (mut only, mut seconds, mut effort, mut save) = (None, 60, 1.0, None);
    while let Some(a) = args.next() {
        let value = args.next().unwrap();
        match a.as_str() {
            "--only" => only = Some(value),
            "--seconds" => seconds = value.parse().unwrap(),
            "--effort" => effort = value.parse().unwrap(),
            "--save" => save = Some(value),
            _ => return eprintln!("unknown option {a}"),
        }
    }
    let compute = Compute::new(Choice::default());
    println!("{:32} {:6} {:>5} {:>5} {:>7} {:>5} {:>6} {:>6}", "board", "by", "conns", "open", "mm", "vias", "placed", "routed");
    for name in std::fs::read_to_string(&list).unwrap().lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if only.as_ref().is_some_and(|o| !name.contains(o.as_str())) {
            continue;
        }
        let mut board = Board::open(&Path::new(&root).join(name)).unwrap();
        let area = board_area(&board, 10_000).area.area().abs();
        let is_small = |z: &&ecad_board::Zone| {
            z.keepout.is_none() && z.outline.first().is_none_or(|o| ecad_poly::ring_area(&ring_of(o)).abs() < 0.3 * area)
        };
        let small: Vec<_> = board.zones.iter().filter(is_small).map(|z| z.node).collect();
        board.edit("Remove pours", |e| e.delete(&small)).unwrap();
        strip(&mut board).unwrap();
        let short = Path::new(name).file_stem().unwrap().to_string_lossy().into_owned();
        for by in ["people", "fixed", "free"] {
            let mut board = board.clone();
            let start = Instant::now();
            if by != "people" {
                let options = Options { move_connectors: by == "free", effort, ..Options::default() };
                let found = arrange(&board, Roles::of(&board), &options, &|_| true);
                let Some(best) = found.first() else { continue };
                board.edit("Place", |e| best.apply(e)).unwrap();
            }
            let placed = start.elapsed();
            let (found, routed) = try_route(&mut board, &compute, Duration::from_secs(seconds));
            println!(
                "{short:32.32} {by:6} {:5} {:5} {:7.0} {:5} {:5.1}s {:5.1}s",
                found.wanted, found.open.len(), found.copper.length(), found.copper.vias.len(), placed.as_secs_f64(), routed.as_secs_f64(),
            );
            if let Some(folder) = &save {
                std::fs::write(format!("{folder}/{short}-{by}.kicad_pcb"), board.doc.write(Default::default())).unwrap();
            }
        }
    }
}
