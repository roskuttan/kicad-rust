//! Tries what "Why?" offers to change on finished boards, and tells where a design check finds more
//! than before: `fixes BOARD...`

use ecad_advice::{Advisor, Laid};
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
    }
    Ok(())
}
