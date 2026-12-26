//! How fast a running board gets on without probes: `pace BOARD PROGRAM [SECONDS]`.

use ecad_bench::{Bench, Settings, Work, all_pins, filled, read_firmware};
use ecad_board::Board;
use ecad_intent::Intent;
use ecad_roles::{Drawn, Roles};
use ecad_rules::{NoShapes, Rules};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [board, program, rest @ ..] = &args[..] else {
        return Err("pace BOARD PROGRAM [SECONDS]".into());
    };
    let seconds: f64 = rest.first().map_or(Ok(3.0), |s| s.parse())?;
    let board = filled(Board::parse(&std::fs::read_to_string(board)?)?)?;
    let roles = Roles::with_pins(&board, &Drawn::default(), &all_pins(&board, None));
    let intent = Intent::of(&board, &roles, &Rules::load(&board, &NoShapes));
    let bench = Bench::new(&board, &roles, &intent, &Settings::default());
    let (rest, most) = (bench.run(Work::Normal)?, bench.run(Work::Most)?);
    let mut live = bench.live(&rest, &most, bench.story(&rest, &most).ok().as_ref())?;
    let part = live.processors().first().ok_or("no processor")?.part;
    live.load(part, &read_firmware(&std::fs::read(program)?)?)?;
    live.run(0.1)?;
    let start = Instant::now();
    // As the window does, in pieces.
    for _ in 0..(seconds * 240.0) as usize {
        live.run(1.0 / 240.0)?;
    }
    println!("{:.2} times real time", seconds / start.elapsed().as_secs_f64());
    Ok(())
}
