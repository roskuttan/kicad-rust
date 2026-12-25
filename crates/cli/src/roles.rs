use ecad_board::Board;
use ecad_roles::{Drawn, NetKind, Roles};
use ecad_schematic::Design;
use std::path::Path;
use std::process::ExitCode;

pub fn run(board: &str, options: &[&str]) -> crate::Outcome {
    let path = Path::new(board);
    let board = Board::open(path)?;
    let schematic = match options {
        [] => Some(path.with_extension("kicad_sch")).filter(|p| p.exists()),
        ["--no-schematic"] => None,
        [schematic] => Some(schematic.into()),
        _ => return Err("expected a schematic".into()),
    };
    let drawn = match schematic {
        Some(p) => Drawn::of(&Design::load(&p)?),
        None => Drawn::default(),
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
