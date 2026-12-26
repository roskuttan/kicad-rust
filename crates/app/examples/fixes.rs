//! Tries what "Why?" offers to change on finished boards, and tells where a design check finds more
//! than before: `fixes BOARD...`

use ecad_advice::{Advisor, Because, Laid, Verdict};
use ecad_board::{Board, Layer};
use ecad_guide::Change;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::{BTreeMap, HashSet};

/// So many changes of each kind are tried on a board.
const MOST: usize = 40;

fn found(board: &Board) -> BTreeMap<String, usize> {
    let mut count = BTreeMap::new();
    for f in ecad_drc::check(board.clone(), true).findings {
        *count.entry(format!("{:?}", f.kind)).or_default() += 1;
    }
    count
}

/// Takes the copper off, moves parts away one at a time, and lets "Why?" bring them back. Gives how
/// many were moved, for how many it says so, and how many are fine again after its change.
fn astray(board: &Board) -> Result<[usize; 3], Box<dyn std::error::Error>> {
    let mut bare = board.clone();
    let tracks = board.tracks.iter().map(|t| t.node).chain(board.vias.iter().map(|v| v.node));
    // An area that is not filled anew would be in the way.
    let tracks: Vec<_> = tracks.chain(board.zones.iter().map(|z| z.node)).collect();
    bare.edit("", |e| e.delete(&tracks))?;
    let before = found(&bare);
    let is_flawed = |b: &Because| b.verdict == Verdict::Flaw;
    let why = |board: &Board, i: u32| {
        let rules = Rules::load(board, &Places::new(board));
        Advisor::new(board, &rules).parts(board, None).why(i)
    };
    let advisor = Advisor::new(&bare, &Rules::load(&bare, &Places::new(&bare)));
    let parts = advisor.parts(&bare, None);
    let helps = |i: &u32| {
        let is_bond = advisor.roles.bonds.iter().any(|b| b.from.part == *i);
        let all = parts.why(*i);
        is_bond && !bare.footprints[*i as usize].locked && !all.iter().any(is_flawed)
    };
    let all: Vec<u32> = (0..bare.footprints.len() as u32).filter(helps).collect();
    let mut count = [0; 3];
    for &i in all.iter().step_by(all.len().div_ceil(MOST).max(1)) {
        let part = &bare.footprints[i as usize];
        let at = part.transform.translate;
        // To the place of the part that is farthest away.
        let places = bare.footprints.iter().map(|f| f.transform.translate);
        let Some(to) = places.max_by(|a, b| a.distance(at).total_cmp(&b.distance(at))) else {
            continue;
        };
        let mut new = bare.clone();
        new.edit("", |e| e.translate(&[part.node], to - at))?;
        count[0] += 1;
        let Some(flaw) = why(&new, i).into_iter().find(is_flawed) else { continue };
        if flaw.fix.as_ref().is_some_and(|f| !f.label.starts_with("Move")) {
            continue;
        }
        count[1] += 1;
        let Some(fix) = flaw.fix else { continue };
        let Change::Board(change) = &fix.change else { continue };
        new.edit(&fix.label, |e| change(e))?;
        if !why(&new, i).iter().any(is_flawed) {
            count[2] += 1;
        }
        let was = |kind: &str| before.get(kind).copied().unwrap_or(0);
        // Names are put right by hand.
        let is_worse = |(k, n): &(&String, &usize)| **n > was(k) && !k.starts_with("Silk");
        for (kind, now) in found(&new).iter().filter(is_worse) {
            println!("  [{}] {kind}: {} to {now}", fix.label, was(kind));
        }
    }
    Ok(count)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for file in std::env::args().skip(1) {
        let board = Board::open(file.as_ref())?;
        let advisor = Advisor::new(&board, &Rules::load(&board, &Places::new(&board)));
        let before = found(&board);
        let tracks = board.tracks.iter().map(Laid::Track);
        let every: Vec<Laid> = tracks.chain(board.vias.iter().map(Laid::Via)).collect();
        let mut told = HashSet::new();
        let mut tried: BTreeMap<String, usize> = BTreeMap::new();
        for (laid, because) in advisor.reasons(&board, None, &every, &|l: Layer| l.name()) {
            for b in because {
                let Some(fix) = &b.fix else { continue };
                let Change::Board(change) = &fix.change else { continue };
                let kind = fix.label.split(' ').next().unwrap_or_default();
                let count = tried.entry(kind.to_owned()).or_default();
                if *count >= MOST || !told.insert((laid.net(), b.says.clone())) {
                    continue;
                }
                *count += 1;
                let mut new = board.clone();
                new.edit(&fix.label, |e| change(e))?;
                let was = |kind: &str| before.get(kind).copied().unwrap_or(0);
                for (kind, now) in found(&new).iter().filter(|(k, n)| **n > was(k)) {
                    let at = laid.at();
                    let (x, y) = (f64::from(at.x) / 1e6, f64::from(at.y) / 1e6);
                    println!("  {x:.2},{y:.2} [{}] {kind}: {} to {now}", fix.label, was(kind));
                }
            }
        }
        println!("{file}: {tried:?}");
        let [moved, told, better] = astray(&board)?;
        println!("  {moved} parts moved away: {told} told, {better} brought back");
    }
    Ok(())
}
