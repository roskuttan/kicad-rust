//! Prints what we expect of many placements and what the router makes of them, side by side.
//!
//!     calibrate [--seconds N] BOARD...

use ecad_arrange::{Options, arrange, measure::measure, problem::Problem, state::State};
use ecad_autoroute::{route, strip};
use ecad_board::Board;
use ecad_compute::{Choice, Compute, Watch};
use ecad_roles::Roles;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::time::Duration;

fn main() {
    let compute = Compute::new(Choice::default());
    let mut seconds = 20;
    let mut args = std::env::args().skip(1);
    println!("board seed effort length crossings vias overflow wires pulls straight open mm vias");
    while let Some(a) = args.next() {
        if a == "--seconds" {
            seconds = args.next().unwrap().parse().unwrap();
            continue;
        }
        let mut board = Board::open(a.as_ref()).unwrap();
        strip(&mut board).unwrap();
        let area = ecad_shape::closed::board_area(&board, 10_000).area.area().abs();
        let small: Vec<_> = board.zones.iter().filter(|z| {
            z.keepout.is_none() && z.outline.first().is_none_or(|o| ecad_poly::ring_area(&ecad_shape::item::ring_of(o)).abs() < 0.3 * area)
        }).map(|z| z.node).collect();
        board.edit("Remove pours", |e| e.delete(&small)).unwrap();
        for (seed, effort) in [(0, 0.0), (1, 0.03), (2, 0.03), (3, 0.06), (4, 0.06), (5, 0.12), (6, 0.12), (7, 0.25), (8, 0.25), (9, 1.0), (10, 1.0), (11, 1.0)] {
            let mut board = board.clone();
            if seed > 0 {
                let options = Options { seed, effort, count: 1, ..Options::default() };
                let found = arrange(&board, Roles::of(&board), &options, &|_| true);
                board.edit("Place", |e| found[0].apply(e)).unwrap();
            }
            let problem = Problem::new(&board, Roles::of(&board), &Options { keep_angles: true, ..Options::default() });
            let mut state = State::new(&problem, problem.parts.iter().map(|p| p.start).collect());
            let r = measure(&problem, &mut state);
            let e = state.estimate();
            let mut lines = Vec::new();
            for net in 0..problem.layout.nets.len() as u32 {
                lines.extend(e.connections(net).map(|(a, b)| (net, e.pin(a).at, e.pin(b).at)));
            }
            let side = |a: ecad_geom::Pt, b: ecad_geom::Pt, p: ecad_geom::Pt| {
                (f64::from(b.x - a.x) * f64::from(p.y - a.y) - f64::from(b.y - a.y) * f64::from(p.x - a.x)) > 0.0
            };
            let mut straight = 0;
            for (i, a) in lines.iter().enumerate() {
                for b in &lines[..i] {
                    if a.0 != b.0 && side(a.1, a.2, b.1) != side(a.1, a.2, b.2) && side(b.1, b.2, a.1) != side(b.1, b.2, a.2) {
                        straight += 1;
                    }
                }
            }
            let rules = Rules::load(&board, &Places::new(&board));
            let watch = Watch::default();
            let found = std::thread::scope(|s| {
                let (finished, wait) = std::sync::mpsc::channel::<()>();
                let w = &watch;
                s.spawn(move || if wait.recv_timeout(Duration::from_secs(seconds)).is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Timeout) { w.stop() });
                let _finished = finished;
                route(&board, &rules, &compute, w)
            });
            println!(
                "{} {seed} {effort} {:.0} {:.0} {:.0} {:.0} {:.0} {:.0} {straight}  {} {:.0} {}",
                a.rsplit('/').next().unwrap().split('.').next().unwrap().replace(' ', "_"),
                r.length, r.crossings, r.vias, r.overflow, r.wires, r.pulls, found.open.len(), found.copper.length(), found.copper.vias.len()
            );
        }
    }
}
