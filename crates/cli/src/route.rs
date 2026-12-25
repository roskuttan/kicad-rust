use ecad_autoroute::{Open, route, strip};
use ecad_board::Board;
use ecad_compute::{Choice, Compute, Watch};
use ecad_geom::Pt;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::io::{IsTerminal, Write};
use std::num::NonZeroUsize;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// Shows how far some work is, and ends it after some time. Also says whether that was needed.
pub fn follow<T>(most: Option<Duration>, work: impl FnOnce(&Watch) -> T) -> (T, bool) {
    let (start, watch) = (Instant::now(), Watch::default());
    let found = std::thread::scope(|s| {
        let (finished, wait) = channel::<()>();
        let watch = &watch;
        s.spawn(move || {
            let shows = std::io::stderr().is_terminal();
            let mut stage = "";
            // The channel closes when the work ends, also if it panics.
            while wait.recv_timeout(Duration::from_millis(200)) == Err(RecvTimeoutError::Timeout) {
                if most.is_some_and(|s| start.elapsed() > s) {
                    watch.stop();
                }
                let now = watch.stage();
                if now != stage {
                    stage = now;
                    eprintln!("{}{:4.0} s: {stage}", if shows { "\r\x1b[K" } else { "" }, start.elapsed().as_secs_f32());
                }
                if shows {
                    let (done, total) = watch.progress();
                    eprint!("\r{done} of {total} connections, {:.0} s ", start.elapsed().as_secs_f32());
                    let _ = std::io::stderr().flush();
                }
            }
            if shows {
                eprint!("\r\x1b[K");
            }
        });
        let _finished = finished;
        work(watch)
    });
    (found, watch.is_stopped())
}

/// `ecad route BOARD [-o FILE] [--again] [--cores N] [--seconds N]`
pub fn run(file: &str, options: &[&str]) -> crate::Outcome {
    let (mut out, mut again, mut cores, mut seconds) = (file, false, None, None);
    let mut options = options.iter();
    while let Some(o) = options.next() {
        let mut number = || options.next().and_then(|n| n.parse::<u32>().ok()).ok_or("expected a number");
        match *o {
            "--again" => again = true,
            "--cores" => cores = NonZeroUsize::new(number()? as usize),
            "--seconds" => seconds = Some(Duration::from_secs(number()?.into())),
            "-o" => out = options.next().ok_or("expected a file after -o")?,
            _ => return Err(format!("unknown option {o}").into()),
        }
    }
    let mut board = Board::open(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    if again {
        strip(&mut board)?;
    }
    let start = Instant::now();
    let rules = Rules::load(&board, &Places::new(&board));
    let compute = Compute::new(Choice { cores });
    let (found, is_stopped) = follow(seconds, |watch| route(&board, &rules, &compute, watch));
    found.copper.add_to(&mut board)?;
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e))?;
    std::fs::write(out, board.doc.write(Default::default()))?;

    let open = found.open.len();
    println!(
        "{} of {} connections made, {:.0} mm of track and {} vias, in {:.1} s",
        found.wanted as usize - open,
        found.wanted,
        found.copper.length().abs(),
        found.copper.vias.len(),
        start.elapsed().as_secs_f32(),
    );
    let at = |p: Pt| format!("{:.2}, {:.2}", p.x as f64 / 1e6, p.y as f64 / 1e6);
    for &Open { net, from, to, is_impossible } in &found.open {
        let why = match is_impossible {
            true => "no way through what is there",
            false if is_stopped => "not found in the time",
            false => "no way found next to the other nets",
        };
        println!("  open: {} from {} to {}: {why}", board.nets[net.0 as usize], at(from), at(to));
    }
    println!("wrote {out}");
    Ok(if open == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
