//! Breaks good boards at random places and repairs them.
//!
//! `MEND_BOARDS=/path/a.kicad_pcb:/path/b.kicad_pcb cargo test --release -p ecad-mend --test boards
//! -- --ignored --nocapture`

use ecad_board::Board;
use ecad_compute::{Choice, Compute, Watch};
use ecad_geom::pt;
use ecad_mend::Mender;
use std::path::Path;
use std::time::Instant;

/// How many things are broken on each board.
const BREAKS: u64 = 12;

/// Numbers that look random and are the same each time.
fn next(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    *seed >> 33
}

#[test]
#[ignore = "needs boards"]
fn broken_boards_are_whole_again() {
    let compute = Compute::new(Choice::default());
    for path in std::env::var("MEND_BOARDS").unwrap().split(':') {
        let mut board = Board::open(Path::new(path)).unwrap();
        let poured = ecad_fill::refill(board.clone());
        board.edit("Fill zones", |e| poured.store(e)).unwrap();
        let at_first = Mender::new(board.clone()).findings().count();
        let mut seed = 7;
        for i in 0..BREAKS {
            let t = &board.tracks[next(&mut seed) as usize % board.tracks.len()];
            let (node, across) = (t.node, t.end - t.start);
            let is_flat = across.x.abs() > across.y.abs();
            let by =
                [200_000, 350_000][i as usize % 2] * if next(&mut seed) % 2 == 0 { 1 } else { -1 };
            board
                .edit("Break", |e| match i % 3 {
                    0 => e.delete(&[node]),
                    _ if is_flat => e.translate(&[node], pt(0, by)),
                    _ => e.translate(&[node], pt(by, 0)),
                })
                .unwrap();
        }
        let poured = ecad_fill::refill(board.clone());
        board.edit("Fill zones", |e| poured.store(e)).unwrap();
        let start = Instant::now();
        let mender = Mender::new(board);
        let broken = mender.findings().count();
        let (mender, done, left) = mender.mend_all(true, &compute, &Watch::default());
        let after = mender.findings().count();
        println!(
            "{}: {at_first} at first, {broken} broken, {after} after {} repairs, {:.1} s",
            Path::new(path).file_stem().unwrap().to_string_lossy(),
            done.len(),
            start.elapsed().as_secs_f32()
        );
        for d in &done {
            println!("    {:?}: {}", d.finding.kind, d.words);
        }
        for (f, why) in left {
            println!("    LEFT {:?} {why:?} {} {:?}", f.kind, f.message, f.at);
        }
    }
}
