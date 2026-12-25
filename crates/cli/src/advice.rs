use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// Lists tips about signals, power and noise.
pub fn run(board: &str) -> crate::Outcome {
    let board = Board::open(Path::new(board))?;
    let rules = Rules::load(&board, &Places::new(&board));
    let start = Instant::now();
    let advisor = Advisor::new(&board, &rules);
    let ready = start.elapsed();
    let mut tips = advisor.places(&board);
    tips.extend(advisor.tracks(&board));
    for tip in &tips {
        println!("{:?} {}: {}\n    {}", tip.level, tip.key, tip.title, tip.says);
        if let Some(fix) = &tip.fix {
            println!("    [{}]", fix.label);
        }
    }
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    eprintln!("{} tips; {:.0} ms to get ready, {:.0} ms to look", tips.len(), ms(ready), ms(start.elapsed() - ready));
    if let Some((usual, longest)) = drawn(&advisor, &board) {
        eprintln!("looking at a net while it is drawn: usually {:.2} ms, at most {:.2} ms", ms(usual), ms(longest));
    }
    Ok(ExitCode::SUCCESS)
}

/// How long it takes to look at each fast net as if it were just being drawn: usually, and at most.
fn drawn(advisor: &Advisor, board: &Board) -> Option<(Duration, Duration)> {
    let fast = (0..board.nets.len() as u32).map(NetId).filter(|&n| advisor.intent.net(n).bus.is_fast());
    let times = fast.filter_map(|net| {
        let tracks: Vec<_> = board.tracks.iter().filter(|t| t.net == net).cloned().collect();
        let vias: Vec<_> = board.vias.iter().filter(|v| v.net == net).cloned().collect();
        let start = Instant::now();
        advisor.drawn(&tracks, &vias);
        (!tracks.is_empty()).then(|| start.elapsed())
    });
    let mut times: Vec<Duration> = times.collect();
    times.sort_unstable();
    Some((times.get(times.len() / 2).copied()?, *times.last()?))
}
