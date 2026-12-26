use ecad_board::{Board, Layer, Zone};
use ecad_sexpr::NodeId;
use std::collections::HashSet;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

/// `ecad fill BOARD [-o FILE]`
pub fn run(file: &str, options: &[&str]) -> crate::Outcome {
    let out = match options {
        [] => file,
        ["-o", out] => out,
        [other, ..] => return Err(format!("unknown option {other}").into()),
    };
    let mut board = Board::open(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    let start = Instant::now();
    let new = ecad_fill::refill(board.clone());
    let found = start.elapsed();
    let before = teardrops(&board);
    board.edit("Fill zones", |e| new.store(e))?;
    let took = start.elapsed();
    if !new.is_empty() || out != file {
        std::fs::write(out, board.doc.write(Default::default()))?;
    }
    let zones = board.zones.iter().filter(|z| z.keepout.is_none() && z.teardrop.is_none());
    let zones: HashSet<NodeId> = zones.map(|z| z.node).collect();
    let changed = new.zones.iter().filter(|(node, _)| zones.contains(node)).count();
    eprint!("{changed} of {} zones changed", zones.len());
    let (now, added) = (teardrops(&board), new.teardrops.iter().filter(|(flare, _)| !flare.is_mask()).count());
    if before + now > 0 {
        eprint!(", {now} teardrops ({added} new, {} gone)", before + added - now);
    }
    eprintln!(", copper found in {found:.1?}, all done in {took:.1?}");
    Ok(ExitCode::SUCCESS)
}

/// How many teardrops a board has, not counting the openings of the solder mask over them.
fn teardrops(board: &Board) -> usize {
    let is_one = |z: &&Zone| z.teardrop.is_some() && z.layers.iter().any(Layer::is_copper);
    board.zones.iter().filter(is_one).count()
}
