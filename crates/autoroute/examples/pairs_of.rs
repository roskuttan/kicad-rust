//! Lists the pairs of boards: the places where both lines have pads, and where they can start there.

use ecad_autoroute::{strip, task::Task};
use ecad_board::Board;
use ecad_rules::Rules;
use ecad_shape::Places;

fn main() {
    for file in std::env::args().skip(1) {
        let mut board = Board::open(file.as_ref()).unwrap();
        strip(&mut board).unwrap();
        let rules = Rules::load(&board, &Places::new(&board));
        let mut task = Task::new(&board, &rules, &Places::new(&board));
        let pairs = task.pairs.clone();
        println!("{file}: {} pairs", pairs.len());
        let links = task.join_pairs();
        for (i, p) in pairs.iter().enumerate() {
            let name = |k: usize| &board.nets[p.nets[k] as usize];
            println!("  {} {}{}: {:.3} mm wide, {:.3} apart", name(0), name(1), if p.is_fast { ", fast" } else { "" }, p.width[0] / 1e6, p.gap[0] / 1e6);
            for l in links.iter().filter(|l| l.pair == i) {
                for &pin in &task.nets[l.net as usize].pins {
                    let pin = &task.pins[pin as usize];
                    print!("    at {:.2}, {:.2}:", pin.center.x / 1e6, pin.center.y / 1e6);
                    for g in &pin.gates {
                        print!(" {}@{:.2},{:.2}->{:.0},{:.0}", task.layers[g.layer].name(), g.at.x / 1e6, g.at.y / 1e6, 10.0 * g.way.x, 10.0 * g.way.y);
                    }
                    println!();
                }
            }
        }
    }
}
