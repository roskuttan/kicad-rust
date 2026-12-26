//! Checks on finished boards whether each capacitor is given to the chip that people put it beside.
//! The places on the board are not used to find that chip, so this says how good the guess is for a
//! board that is made from its schematic alone.
//!
//!     owners BOARD... [--all] [--bare]
//!
//! `--all` lists the wrong ones, `--bare` does without the schematic beside the board.

use ecad_board::Board;
use ecad_roles::{BondKind, Drawn, Kind, PadRef, Roles};
use ecad_schematic::Design;
use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

/// A chip counts as the right one if it is at most this much further away than the nearest one, in
/// millimetres and as a factor, as some capacitors stand between two chips.
const ABOUT: (f64, f64) = (2.0, 1.5);

fn main() -> Result<(), Box<dyn Error>> {
    let has = |option: &str| std::env::args().any(|a| a == option);
    let (show_all, is_bare) = (has("--all"), has("--bare"));
    println!("{:28} {:>10} {:>6} {:>8} {:>8} {:>8}", "board", "capacitors", "right", "mean mm", "best mm", "> 10 mm");
    let mut sum = [0.0; 5];
    for path in std::env::args().skip(1).filter(|a| !a.starts_with("--")) {
        let path = Path::new(&path);
        let board = Board::open(path)?;
        // The board alone knows the sheet of a part, but not where it is drawn there.
        let hints = match is_bare {
            true => Drawn::default(),
            false => Design::load(&path.with_extension("kicad_sch")).map(|d| Drawn::of(&d)).unwrap_or_default(),
        };
        let roles = Roles::with_hints(&board, &hints);
        let at = |r: PadRef| board.footprints[r.part as usize].pads[r.pad as usize].position;
        let far = |a: PadRef, b: PadRef| at(a).distance(at(b)) / 1e6;
        let mut own = [0.0; 5];
        let mut wrong: BTreeMap<(String, String), usize> = BTreeMap::new();
        for b in roles.bonds.iter().filter(|b| matches!(b.kind, BondKind::Decoupling | BondKind::Bulk)) {
            let net = roles.pad(b.from).net;
            let is_chip = |r: &&PadRef| matches!(roles.part(**r).kind, Kind::Chip | Kind::Regulator);
            let chips = || roles.nets[net.0 as usize].pads.iter().filter(is_chip);
            let Some(nearest) = chips().min_by(|p, q| far(b.from, **p).total_cmp(&far(b.from, **q))) else { continue };
            // Large ones may belong to a connector or an inductor.
            if !is_chip(&&b.to) {
                continue;
            }
            let least = far(b.from, *nearest);
            let given = chips().filter(|r| r.part == b.to.part).map(|&r| far(b.from, r)).fold(f64::INFINITY, f64::min);
            let is_right = given <= (least * ABOUT.1).max(least + ABOUT.0);
            let is_far = f64::from(u8::from(given > 10.0));
            for (s, v) in own.iter_mut().zip([1.0, f64::from(u8::from(is_right)), given, least, is_far]) {
                *s += v;
            }
            if !is_right {
                let name = |r: PadRef| roles.part(r).reference.clone();
                *wrong.entry((name(*nearest), name(b.to))).or_default() += 1;
            }
        }
        show(&path.file_stem().unwrap_or_default().to_string_lossy(), &own);
        sum.iter_mut().zip(own).for_each(|(s, v)| *s += v);
        if show_all {
            let mut wrong: Vec<_> = wrong.into_iter().collect();
            wrong.sort_by_key(|w| std::cmp::Reverse(w.1));
            for ((is, given), n) in wrong.iter().take(25) {
                println!("    {n} beside {is} given to {given}");
            }
        }
    }
    show("all", &sum);
    Ok(())
}

fn show(name: &str, s: &[f64; 5]) {
    let n = s[0].max(1.0);
    println!("{name:28.28} {:10} {:5.0}% {:8.1} {:8.1} {:8}", s[0], 100.0 * s[1] / n, s[2] / n, s[3] / n, s[4]);
}
