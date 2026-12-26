//! The eye at each receiver of a board: `cargo run --release -p ecad-channel --example eyes BOARD [NET]`.

use ecad_advice::Advisor;
use ecad_board::Board;
use ecad_channel::Eyes;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let board = Board::open(Path::new(&args[0])).expect("a board");
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    let time = std::time::Instant::now();
    let eyes = Eyes::new(&advisor, &board, |_| None);
    let made = time.elapsed().as_secs_f64();
    let name = |n: ecad_board::NetId| &*board.nets[n.0 as usize];
    let filter = args.get(1).cloned().unwrap_or_default();
    let sights = eyes.sights(|nets| nets.iter().any(|&n| name(n).contains(&filter)));
    let part = |p: u32| &*advisor.roles.parts[p as usize].reference;
    for s in &sights {
        let t = &s.traffic;
        let noise = s.noises.first().map_or(String::new(), |n| format!("{} {:.0}", name(n.0), n.1 * 1e3));
        println!(
            "{:28} {:>5} to {:5} {:5.0} Mb/s {:6.1} dB  full {:5.0} echoes {:4.0} noise {:4.0}  height {:5.0} mV wide {:3.0} % {:5} {:.1} mm unknown; {noise}",
            name(s.nets[0]), part(s.from), part(s.to), t.speed / 1e6, s.loss, s.eye.full * 1e3, s.eye.echoes * 1e3,
            s.eye.noise * 1e3, s.height() * 1e3, s.eye.width(t.limit.map_or(0.0, |l| l.volts)) * 100.0,
            match s.is_open() { Some(true) => "ok", Some(false) => "SHUT", None => "-" }, s.unknown,
        );
    }
    println!("{} ways, {made:.2} s and {:.2} s", sights.len(), time.elapsed().as_secs_f64() - made);
}
