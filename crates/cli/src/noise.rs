use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_noise::{Beat, Change, Known, Loud, Noise, Setup};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::path::Path;
use std::process::ExitCode;

/// `ecad noise BOARD [NET=MHZ...] [--all]`
pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let (mut told, mut all) = (Vec::new(), false);
    for &o in options {
        match o.split_once('=') {
            _ if o == "--all" => all = true,
            Some((net, speed)) => {
                let speed = speed.parse::<f64>().ok().filter(|v| *v > 0.0);
                told.push((net, speed.ok_or(format!("{o}: give the speed in MHz or Mbit/s, such as SCK=10"))? * 1e6));
            }
            None => return Err(format!("unknown option {o}").into()),
        }
    }
    let board = Board::open(Path::new(path))?;
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    let name = |n: NetId| board.nets[n.0 as usize].trim_start_matches('/');
    let speed = |n: NetId| told.iter().rev().find(|t| name(n).contains(t.0)).map(|t| t.1);
    let noise = Noise::of(&advisor, &board, speed, &|_| true)?;
    let part = |p: u32| board.footprints[p as usize].reference();
    println!("Fast signals against the limits for devices at home, 3 m away (FCC part 15 B and CISPR 32 B, the lower one)");
    if noise.signals.is_empty() {
        println!("  No fast signal is known on this board");
    }
    let shown = if all { noise.signals.len() } else { noise.signals.len().min(10) };
    for s in &noise.signals[..shown] {
        let w = &s.worst;
        println!(
            "  {:<24} {:+5.0} dB at {:.0} MHz: {:.0} dBuV/m, {:.0} allowed; {}",
            name(s.nets[0]),
            w.over(),
            w.hertz / 1e6,
            w.field,
            w.limit,
            match &w.setup {
                Setup::Alone => "the board by itself".to_owned(),
                Setup::Cable(p) => format!("with a cable at {}", part(*p)),
                Setup::All => "with all cables".to_owned(),
            },
        );
        println!("    {}", about(s, part(s.from)));
        for c in &s.changes {
            match c {
                Change::Slower(by) => println!("    {by:.0} dB less with edges half as steep: a slower setting of the chip, or a resistor right at it"),
                Change::Ferrite(by) => println!("    {by:.0} dB less with a ferrite around the cable"),
            }
        }
    }
    if shown < noise.signals.len() {
        println!("  and {} more; --all shows them", noise.signals.len() - shown);
    }
    Ok(ExitCode::SUCCESS)
}

fn about(s: &Loud, from: &str) -> String {
    let speed = match s.source.beat {
        Beat::Clock(f) => format!("a clock of {} MHz", f / 1e6),
        Beat::Data(f) => format!("{} Mbit/s", f / 1e6),
    };
    let known = match s.source.known {
        Known::Told => "as told",
        Known::Named => "by its name",
        Known::Usual => "the most that such a line does",
        Known::Guessed => "guessed",
    };
    let by = if s.by[0] > s.by[1] { "voltage" } else { "current" };
    let mut text = format!("{speed} ({known}) from {from}, mostly by its {by}; {:.0} mm", s.length);
    if s.hidden > 0.1 * s.length {
        text += &format!(", {:.0} of them hidden between planes", s.hidden);
    }
    if s.height > 0.0 {
        text += &format!(", {:.2} mm over its plane", s.height);
    }
    if s.bare > 0.5 {
        text += &format!(", {:.1} mm without a plane", s.bare);
    }
    text
}
