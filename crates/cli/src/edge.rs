use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_channel::{Drive, Step, calming, steps};
use ecad_intent::Bus;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

/// A pin of a small processor at its strongest setting: ohms and seconds.
const STRONG: (f64, f64) = (20.0, 1e-9);

/// `ecad edge BOARD [NET...] [--rise NS] [--ohms OHMS]`
pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let (mut nets, mut rise, mut ohms) = (Vec::new(), None, None);
    let mut options = options.iter();
    while let Some(&o) = options.next() {
        let mut number = || {
            let value = options.next().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0);
            value.ok_or(format!("{o} needs a number"))
        };
        match o {
            "--rise" => rise = Some(number()? * 1e-9),
            "--ohms" => ohms = Some(number()?),
            _ if o.starts_with("--") => return Err(format!("unknown option {o}").into()),
            _ => nets.push(o),
        }
    }
    let board = Board::open(Path::new(path))?;
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    let name = |n: NetId| board.nets[n.0 as usize].trim_start_matches('/');
    let is_logic = |b: Bus| matches!(b, Bus::Clock | Bus::Spi | Bus::Qspi | Bus::SdCard | Bus::Rgmii);
    let wanted = |n: NetId| match nets.is_empty() {
        true => is_logic(advisor.intent.net(n).bus),
        false => nets.iter().any(|part| name(n).contains(part)),
    };
    // Each line once, also if resistors cut it into several nets.
    let mut lines: BTreeMap<u32, NetId> = BTreeMap::new();
    for n in (0..board.nets.len() as u32).map(NetId).filter(|&n| wanted(n)) {
        lines.entry(advisor.intent.net(n).line).or_insert(n);
    }
    let part = |p: u32| board.footprints[p as usize].reference();
    let look = |ohms: Option<f64>, rise: Option<f64>| {
        let mut found = Vec::new();
        for &net in lines.values() {
            let usual = Drive::usual(&advisor, net);
            let drive = Drive { ohms: ohms.unwrap_or(usual.ohms), edge: rise.unwrap_or(usual.edge), ..usual };
            let mut by_sender: BTreeMap<u32, Vec<Step>> = BTreeMap::new();
            for s in steps(&advisor, &board, net, Some(drive)) {
                by_sender.entry(s.from).or_default().push(s);
            }
            found.extend(by_sender.into_iter().map(|(from, all)| (net, drive, from, all)));
        }
        found
    };
    let mut found = look(ohms, rise);
    if found.is_empty() {
        println!("No line of plain logic {}", if nets.is_empty() { "is known on this board" } else { "with that name" });
        return Ok(ExitCode::SUCCESS);
    }
    let worst = |all: &[Step]| all.iter().map(|s| s.shape().over).fold(0.0, f64::max);
    found.sort_by(|a, b| worst(&b.3).total_cmp(&worst(&a.3)));
    let count = |found: &[(NetId, Drive, u32, Vec<Step>)]| {
        found.iter().filter(|f| f.3.iter().any(|s| s.shape().is_wild())).count()
    };
    let wild = count(&found);
    println!("{} of {} edges arrive calm", found.len() - wild, found.len());
    for (net, drive, from, all) in &found {
        let is_wild = all.iter().any(|s| s.shape().is_wild());
        if !is_wild && nets.is_empty() {
            continue;
        }
        println!("  {} from {}, {:.1} ns steep behind {:.0} ohms", name(*net), part(*from), drive.edge * 1e9, drive.ohms);
        for s in all {
            let shape = s.shape();
            let twice = if shape.is_twice { ", and MAY COUNT TWICE" } else { "" };
            println!(
                "    {}: {:.2} ns later, {:.0} % too far, {:.0} % back, calm after {:.1} ns{twice}",
                part(s.to),
                shape.late * 1e9,
                shape.over * 100.0,
                shape.back * 100.0,
                shape.calm * 1e9
            );
        }
        if is_wild {
            match calming(&advisor, &board, *net, *from, *drive) {
                Some((ohms, left)) => println!("    {ohms:.0} ohms right at {} calm it: {:.0} % too far is left", part(*from), left.over * 100.0),
                None => println!("    No resistor at {} alone calms it: the line has branches that are too long", part(*from)),
            }
        }
    }
    if ohms.is_none() && rise.is_none() {
        println!("How strong and how steep the chips are is only what is usual; --ohms and --rise tell it.");
        let strong = count(&look(Some(STRONG.0), Some(STRONG.1)));
        if strong > wild {
            println!(
                "Pins at their strongest and quickest setting (about {} ohms and {} ns) would make {strong} of {} ring: leave them at a lower one.",
                STRONG.0,
                STRONG.1 * 1e9,
                found.len()
            );
        }
    }
    Ok(if wild == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
