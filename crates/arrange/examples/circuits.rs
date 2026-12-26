//! Lists the circuits that repeat on finished boards, and whether people laid them out alike.
//! `cargo run --release -p ecad-arrange --example circuits -- BOARDS`

use ecad_arrange::{Options, problem::Problem};
use ecad_board::Board;
use ecad_roles::Roles;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for path in std::env::args().skip(1) {
        let board = Board::parse(std::fs::read_to_string(&path)?)?;
        let options = Options { move_connectors: true, ..Options::default() };
        let clock = std::time::Instant::now();
        let problem = Problem::new(&board, Roles::of(&board), &options);
        println!("{path}: {} parts, {:.0?}", board.footprints.len(), clock.elapsed());
        for team in &problem.alike.teams {
            // From the first part of the circuit, turned back: where each other part is.
            let from_first = |channel: &[u32], k: usize| {
                let (a, b) = (&board.footprints[channel[0] as usize], &board.footprints[channel[k] as usize]);
                let at = a.transform.invert(b.transform.translate);
                (f64::from(at.x) / 1e6, f64::from(at.y) / 1e6)
            };
            let (first, count) = (&team.channels[0], team.channels[0].len());
            let mut same = 0;
            let mut others: Vec<&str> = Vec::new();
            for channel in &team.channels[1..] {
                // Capacitors on the same pins can stand for each other.
                let lib = |i: u32| &board.footprints[i as usize].lib_id;
                let is_same = |&k: &usize| {
                    let b = from_first(channel, k);
                    (1..count).filter(|&j| lib(first[j]) == lib(channel[k])).any(|j| {
                        let a = from_first(first, j);
                        (a.0 - b.0).hypot(a.1 - b.1) < 0.5
                    })
                };
                same += (1..count).filter(is_same).count();
                others.extend((1..count).filter(|k| !is_same(k)).map(|k| problem.parts[channel[k] as usize].reference.as_str()));
            }
            let of = (count - 1) * (team.channels.len() - 1);
            println!("  {} times {count} parts, {same} of {of} alike on the board", team.channels.len());
            if same * 2 > of && same < of {
                println!("    but not {}", others.join(" "));
            }
            for channel in team.channels.iter().take(3) {
                let names: Vec<&str> = channel.iter().take(24).map(|&i| problem.parts[i as usize].reference.as_str()).collect();
                println!("    {}", names.join(" "));
            }
        }
    }
    Ok(())
}
