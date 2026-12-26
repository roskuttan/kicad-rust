//! What comes through between two parts of a net: `cargo run --release -p ecad-channel --example way
//! BOARD NET [GHZ ...]`.

use ecad_advice::Advisor;
use ecad_board::Board;
use ecad_channel::{Channel, SURFACE};
use ecad_rules::Rules;
use ecad_shape::Places;
use ecad_wave::Port;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let board = Board::open(Path::new(&args[0])).expect("a board");
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    let time = std::time::Instant::now();
    for (i, name) in board.nets.iter().enumerate().filter(|n| n.1.contains(&args[1])) {
        let net = ecad_board::NetId(i as u32);
        let channel = Channel::of(&advisor, &board, net, SURFACE);
        let names: Vec<&str> = channel.nets.iter().map(|n| &*board.nets[n.0 as usize]).collect();
        println!("{name} with {names:?}: {} points, {} stretches, {} holes", channel.network.points(), channel.wiring.stretches.len(), channel.wiring.barrels.len());
        let length: f64 = channel.wiring.stretches.iter().filter(|s| s.sizes.len() == 1).map(|s| s.length).sum();
        let pair: f64 = channel.wiring.stretches.iter().filter(|s| s.sizes.len() == 3).map(|s| s.length).sum();
        println!("  {length:.2} mm alone, {pair:.2} mm as pair, {:.2} mm unknown", channel.unknown);
        let ports: Vec<Port> = channel.ends.iter().map(|e| Port::new(e.node, 50.0)).collect();
        for e in &channel.ends {
            let part = &advisor.roles.parts[e.pad.part as usize];
            println!("  {}.{} on {}", part.reference, part.pads[e.pad.pad as usize].number, board.nets[e.net.0 as usize]);
        }
        let hertz: Vec<f64> = args[2..].iter().map(|f| f.parse::<f64>().unwrap() * 1e9).collect();
        let hertz = if hertz.is_empty() { vec![1e6, 1e8, 1e9, 2.4e9, 5e9, 10e9] } else { hertz };
        for (s, f) in channel.network.scattering(&ports, &hertz).expect("a solution").iter().zip(&hertz) {
            print!("  {:7.3} GHz", f / 1e9);
            for i in 0..ports.len().min(4) {
                print!("  S{}1 {:7.2} dB {:6.1}", i + 1, 20.0 * s.at(i, 0).magnitude().log10(), s.at(i, 0).phase());
            }
            println!();
        }
    }
    println!("{:.2} s", time.elapsed().as_secs_f64());
}
