//! Compares our placement of finished boards with that of people, by routing both with the same
//! router. Takes the folder of KiCad's source and a list of boards in it.
//!
//!     routed ROOT LIST [--only TEXT] [--seconds N] [--effort N] [--save DIR]
//!
//! Ours is the best of three layouts, or of up to twelve while none gets all connections. It gets
//! three times the seconds, as three are routed at once. Tracks and small pours are taken off first,
//! as the pours lie where people had their parts.
//! `fixed`: connectors, switches and holes stay where people put them. `free`: only holes do.

use ecad_arrange::{Options, place_and_route};
use ecad_autoroute::{route, strip};
use ecad_board::Board;
use ecad_compute::{Choice, Compute, Watch};
use ecad_roles::Roles;
use ecad_rules::Rules;
use ecad_shape::closed::board_area;
use ecad_shape::item::ring_of;
use ecad_shape::Places;
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// Gives the work so much time, and after that takes what it has.
fn within<T>(most: Duration, work: impl FnOnce(&Watch) -> T) -> T {
    let watch = Watch::default();
    std::thread::scope(|s| {
        let (finished, wait) = channel::<()>();
        let watch = &watch;
        s.spawn(move || if wait.recv_timeout(most) == Err(RecvTimeoutError::Timeout) { watch.stop() });
        let _finished = finished;
        work(watch)
    })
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
    println!("{:32} {:6} {:>5} {:>5} {:>7} {:>5} {:>6}", "board", "by", "conns", "open", "mm", "vias", "time");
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
            let start = Instant::now();
            let limit = Duration::from_secs(seconds);
            let (found, board) = if by == "people" {
                let rules = Rules::load(&board, &Places::new(&board));
                let found = within(limit, |watch| route(&board, &rules, &compute, watch));
                let mut board = board.clone();
                found.copper.add_to(&mut board).unwrap();
                (found, board)
            } else {
                let options = Options { move_connectors: by == "free", effort, ..Options::default() };
                let roles = Roles::of(&board);
                let limit = limit * options.count as u32;
                let all = within(limit, |watch| place_and_route(&board, &roles, &options, &compute, watch)).unwrap();
                let Some(best) = all.first() else { continue };
                for t in &all {
                    let (copper, report) = (&t.routed.copper, &t.proposal.report);
                    eprintln!("  {} open, {:.0} mm, {} vias, expected {:.0} mm, {:.0} vias, pulls {:.0}, fast {:.0}",
                        t.routed.open.len(), copper.length(), copper.vias.len(), report.length, report.vias, report.pulls, report.extra);
                }
                (best.routed.clone(), best.finished().unwrap())
            };
            println!(
                "{short:32.32} {by:6} {:5} {:5} {:7.0} {:5} {:5.1}s",
                found.wanted, found.open.len(), found.copper.length(), found.copper.vias.len(), start.elapsed().as_secs_f64(),
            );
            if let Some(folder) = &save {
                std::fs::write(format!("{folder}/{short}-{by}.kicad_pcb"), board.doc.write(Default::default())).unwrap();
            }
        }
    }
}
