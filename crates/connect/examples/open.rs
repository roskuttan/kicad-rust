//! Counts the connections that boards still need, with the time it takes: `open BOARD...`

use ecad_board::Board;
use std::time::Instant;

fn missing(anchors: &[ecad_connect::Anchor]) -> usize {
    let places: Vec<_> = anchors.iter().map(ecad_connect::Anchor::place).collect();
    ecad_connect::missing(&places).len()
}

fn main() {
    for path in std::env::args().skip(1) {
        let mut board = match Board::open(path.as_ref()) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{path}: {e}");
                continue;
            }
        };
        ecad_connect::settle_nets(&mut board);
        let start = Instant::now();
        let copy = board.clone();
        let cloned = start.elapsed();
        let nets = ecad_connect::anchors(&copy, 5_000, None);
        let found = start.elapsed() - cloned;
        let count: usize = nets.values().map(|n| missing(n)).sum();
        let all = start.elapsed();
        println!("{count:6} {cloned:9.1?} {found:9.1?} {:9.1?} {path}", all - cloned - found);
    }
}
