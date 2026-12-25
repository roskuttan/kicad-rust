use ecad_board::Board;
use ecad_roles::{Drawn, NetKind, Roles};
use ecad_schematic::Design;
use std::path::Path;
use std::process::ExitCode;

/// What the schematic of a board says, or the one next to it. A board without one is fine too.
pub fn drawn(board: &str, schematic: Option<&str>) -> Result<Drawn, Box<dyn std::error::Error>> {
    let beside = Path::new(board).with_extension("kicad_sch");
    match schematic.map(Path::new).or(Some(&beside).filter(|p| p.exists()).map(|p| p.as_path())) {
        Some(p) => Ok(Drawn::of(&Design::load(p)?)),
        None => Ok(Drawn::default()),
    }
}

pub fn run(board: &str, options: &[&str]) -> crate::Outcome {
    let path = board;
    let board = Board::open(Path::new(path))?;
    let drawn = match options {
        [] => drawn(path, None)?,
        ["--no-schematic"] => Drawn::default(),
        [schematic] => drawn(path, Some(schematic))?,
        _ => return Err("expected a schematic".into()),
    };
    let roles = Roles::with_hints(&board, &drawn);
    let mut parts: Vec<_> = roles.parts.iter().map(|p| (format!("{:?}", p.kind), &p.reference)).collect();
    parts.sort();
    for kind in parts.chunk_by(|a, b| a.0 == b.0) {
        let names: Vec<&str> = kind.iter().map(|k| k.1.as_str()).collect();
        println!("{} x {}: {}", kind.len(), kind[0].0, names.join(" "));
    }
    for wanted in [NetKind::Ground, NetKind::Supply] {
        let nets = roles.nets.iter().zip(&board.nets).filter(|(n, _)| n.kind == wanted);
        let names: Vec<String> = nets.map(|(n, name)| format!("{name} ({})", n.pads.len())).collect();
        println!("{wanted:?}: {}", names.join(", "));
    }
    let mut bonds: Vec<String> = Vec::new();
    for b in &roles.bonds {
        let name = |r| {
            let (part, pad) = (roles.part(r), roles.pad(r));
            let function = if pad.function.is_empty() { String::new() } else { format!(" ({})", pad.function) };
            format!("{} pad {}{function}", part.reference, pad.number)
        };
        bonds.push(format!("{:?}: {} at {}", b.kind, name(b.from), name(b.to)));
    }
    bonds.sort();
    bonds.iter().for_each(|b| println!("{b}"));
    Ok(ExitCode::SUCCESS)
}
