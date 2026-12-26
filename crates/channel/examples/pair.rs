//! A pair between two parts as a network analyzer sees it, at 100 ohms: `cargo run --release -p
//! ecad-channel --example pair BOARD NET PART PART [GHZ ...]`.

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
    let net = board.nets.iter().position(|n| *n == args[1]).expect("a net");
    let channel = Channel::of(&advisor, &board, ecad_board::NetId(net as u32), SURFACE);
    let port = |reference: &str| {
        let is_here = |e: &&ecad_channel::End| advisor.roles.parts[e.pad.part as usize].reference == reference;
        let side = |positive: bool| {
            let mut ends = channel.ends.iter().filter(is_here);
            ends.find(|e| advisor.intent.net(e.net).is_positive == positive).expect("both lines").node
        };
        Port::between(side(true), side(false), 100.0)
    };
    let ports = [port(&args[2]), port(&args[3])];
    let hertz: Vec<f64> = match args.get(4..) {
        Some([_, ..]) => args[4..].iter().map(|f| f.parse::<f64>().expect("a number") * 1e9).collect(),
        _ => (1..=24).map(|i| i as f64 * 0.25e9).collect(),
    };
    for (s, f) in channel.network.scattering(&ports, &hertz).expect("a solution").iter().zip(&hertz) {
        let decibels = |i: usize, j: usize| 20.0 * s.at(i, j).magnitude().log10();
        println!("{:7.3} GHz  S11 {:7.2} dB  S21 {:7.2} dB  S22 {:7.2} dB", f / 1e9, decibels(0, 0), decibels(1, 0), decibels(1, 1));
    }
    let mut barrels = channel.wiring.barrels.clone();
    barrels.sort_by_key(|b| b.net);
    for b in barrels {
        let taps: Vec<usize> = b.taps.iter().map(|t| t.0).collect();
        println!("hole on {} layers {:?} tracks on {taps:?} drill {:.2} rings {} planes {:.2?} ways back {:.2?} partner {:.2?}", board.nets[b.net.0 as usize], b.layers, b.drill, b.on.iter().filter(|l| l.ring.is_some()).count(), b.on.iter().filter_map(|l| l.opening).collect::<Vec<_>>(), b.back.iter().map(|b| b.0[0].hypot(b.0[1])).collect::<Vec<_>>(), b.partner);
    }
    for j in &channel.wiring.joints {
        let part = &advisor.roles.parts[j.pad.part as usize];
        println!("pad {}.{} {:.2} x {:.2} mm, value {:?} {:?}", part.reference, part.pads[j.pad.pad as usize].number, j.size[0], j.size[1], part.kind, part.value);
    }
}
