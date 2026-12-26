//! What finished boards have, and what we would have chosen for them.

use ecad_board::Board;
use ecad_roles::Roles;
use ecad_stackup::{Purpose, offer};

fn main() {
    for path in std::env::args().skip(1) {
        let Ok(board) = Board::open(path.as_ref()) else { continue };
        let layers = board.layers.iter().filter(|l| l.layer.is_copper()).count();
        let name = std::path::Path::new(&path).file_stem().unwrap_or_default().to_string_lossy();
        let offer = offer(&board, &Roles::of(&board));
        println!("{name}: has {layers}");
        for (i, c) in offer.choices.iter().enumerate() {
            let letter = |p: &Purpose| ["T", "G", "S"][*p as usize];
            let order: String = c.order.iter().map(letter).collect();
            let mark = if i == offer.best { "->" } else { "  " };
            println!("  {mark} {:>2} {order:<12} {} {}: {}", c.layers(), c.build.maker, c.build.name, c.why);
            c.loses.iter().for_each(|l| println!("        - {l}"));
        }
    }
}
