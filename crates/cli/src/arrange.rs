use crate::route::follow;
use ecad_arrange::{Options, Proposal, Trial, arrange, old_tracks, place_and_route_with};
use ecad_autoroute::ground_vias;
use ecad_board::Board;
use ecad_compute::{Choice, Compute, Watch};
use ecad_roles::Roles;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

const NOTHING: &str = "nothing to place: all parts are locked, or connectors and holes that have their place";

/// `ecad arrange BOARD [-o FILE] [--route [--seconds N]] [--why] [--count N] [--both-sides] [--all]`
///
/// A board that nobody has begun with also gets its layers and areas of ground, as with `ecad make`.
pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let mut wanted = Options::default();
    let (mut out, mut tells, mut routes, mut seconds, mut count) = (None, false, false, None, None);
    let mut layers = None;
    let mut options = options.iter();
    while let Some(o) = options.next() {
        let mut number = || options.next().and_then(|n| n.parse::<u16>().ok()).ok_or("expected a number");
        match *o {
            "--effort" => wanted.effort = f64::from(number()?),
            "--seed" => wanted.seed = u64::from(number()?),
            "--count" => count = Some(usize::from(number()?)),
            "--seconds" => seconds = Some(Duration::from_secs(number()?.into())),
            "--route" => routes = true,
            "--both-sides" => wanted.both_sides = true,
            "--all" => wanted.move_connectors = true,
            "--why" => tells = true,
            "--layers" => layers = Some(crate::layers::number(options.next().ok_or("expected a number")?)?),
            "-o" => out = Some(*options.next().ok_or("expected a file after -o")?),
            _ => return Err(format!("unknown option {o}").into()),
        }
    }
    // Without a look at the tracks, the first one is as good a guess as the others.
    wanted.count = count.unwrap_or(if routes { wanted.count } else { 1 });
    let board = Board::open(Path::new(path))?;
    let drawn = crate::roles::drawn(path, None)?;
    let (mut board, roles, own) = match ecad_finish::is_open(&board) {
        true => {
            let own = ecad_finish::ready(ecad_finish::marked(board), &drawn, true, layers)?;
            own.layers.iter().chain(&own.signals.told()).for_each(|l| println!("  {l}"));
            (own.board.clone(), own.roles.clone(), Some(own))
        }
        false if layers.is_some() => {
            return Err("--layers is only for a board that nobody has begun with".into());
        }
        false => {
            let roles = Roles::with_hints(&board, &drawn);
            (board, roles, None)
        }
    };
    let with_ground = |b: &mut Board| own.as_ref().map_or(Ok(()), |o| o.add_ground(b));
    if routes {
        let compute = Compute::new(Choice::default());
        let (all, is_stopped) = follow(seconds, |watch| {
            place_and_route_with(&board, &roles, &wanted, &compute, watch, &with_ground)
        });
        return routed(&all?, is_stopped, out, tells, &compute);
    }
    let found = arrange(&board, roles, &wanted, &|_| true);
    if found.is_empty() {
        println!("{NOTHING}");
        return Ok(ExitCode::SUCCESS);
    }
    for (i, f) in found.iter().enumerate() {
        let r = &f.report;
        println!(
            "layout {}: {} parts placed, about {:.0} mm of track and {:.0} vias{}",
            i + 1, r.movable, r.length, r.vias,
            if r.overflow > r.length * 0.02 { ", tight for this many layers" } else { "" },
        );
        tell(f, tells);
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
        let mut placed = board.clone();
        with_ground(&mut placed)?;
        std::fs::write(&name, placed.doc.write(Default::default()))?;
        ecad_classes::keep(&mut placed, &name)?;
        println!("wrote {}{}", name.display(), if old.is_empty() { "" } else { ", without the old tracks of these parts" });
        board.undo();
    }
    Ok(ExitCode::SUCCESS)
}

/// What there is to know about a layout. With `why`, also the reason for each part's place.
fn tell(f: &Proposal, why: bool) {
    if let Some(r) = &f.outline {
        let (w, h) = r.size();
        println!("  on a new board of {} x {} mm, as none was drawn", w as f64 / 1e6, h as f64 / 1e6);
    }
    let names = f.moves.iter().filter(|m| f.no_room.contains(&m.node)).map(|m| m.reference.as_str());
    let names: Vec<&str> = names.collect();
    if !names.is_empty() {
        println!("  no room for {}", names.join(", "));
    }
    let names = f.moves.iter().filter(|m| f.on_others.contains(&m.node)).map(|m| m.reference.as_str());
    let names: Vec<&str> = names.collect();
    if !names.is_empty() {
        println!("  something is in the way where a person wants {}", names.join(", "));
    }
    if why {
        let mut moves: Vec<_> = f.moves.iter().collect();
        moves.sort_by_key(|m| (m.reference.len(), &m.reference));
        for m in moves {
            println!("  {} goes {}", m.reference, m.reason);
        }
    }
}

/// Says what became of layouts that were routed, and writes the best one with its tracks.
fn routed(all: &[Trial], is_stopped: bool, out: Option<&str>, tells: bool, compute: &Compute) -> crate::Outcome {
    let Some(best) = all.first() else {
        println!("{}", if is_stopped { "stopped before there was a layout" } else { NOTHING });
        return Ok(ExitCode::from(u8::from(is_stopped)));
    };
    for (i, t) in all.iter().enumerate() {
        let (open, copper) = (t.routed.open.len(), &t.routed.copper);
        println!(
            "layout {}: {} of {} connections made, {:.0} mm of track and {} vias{}",
            i + 1, t.routed.wanted as usize - open, t.routed.wanted, copper.length().abs(), copper.vias.len(),
            if open > 0 && is_stopped { ", stopped early" } else { "" },
        );
        tell(&t.proposal, tells && i == 0);
    }
    if let Some(out) = out {
        let mut board = best.finished()?;
        let rules = Rules::load(&board, &Places::new(&board));
        ground_vias(&board, &rules, compute, &Watch::default()).add_to(&mut board)?;
        let poured = ecad_fill::refill(board.clone());
        board.edit("Fill zones", |e| poured.store(e))?;
        std::fs::write(out, board.doc.write(Default::default()))?;
        ecad_classes::keep(&mut board, Path::new(out))?;
        println!("wrote layout 1 with its tracks to {out}");
    }
    Ok(if best.routed.open.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
