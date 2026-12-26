//! Joins pads better that a copper area holds with too few bridges: `mend BOARD OUT`.

use ecad_board::Board;
use std::error::Error;
use std::path::Path;
use std::time::Instant;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, to] = args.as_slice() else { return Err("usage: mend BOARD OUT".into()) };
    let board = Board::open(Path::new(from))?;
    let start = Instant::now();
    let made = ecad_finish::mend(&board)?;
    println!("{} in {:.2} s", if made.is_some() { "better" } else { "as it was" }, start.elapsed().as_secs_f64());
    if let Some(better) = made {
        std::fs::write(to, better.doc.write(Default::default()))?;
    }
    Ok(())
}
