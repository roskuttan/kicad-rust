//! How long the copper of every net with an area or many pads takes:
//! `cargo run --release -p ecad-copper --example all -- BOARD...`

use ecad_board::{Board, NetId};
use ecad_copper::Picture;
use std::time::Instant;

fn main() {
    for file in std::env::args().skip(1) {
        let board = Board::open(file.as_ref()).unwrap();
        let picture = Picture::new(&board);
        println!("{file}");
        for i in 1..board.nets.len() as u32 {
            let net = NetId(i);
            let pads = board.footprints.iter().flat_map(|f| &f.pads).filter(|p| p.net == net);
            if pads.count() < 15 && !board.zones.iter().any(|z| z.net == net) {
                continue;
            }
            let start = Instant::now();
            let Some(copper) = picture.net(net, 20.0) else { continue };
            let built = start.elapsed();
            let mut pads: Vec<_> = copper.pads.keys().copied().collect();
            pads.sort_unstable_by_key(|p| (p.part, p.pad));
            let Some(&from) = pads.first() else { continue };
            let share = 1.0 / pads.len() as f64;
            let takes: Vec<_> = pads.iter().map(|&p| (p, share)).collect();
            let start = Instant::now();
            let flow = copper.flow(&takes, from, None);
            let worst = flow.volts.iter().copied().fold(0.0, f64::min);
            println!(
                "  {:20} {:7} voltages, {:4} pads, {:4} apart, built in {built:.0?}, solved in {:.0?}, {:.2} mV",
                board.nets[i as usize],
                copper.size(),
                pads.len(),
                flow.apart.len(),
                start.elapsed(),
                -worst * 1e3
            );
        }
    }
}
