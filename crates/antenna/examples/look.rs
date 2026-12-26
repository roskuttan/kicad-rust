//! Finds the antennas of a board and says what a network analyzer would see of them.
//!
//!     cargo run --release -p ecad-antenna --example look -- BOARD.kicad_pcb [STEP_MM]

use ecad_advice::Advisor;
use ecad_antenna::{Found, Model, Options, find};
use ecad_board::Board;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::time::Instant;

fn main() {
    let path = std::env::args().nth(1).expect("a board");
    let step = std::env::args().nth(2).and_then(|a| a.parse().ok());
    let board = Board::open(std::path::Path::new(&path)).unwrap();
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    for found in find(&advisor, &board) {
        let a = match found {
            Found::Copper(a) => a,
            other => {
                println!("{other:?}");
                continue;
            }
        };
        let f = &a.feed;
        println!("antenna on {}, fed at {:?} on layer {}, {:.2} mm before it, band {:?}", board.nets[a.net.0 as usize], f.at, f.layer, f.before, a.band);
        let options = Options { from: 1.5e9, to: 3.5e9, step, case: [None, None], surface: Default::default(), listen: vec![2.33e9, 2.44e9] };
        let model = match Model::new(&advisor, &board, &a, options) {
            Ok(m) => m,
            Err(e) => {
                println!("  {e}");
                continue;
            }
        };
        println!("  steps {:?}, {} posts, {:?} areas, {:?}", model.flat.steps, model.flat.posts.len(), model.flat.copper.iter().map(|c| (c.areas.len(), c.areas.iter().flat_map(|a| a.rings()).map(Vec::len).sum::<usize>())).collect::<Vec<_>>(), model.remarks);
        let start = Instant::now();
        let seen = model.solve(&mut |_| true);
        println!("  {} cells, {} steps, {:.1} s, unknown {:.0} dB", seen.cells, seen.steps, start.elapsed().as_secs_f64(), seen.left);
        let decibels: Vec<f64> = seen.back.iter().map(|r| 20.0 * r.magnitude().log10()).collect();
        for i in 1..seen.hertz.len() - 1 {
            if decibels[i] <= decibels[i - 1] && decibels[i] < decibels[i + 1] {
                println!("  dip at {:.3} GHz, {:.1} dB", seen.hertz[i] / 1e9, decibels[i]);
            }
        }
        for f in &seen.far {
            let i = seen.hertz.partition_point(|h| *h < f.hertz);
            let into = 1.0 - seen.back[i].magnitude().powi(2);
            println!("  {:.2} GHz: {:.1} % get in, {:.1} % of them go out, at most {:.2} dBi to {:.0?}", f.hertz / 1e9, 100.0 * into, 100.0 * f.out / into, 10.0 * (f.gain / into).log10(), f.towards);
        }
        for i in (0..seen.hertz.len()).step_by(40) {
            println!("    {:.2} GHz {:6.1} dB", seen.hertz[i] / 1e9, decibels[i]);
        }
    }
}
