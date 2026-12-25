//! Small boards for tests.

use ecad_board::Board;
use ecad_drc::{Finding, Kind, check};
use std::path::Path;

const LAYERS: &str = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user)
    (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user) (35 "F.Fab" user))"#;

/// A board that has a file with these rules next to it.
pub fn board(name: &str, rules: &str, items: &str) -> Board {
    // Boards that need other layers bring their own.
    let layers = if items.starts_with("(layers") { "" } else { LAYERS };
    let mut board = Board::parse(format!("(kicad_pcb (version 20260206) {layers} {items})")).unwrap();
    board.path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name).with_extension("kicad_pcb");
    std::fs::write(board.path.with_extension("kicad_dru"), format!("(version 1) {rules}")).unwrap();
    board
}

#[allow(dead_code)] // Some tests look at the whole answer.
/// What is found on it.
pub fn findings(name: &str, rules: &str, items: &str, wanted: &[Kind]) -> Vec<Finding<Kind>> {
    let checked = check(board(name, rules, items), true);
    assert!(checked.rule_error.is_none());
    checked.findings.into_iter().filter(|f| wanted.contains(&f.kind)).collect()
}

#[allow(dead_code)]
pub fn messages(found: &[Finding<Kind>]) -> Vec<&str> {
    found.iter().map(|f| &f.message[..]).collect()
}

#[allow(dead_code)] // Not every test asks where.
pub fn at(found: &Finding<Kind>) -> (i32, i32) {
    (found.at.x, found.at.y)
}
