use ecad_arrange::{Options, arrange, old_tracks};
use ecad_board::Board;
use ecad_roles::Roles;
use std::path::Path;
use std::process::ExitCode;

pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let mut wanted = Options { count: 1, ..Options::default() };
    let (mut out, mut tells) = (None, false);
    let mut options = options.iter();
    while let Some(o) = options.next() {
        let mut number = || options.next().and_then(|n| n.parse::<u16>().ok()).ok_or("expected a number");
        match *o {
            "--effort" => wanted.effort = f64::from(number()?),
            "--seed" => wanted.seed = u64::from(number()?),
            "--count" => wanted.count = usize::from(number()?),
            "--both-sides" => wanted.both_sides = true,
            "--all" => wanted.move_connectors = true,
            "--why" => tells = true,
            "-o" => out = Some(*options.next().ok_or("expected a file after -o")?),
            _ => return Err(format!("unknown option {o}").into()),
        }
    }
    let mut board = Board::open(Path::new(path))?;
    let roles = Roles::with_hints(&board, &crate::roles::drawn(path, None)?);
    let found = arrange(&board, roles, &wanted, &|_| true);
    if found.is_empty() {
        println!("nothing to place: all parts are locked, or connectors and holes that have their place");
        return Ok(ExitCode::SUCCESS);
    }
    for (i, f) in found.iter().enumerate() {
        let r = &f.report;
        println!(
            "layout {}: {} parts placed, about {:.0} mm of track and {:.0} vias{}",
            i + 1, r.movable, r.length, r.vias,
            if r.overflow > r.length * 0.02 { ", tight for this many layers" } else { "" },
        );
        if let Some(r) = &f.outline {
            let (w, h) = r.size();
            println!("  on a new board of {} x {} mm, as none was drawn", w / 1_000_000, h / 1_000_000);
        }
        let names = f.moves.iter().filter(|m| f.no_room.contains(&m.node)).map(|m| m.reference.as_str());
        let names: Vec<&str> = names.collect();
        if !names.is_empty() {
            println!("  no room for {}", names.join(", "));
        }
        if tells {
            let mut moves: Vec<_> = f.moves.iter().collect();
            moves.sort_by_key(|m| (m.reference.len(), &m.reference));
            for m in moves {
                println!("  {} goes {}", m.reference, m.reason);
            }
        }
    }
    let Some(out) = out else { return Ok(ExitCode::SUCCESS) };
    for (i, f) in found.iter().enumerate() {
        let old = old_tracks(&board, f);
        board.edit("Place parts", |e| {
            e.delete(&old)?;
            f.apply(e)
        })?;
        // out.kicad_pcb, out-2.kicad_pcb and so on.
        let name = Path::new(out);
        let name = match i {
            0 => name.to_path_buf(),
            _ => name.with_file_name(format!("{}-{}.kicad_pcb", name.file_stem().unwrap_or_default().display(), i + 1)),
        };
        std::fs::write(&name, board.doc.write(Default::default()))?;
        println!("wrote {}{}", name.display(), if old.is_empty() { "" } else { ", without the old tracks of these parts" });
        board.undo();
    }
    Ok(ExitCode::SUCCESS)
}
