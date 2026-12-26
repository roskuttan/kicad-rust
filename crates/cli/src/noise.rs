use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_noise::{Beat, Change, Known, Loud, Noise, Setup, What};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::path::Path;
use std::process::ExitCode;

const ABOUT: &str = "\
Where this comes from: the ground of the board with its cables is calculated as an antenna, and each fast signal
drives it. How quick, how steep and how strong the signals are is mostly what is usual for such a line.
Far off by 10 dB either way is normal, and on real boards nothing has checked it yet. It says where to look first.
It is never a pass: only a test house can say that.";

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
    if let Some((net, _)) = told.iter().find(|t| !board.nets.iter().any(|n| n.contains(t.0))) {
        return Err(format!("no net is called {net}").into());
    }
    let speed = |n: NetId| told.iter().rev().find(|t| name(n).contains(t.0)).map(|t| t.1);
    let noise = Noise::of(&advisor, &board, speed, &|_| true)?;
    let part = |p: u32| board.footprints[p as usize].reference();
    println!("Noise of the board, 3 m away, against the limits for devices at home (FCC part 15 B and CISPR 32 B, the lower one)");
    if noise.signals.is_empty() {
        println!("  No fast signal and no switching regulator is known on this board");
    }
    let shown = if all { noise.signals.len() } else { noise.signals.len().min(10) };
    for s in &noise.signals[..shown] {
        let w = &s.worst;
        println!(
            "  {:<24} {:.0} dB {} the limit at {:.0} MHz ({:.0} dBuV/m, {:.0} allowed), {}",
            name(s.nets[0]),
            w.over().abs(),
            if w.over() > 0.0 { "over" } else { "under" },
            w.hertz / 1e6,
            w.field,
            w.limit,
            match &w.setup {
                Setup::Alone => "the board by itself".to_owned(),
                Setup::Cable(p) => format!("with a cable at {}", part(*p)),
                Setup::All => "with all cables".to_owned(),
            },
        );
        println!("    {}", about(s, &part));
        for c in &s.changes {
            let is_regulator = matches!(s.what, What::Regulator { .. });
            match c {
                Change::Slower(by) if is_regulator => {
                    println!("    {by:.0} dB less with edges half as steep: a resistor of a few ohms at the boot capacitor");
                }
                Change::Slower(by) => {
                    println!("    {by:.0} dB less with edges half as steep: a slower setting of the chip, or a resistor right at it");
                }
                Change::Ferrite(by) => println!("    {by:.0} dB less with a ferrite around the cable"),
            }
        }
    }
    if shown < noise.signals.len() {
        println!("  and {} more; --all shows them", noise.signals.len() - shown);
    }
    println!("{ABOUT}");
    println!("Not in it: supply planes that ring, regulators that ring at each edge, cables that carry\nsignals themselves, and what goes back into the supply below 30 MHz.");
    if !noise.unknown.is_empty() {
        let some: Vec<&str> = noise.unknown.iter().take(5).map(|n| name(*n)).collect();
        println!(
            "Of {} nets nothing says how quick they are, such as {}. Tell it with NET=MHZ if one is fast.",
            noise.unknown.len(),
            some.join(", ")
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn about<'b>(s: &Loud, part: &impl Fn(u32) -> &'b str) -> String {
    let speed = match s.source.beat {
        Beat::Clock(f) => format!("{} MHz", (f / 1e4).round() / 1e2),
        Beat::Data(f) => format!("{} Mbit/s", (f / 1e4).round() / 1e2),
    };
    let known = match s.source.known {
        Known::Told => "as told",
        Known::Named => "as its name or its part says",
        Known::Usual => "the most that such a line does",
        Known::Guessed => "guessed",
    };
    let from = part(s.from);
    let by = if s.by[0] > s.by[1] { "voltage" } else { "current" };
    match &s.what {
        What::Signal { length, hidden, bare, height } => {
            let mut text = format!("{speed} ({known}) from {from}, mostly by its {by}; {length:.0} mm");
            if *hidden > 0.1 * length {
                text += &format!(", {hidden:.0} of them hidden between planes");
            }
            if *height > 0.0 {
                text += &format!(", {height:.2} mm over its plane");
            }
            if *bare > 0.5 {
                text += &format!(", {bare:.1} mm without a plane");
            }
            text
        }
        What::Regulator { amps, is_known, with, around, height } => {
            let sure = if *is_known { "" } else { ", guessed" };
            let ring = with.map_or(String::new(), |c| format!("; {around:.0} mm around the loop with {}", part(c)));
            format!("regulator {from} at {speed} ({known}), {amps} A{sure}, mostly by its {by}{ring}, {height:.2} mm over the plane")
        }
    }
}
