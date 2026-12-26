use ecad_board::Board;
use ecad_compute::{Choice, Compute};
use ecad_mend::Mender;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// `ecad repair BOARD [-o FILE] [--try] [--seconds N]`
pub fn run(file: &str, options: &[&str]) -> crate::Outcome {
    let (mut out, mut is_try, mut seconds) = (file, false, None);
    let mut options = options.iter();
    while let Some(o) = options.next() {
        match *o {
            "--try" => is_try = true,
            "--seconds" => {
                let number = options.next().and_then(|n| n.parse().ok()).ok_or("expected a number")?;
                seconds = Some(Duration::from_secs(number));
            }
            "-o" => out = options.next().ok_or("expected a file after -o")?,
            _ => return Err(format!("unknown option {o}").into()),
        }
    }
    let board = Board::open(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    let start = Instant::now();
    let mender = Mender::new(board);
    let before = mender.findings().count();
    let compute = Compute::new(Choice::default());
    let ((mender, done, left), is_stopped) = crate::route::follow(seconds, |watch| mender.mend_all(true, &compute, watch));
    for d in &done {
        println!("{}: {}", d.finding.message, d.words);
    }
    if !left.is_empty() {
        println!("\nNot repaired:");
    }
    for (f, why) in &left {
        let (x, y) = (f64::from(f.at.x) / 1e6, f64::from(f.at.y) / 1e6);
        println!("{} at {x:.2}, {y:.2}. {}", f.message, why.words());
    }
    let after = mender.findings().count();
    let stopped = if is_stopped { ", stopped before the end" } else { "" };
    println!("\n{} of {before} mistakes repaired, in {:.1} s{stopped}", before - after, start.elapsed().as_secs_f32());
    if !is_try && !done.is_empty() {
        std::fs::write(out, mender.board().doc.write(Default::default()))?;
    }
    Ok(if after == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
