//! How long moves take on a made up board: `cargo run --release -p ecad-congest --example speed`.

use ecad_congest::{Estimate, Layout, Move, Net, Pin};
use ecad_geom::{MM, pt};
use std::time::Instant;

fn main() {
    let mut seed = 1u64;
    let mut dice = |end: i32| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) % end as u64) as i32
    };
    const PARTS: usize = 500;
    const SIZE: i32 = 100 * MM;
    const NEAR: i32 = 15 * MM;
    // Groups of eight parts with two pins, on nets of about four pins within a group.
    let nets = vec![Net { pitch: 400_000, plane: false, extra: 0 }; PARTS / 2];
    let mut pins = Vec::new();
    let mut group = pt(0, 0);
    for part in 0..PARTS {
        if part % 8 == 0 {
            group = pt(dice(SIZE - NEAR), dice(SIZE - NEAR));
        }
        let at = group + pt(dice(NEAR), dice(NEAR));
        for side in [-1, 1] {
            let net = ((part / 8 * 4) as i32 + dice(4)).min(PARTS as i32 / 2 - 1);
            let at = pt(at.x + side * MM / 2, at.y);
            pins.push(Pin { net: Some(net as u32), at, half: (MM / 4, MM / 4), layers: 1 });
        }
    }
    let edge = vec![vec![pt(0, 0), pt(SIZE, 0), pt(SIZE, SIZE), pt(0, SIZE)]];
    let layout = Layout { outline: edge, layers: 2, nets, pins, blocks: vec![] };
    let start = Instant::now();
    let mut e = Estimate::new(&layout);
    println!("whole board: {:?}, {:?}", start.elapsed(), e.score());
    for (name, reach) in [("a small move", 2 * MM), ("a move across the board", SIZE)] {
        const TRIES: u32 = 100_000;
        let start = Instant::now();
        for _ in 0..TRIES {
            let part = dice(PARTS as i32) as u32;
            let by = pt(dice(reach) - reach / 2, dice(reach) - reach / 2);
            let step = [0, 1].map(|k| {
                let p = e.pin(2 * part + k);
                Move { pin: 2 * part + k, at: p.at + by, half: p.half, layers: p.layers }
            });
            e.try_move(&step);
            e.undo();
        }
        println!("{name}, tried and undone: {:?}", start.elapsed() / TRIES);
    }
}
