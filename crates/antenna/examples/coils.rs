//! All coils of boards, with what they do at 13.56 MHz.

use ecad_advice::Advisor;
use ecad_board::Board;
use ecad_rules::{NoShapes, Rules};
use std::time::Instant;

fn main() {
    for path in std::env::args().skip(1) {
        let board = Board::parse(std::fs::read_to_string(&path).unwrap()).unwrap();
        let rules = Rules::load(&board, &NoShapes);
        let advisor = Advisor::new(&board, &rules);
        let start = Instant::now();
        let all = ecad_antenna::coils(&advisor, &board);
        println!("{path}: {} coils in {:.2?}", all.len(), start.elapsed());
        for c in &all {
            let names = c.ends.map(|e| {
                let f = &board.footprints[e.part as usize];
                format!("{}.{}", f.reference(), f.pads[e.pad as usize].number)
            });
            let start = Instant::now();
            let [alone, board] = [&c.alone, &c.on_board].map(|x| ecad_antenna::Coil::of(x, 13.56e6));
            println!(
                "  {names:?} {:.2} turns {:.1?} mm, {} bars, {:.3} uH {:.2} ohm, on the board {:.3} uH {:.2} ohm, {:.2} pF, {:?} {:.2?}",
                c.turns, c.size, c.alone.bars.len(), alone[0] * 1e6, alone[1], board[0] * 1e6, board[1],
                c.capacitance * 1e12, c.band.map(|b| b.name), start.elapsed(),
            );
        }
    }
}
