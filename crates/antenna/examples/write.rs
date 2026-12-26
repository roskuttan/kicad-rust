//! Writes the boards of the tests into files, to look at them.
//!
//!     cargo run -p ecad-antenna --example write -- FOLDER

#[path = "../tests/boards/mod.rs"]
mod boards;

use boards::{Kind, board};

fn main() {
    let folder = std::env::args().nth(1).expect("a folder");
    let size = [40.0, 40.0];
    for (name, kind) in [("part", Kind::Part), ("tracks", Kind::Tracks), ("bought", Kind::Bought)] {
        std::fs::write(format!("{folder}/{name}.kicad_pcb"), board(size, kind, "")).unwrap();
    }
}
