use ecad_board::{Board, NetId};
use ecad_channel::{Eyes, Sight};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

/// `ecad eye BOARD [NET...] [--speed GBIT] [--all]`
pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let (mut nets, mut speed, mut all) = (Vec::new(), None, false);
    let mut options = options.iter();
    while let Some(&o) = options.next() {
        match o {
            "--all" => all = true,
            "--speed" => {
                let value = options.next().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0);
                speed = Some(value.ok_or("--speed needs a number, in Gbit/s")? * 1e9);
            }
            _ if o.starts_with("--") => return Err(format!("unknown option {o}").into()),
            _ => nets.push(o),
        }
    }
    let board = Board::open(Path::new(path))?;
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = ecad_advice::Advisor::new(&board, &rules);
    let name = |n: NetId| &*board.nets[n.0 as usize];
    let is_named = |n: NetId| nets.iter().any(|part| name(n).contains(part));
    let eyes = Eyes::new(&advisor, &board, |n| speed.filter(|_| nets.is_empty() || is_named(n)));
    let mut sights = eyes.sights(|all| nets.is_empty() || all.iter().any(|&n| is_named(n)));
    if sights.is_empty() {
        println!("No fast signal {}", if nets.is_empty() { "on this board" } else { "with that name" });
        return Ok(ExitCode::SUCCESS);
    }
    // How much there is of what is needed.
    let part = |s: &Sight| s.traffic.limit.map_or(f64::INFINITY, |l| s.height() / l.volts);
    sights.sort_by(|a, b| part(a).total_cmp(&part(b)));
    let mut groups: BTreeMap<(&str, u64), Vec<&Sight>> = BTreeMap::new();
    for s in &sights {
        let bus = advisor.intent.net(s.nets[0]).bus.needs().name;
        groups.entry((bus, s.traffic.speed as u64)).or_default().push(s);
    }
    let reference = |p: u32| &*advisor.roles.parts[p as usize].reference;
    let mut are_open = true;
    for ((bus, speed), sights) in groups {
        // Some kinds have their speed in their name.
        let at = if bus.contains(" at ") { String::new() } else { format!(" at {}", rate(speed as f64)) };
        println!("{bus}{at}");
        let known = sights.iter().filter(|s| s.is_open().is_some()).count();
        let shut = sights.iter().filter(|s| s.is_open() == Some(false)).count();
        if let Some(limit) = sights[0].traffic.limit {
            println!("  A receiver needs {:.0} mV ({})", limit.volts * 1e3, limit.from);
            println!("  {} of {known} ways open", known - shut);
        }
        if known < sights.len() {
            println!("  {} ways without a known limit, so with numbers only", sights.len() - known);
        }
        let shown = if all || !nets.is_empty() { sights.len() } else { shut.max(1) };
        for s in &sights[..shown] {
            let verdict = match s.is_open() {
                Some(true) => "open",
                Some(false) => "SHUT",
                None => "",
            };
            println!(
                "  {:<32} {} to {}: {:.0} mV high, {:.0} % of a bit wide {verdict}",
                name(s.nets[0]),
                reference(s.from),
                reference(s.to),
                s.height() * 1e3,
                s.eye.width(s.traffic.limit.map_or(0.0, |l| l.volts)) * 100.0,
            );
            let noise = s.noises.first().filter(|n| n.1 > 0.01 * s.eye.full);
            let noise = noise.map_or(String::new(), |n| format!(", most from {}", name(n.0)));
            println!(
                "    {:.0} mV arrive, echoes take {:.0} and neighbours {:.0}{noise}; loss {:.1} dB",
                s.eye.full * 1e3,
                s.eye.echoes * 1e3,
                s.eye.noise * 1e3,
                -s.loss,
            );
            if s.unknown > 0.0 {
                println!("    {:.1} mm of it have no plane and are only about right", s.unknown);
            }
            if s.is_open() == Some(false) || !nets.is_empty() {
                for c in eyes.changes(&board, s) {
                    let then = if c.is_open { ", which is open" } else { "" };
                    println!("    {}: {:.0} mV{then}", c.what, c.height * 1e3);
                }
            }
        }
        are_open &= shut == 0;
        println!();
    }
    println!("Worst case of all bits. Not in it: jitter and noise of the chips, holes beside holes, and tracks");
    println!("on the next signal layer.");
    Ok(if are_open { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn rate(speed: f64) -> String {
    if speed >= 1e9 { format!("{} Gbit/s", speed / 1e9) } else { format!("{} Mbit/s", speed / 1e6) }
}
