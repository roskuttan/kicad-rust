//! Asks whether a finished board would also have come out with other layers: keeps its outline and
//! all parts where people put them, takes its copper off, and lays it again.
//!
//!     other_layers BOARD LAYERS OUT.kicad_pcb [SECONDS]
//!
//! LAYERS is the number of copper layers; 0 keeps those of the board with the copper areas that
//! people drew. `compare` puts the results side by side.

use ecad_autoroute::route;
use ecad_board::Board;
use ecad_compute::{Choice, Compute, Watch};
use ecad_finish::{doubts, ready};
use ecad_roles::{Drawn, Roles};
use ecad_rules::Rules;
use ecad_shape::Places;
use ecad_stackup::{offer, with_layers};
use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, layers, to, time @ ..] = args.as_slice() else {
        return Err("usage: other_layers BOARD LAYERS OUT.kicad_pcb [SECONDS]".into());
    };
    let layers: usize = layers.parse()?;
    let mut board = Board::open(Path::new(from))?;
    let areas = board.zones.iter().filter(|z| z.keepout.is_none() && layers > 0).map(|z| z.node);
    let tracks = board.tracks.iter().map(|t| t.node);
    let copper: Vec<_> = tracks.chain(board.vias.iter().map(|v| v.node)).chain(areas).collect();
    board.edit("Take the copper off", |e| e.delete(&copper))?;
    if layers > 0 {
        let offer = offer(&board, &Roles::with_hints(&board, &Drawn::default()));
        board = with_layers(&board, &offer.with(2));
        if layers > 2 {
            board = ready(board, &Drawn::default(), true, Some(layers))?.board;
        } else {
            let roles = Roles::with_hints(&board, &Drawn::default());
            ecad_finish::add_ground(&mut board, &roles)?;
        }
    }

    let watch = Arc::new(Watch::default());
    if let Some(seconds) = time.first() {
        let (watch, seconds) = (watch.clone(), Duration::from_secs(seconds.parse()?));
        std::thread::spawn(move || {
            std::thread::sleep(seconds);
            watch.stop();
        });
    }
    let start = Instant::now();
    let rules = Rules::load(&board, &Places::new(&board));
    route(&board, &rules, &Compute::new(Choice::default()), &watch).copper.add_to(&mut board)?;
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e))?;
    std::fs::write(to, board.doc.write(Default::default()))?;
    println!("{} s", start.elapsed().as_secs());
    for doubt in doubts(&board, false) {
        println!("{}", doubt.text);
    }
    Ok(())
}
