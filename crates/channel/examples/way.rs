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
        // Where the loss is: each kind of track with its length.
        let mut kinds: std::collections::BTreeMap<String, (f64, f64, f64)> = Default::default();
        for s in &channel.wiring.stretches {
            let Some(line) = ecad_wave::Line::of(&advisor.lines, &s.place, &s.sizes, SURFACE) else { continue };
            let is_pair = s.sizes.len() == 3;
            let each = if is_pair { line.loss_of_pair(2.5e9) } else { line.loss(2.5e9) };
            let at = line.at(2.5e9);
            let ohms = if is_pair { at.between().single().0 } else { at.single().0 };
            let key = format!("{:?} {:?} between {:?} and {:?}", s.place.layer, s.sizes, s.place.front, s.place.back);
            let one = kinds.entry(key).or_default();
            *one = (one.0 + s.length, one.1 + each * s.length * 1e-3, ohms.magnitude());
        }
        for (key, (length, loss, ohms)) in kinds.iter().filter(|k| k.1.0 > 2.0) {
            println!("  {length:7.2} mm {loss:6.2} dB at 2.5 GHz, {:.3} dB/mm {ohms:5.1} ohms: {key}", loss / length);
        }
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
