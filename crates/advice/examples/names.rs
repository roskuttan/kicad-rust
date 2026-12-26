//! Lists what the check of printed names finds on boards, to see how often it is wrong.
//! `cargo run --release -p ecad-advice --example names -- [--fix] BOARDS`. With `--fix` it also makes all the changes that
//! are offered, and looks again.

use ecad_board::Board;
use ecad_roles::Roles;
use std::collections::BTreeMap;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    let mut boards = 0;
    let fixes = std::env::args().any(|a| a == "--fix");
    for path in std::env::args().skip(1).filter(|a| a != "--fix") {
        let Ok(mut board) = Board::parse(std::fs::read_to_string(&path)?) else { continue };
        boards += 1;
        let tips = ecad_advice::names(&board, &Roles::of(&board));
        let mut kinds: Vec<&str> = tips.iter().map(|t| t.key).collect();
        kinds.dedup();
        kinds.iter().for_each(|k| *count.entry(k).or_default() += 1);
        for t in &tips {
            let fix = t.fix.as_ref().map_or(String::new(), |f| format!(" [{}]", f.label));
            println!("{path}\n  {}: {}{fix}\n    {}", t.key, t.title, t.says);
        }
        for change in tips.iter().filter_map(|t| t.fix.as_ref()).filter(|_| fixes) {
            let ecad_guide::Change::Board(change) = &change.change else { continue };
            board.edit("Names", |e| change(e))?;
        }
        if fixes && tips.iter().any(|t| t.fix.is_some()) {
            let left = ecad_advice::names(&board, &Roles::of(&board));
            let left: Vec<&str> = left.iter().filter(|t| t.fix.is_some() || t.key == "name-beside-other").map(|t| t.title.as_str()).collect();
            println!("    then: {}", if left.is_empty() { "nothing left".into() } else { left.join("; ") });
        }
    }
    println!("{boards} boards");
    count.iter().for_each(|(k, n)| println!("{n:5} boards with {k}"));
    Ok(())
}
