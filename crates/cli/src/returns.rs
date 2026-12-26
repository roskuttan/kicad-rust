use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_returns::{Back, Spread, Step};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::path::Path;

/// `ecad returns BOARD [NET...]`
pub fn run(path: &str, nets: &[&str]) -> crate::Outcome {
    let board = Board::open(Path::new(path))?;
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    let name = |n: NetId| board.nets[n.0 as usize].trim_start_matches('/');
    if let Some(o) = nets.iter().find(|o| o.starts_with("--")) {
        return Err(format!("unknown option {o}").into());
    }
    if let Some(net) = nets.iter().find(|t| !board.nets.iter().any(|n| n.contains(**t))) {
        return Err(format!("no net is called {net}").into());
    }
    let is_wanted = |n: NetId| {
        if nets.is_empty() { advisor.intent.net(n).bus.is_fast() } else { nets.iter().any(|t| name(n).contains(t)) }
    };
    let mut done: Vec<NetId> = Vec::new();
    let mut found: Vec<(Vec<NetId>, Back)> = Vec::new();
    for net in (0..board.nets.len() as u32).map(NetId).filter(|&n| is_wanted(n)) {
        if done.contains(&net) {
            continue;
        }
        match Back::of(&advisor, &board, net) {
            Ok(back) => {
                let own: Vec<NetId> = back.ways.iter().flat_map(|w| w.nets.iter().copied()).collect();
                done.extend(&own);
                found.push((own, back));
            }
            Err(fault) if !nets.is_empty() => println!("  {:<24} {fault}", name(net)),
            Err(_) => {}
        }
    }
    println!("Where the current of each signal comes back, the largest loop against its length first");
    found.sort_by(|a, b| worth(&b.1).total_cmp(&worth(&a.1)));
    for (own, back) in &found {
        let part = |p: u32| board.footprints[p as usize].reference();
        let [from, to] = back.ways[0].ends.map(|e| part(e.part));
        let q = &back.quick;
        println!("  {:<24} {from} to {to}, {:.0} mm: {}", name(own[0]), back.ways[0].length(), says(back, q));
        let caps = q.jumps.iter().filter(|j| j.part.is_some() && j.amps.abs() > 0.2);
        let caps: Vec<String> = caps.map(|j| format!("{:.0} % through {}", j.amps.abs() * 100.0, part(j.part.unwrap_or(0)))).collect();
        if !caps.is_empty() {
            println!("    {}", caps.join(", "));
        }
        let holes = back.ways[0].steps.iter().filter(|s| matches!(s, Step::Hole { .. })).count();
        if holes > 0 && back.ways.len() == 1 {
            println!("    the signal changes the layer {holes} times");
        }
    }
    if found.is_empty() {
        println!("  None could be worked out");
    }
    Ok(std::process::ExitCode::SUCCESS)
}

fn worth(back: &Back) -> f64 {
    back.quick.area / back.least.max(1e-9)
}

fn says(back: &Back, s: &Spread) -> String {
    let area = format!("a loop of {:.1} mm², {:.1} over whole copper", s.area, back.least);
    if back.ways.len() == 2 {
        let other = s.near * 100.0;
        return format!("{other:.0} % on the other line of the pair, the rest in the ground; a loop of {:.1} mm²", s.area);
    }
    format!("{:.0} % within {:.1} mm of the track, half of it up to {:.1} mm aside; {area}", s.near * 100.0, back.reach, s.aside)
}
