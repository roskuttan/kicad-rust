use ecad_board::{Board, NetId};
use ecad_intent::{AmpsFrom, Bus, Intent, Source};
use ecad_roles::Roles;
use ecad_rules::{NoShapes, Rules};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

/// Lists what the nets of a board carry.
pub fn run(board: &str) -> crate::Outcome {
    let board = Board::open(Path::new(board))?;
    let roles = Roles::of(&board);
    let rules = Rules::load(&board, &NoShapes);
    let intent = Intent::of(&board, &roles, &rules);
    let name = |n: NetId| board.nets[n.0 as usize].as_str();
    let mut by_bus: BTreeMap<Bus, Vec<String>> = BTreeMap::new();
    for (i, net) in intent.nets.iter().enumerate().filter(|(_, n)| n.kind == ecad_roles::NetKind::Signal) {
        if net.partner.is_some() && !net.is_positive {
            continue;
        }
        let ohms = net.ohms.as_ref().map(|w| match &w.source {
            Source::Class(c) => format!(" {} Ω by class {c}", w.ohms.ohms),
            Source::Bus(_) => format!(" {} Ω", w.ohms.ohms),
        });
        let partner = net.partner.map(|p| format!(" with {}", name(p)));
        let text = format!("{}{}{}", name(NetId(i as u32)), partner.unwrap_or_default(), ohms.unwrap_or_default());
        by_bus.entry(net.bus).or_default().push(text);
    }
    for (bus, nets) in by_bus {
        println!("{} ({}):", bus.needs().name, nets.len());
        nets.iter().for_each(|n| println!("  {n}"));
    }
    println!("supplies:");
    for (i, net) in intent.nets.iter().enumerate().filter(|(_, n)| n.kind == ecad_roles::NetKind::Supply || n.amps.is_some()) {
        let volts = net.volts.map(|v| format!(" {v} V")).unwrap_or_default();
        let amps = net.amps.as_ref().map(|a| {
            let from = match a.from {
                AmpsFrom::Fuse(p) | AmpsFrom::Regulator(p) => roles.parts[p as usize].reference.as_str(),
                AmpsFrom::Told => "told",
            };
            format!(" up to {} A ({from})", a.amps)
        });
        println!("  {}{volts}{}", board.nets[i], amps.unwrap_or_default());
        for f in &net.feeds {
            let part = &roles.parts[f.pads[0].part as usize];
            let pads: Vec<&str> = f.pads.iter().map(|r| part.pads[r.pad as usize].number.as_str()).collect();
            println!("    {:.2} A at {} pad {}", f.amps, part.reference, pads.join(" "));
        }
    }
    Ok(ExitCode::SUCCESS)
}
