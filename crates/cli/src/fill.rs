use ecad_board::Board;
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
    board.edit("Fill zones", |e| new.store(e))?;
    let took = start.elapsed();
    if !new.is_empty() || out != file {
        std::fs::write(out, board.doc.write(Default::default()))?;
    }
    let zones = board.zones.iter().filter(|z| z.keepout.is_none()).count();
    let changed = new.zones.len();
    eprintln!("{changed} of {zones} zones changed, copper found in {found:.1?}, all done in {took:.1?}");
    Ok(ExitCode::SUCCESS)
}
