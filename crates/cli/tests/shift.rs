//! Moves parts with their tracks from the command line.

use ecad_geom::pt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// R1 with a track to J1, a track of another net below it, and a locked one further down.
const BOARD: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (5 "F.SilkS" user))
(gr_rect (start 0 0) (end 50 30) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts") (uuid "d"))
(footprint "P" (layer "F.Cu") (uuid "f1") (at 5 10) (property "Reference" "J1" (at 0 0) (layer "F.SilkS") (uuid "r1"))
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "A") (uuid "a1"))
  (pad "2" smd rect (at 0 4) (size 1 1) (layers "F.Cu") (net "B") (uuid "a2"))
  (pad "3" smd rect (at 0 12) (size 1 1) (layers "F.Cu") (net "C") (uuid "a3")))
(footprint "P" (layer "F.Cu") (uuid "f2") (at 20 10) (property "Reference" "R1" (at 0 0) (layer "F.SilkS") (uuid "r2"))
  (property "Placement" "at 20 10" (at 0 0) (layer "F.SilkS") (uuid "w2"))
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "A") (uuid "b1")))
(footprint "P" (layer "F.Cu") (locked yes) (uuid "f3") (at 40 14) (property "Reference" "J2" (at 0 0) (layer "F.SilkS") (uuid "r3"))
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "B") (uuid "c1")))
(segment (start 5 10) (end 20 10) (width 0.3) (layer "F.Cu") (net "A") (uuid "s1"))
(segment (start 5 14) (end 40 14) (width 0.3) (layer "F.Cu") (net "B") (uuid "s2"))
(segment (start 5 22) (end 48 22) (width 0.3) (layer "F.Cu") (net "C") (locked yes) (uuid "s3")))"#;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether `ecad move` did it, and what it said.
fn shift(board: &Path, words: &[&str]) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ecad"));
    let out = command.arg("move").arg(board).args(words).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn a_part_takes_its_tracks_along() {
    let folder = Folder(std::env::temp_dir().join(format!("ecad-cli-move-{}", std::process::id())));
    std::fs::create_dir_all(&folder.0).unwrap();
    let board = folder.0.join("board.kicad_pcb");
    std::fs::write(&board, BOARD).unwrap();
    let read = || ecad_board::Board::open(&board).unwrap();
    let place = || read().footprint("R1").unwrap().transform.translate;

    // What it can't do, it says, and changes nothing.
    for (words, says) in [
        (&["to", "20,10"][..], "which part"),
        (&["R1"], "to where"),
        (&["R7", "by", "1,1"], "no part R7"),
        (&["J2", "by", "1,1"], "locked"),
        (&["R1", "to", "20,10"], "already"),
        (&["R1", "to", "20"], "a point"),
        (&["R1", "--spin"], "what is --spin"),
        (&["R1", "to", "20,22"], "without trouble"),
    ] {
        let (is_done, said) = shift(&board, words);
        assert!(!is_done && said.contains(says), "{words:?}: {said}");
    }
    let (is_done, said) = shift(&board, &["R1", "by", "0,4", "--try"]);
    assert!(is_done && !said.contains("wrote"), "{said}");
    assert_eq!(std::fs::read_to_string(&board).unwrap(), BOARD);

    // Onto the track of the other net, which makes way.
    let (is_done, said) = shift(&board, &["r1", "by", "0,4"]);
    assert!(is_done && said.contains("pushed") && said.contains("new place is kept"), "{said}");
    assert!(std::fs::read_to_string(&board).unwrap().contains("\"at 20 14 front"));
    assert_eq!(place(), pt(20_000_000, 14_000_000));
    let found = ecad_drc::check(read(), true).findings;
    let bad = [ecad_drc::Kind::Clearance, ecad_drc::Kind::ShortingItems, ecad_drc::Kind::UnconnectedItems];
    assert!(found.iter().all(|f| !bad.contains(&f.kind)), "{found:?}");

    // Turned and on the other side, in its place.
    let (is_done, said) = shift(&board, &["R1", "--turn", "90", "--flip"]);
    assert!(is_done, "{said}");
    assert_eq!(place(), pt(20_000_000, 14_000_000));
    assert_eq!(read().footprint("R1").unwrap().side, ecad_board::Layer::B_CU);
    let found = ecad_drc::check(read(), true).findings;
    assert!(found.iter().all(|f| !bad.contains(&f.kind)), "{found:?}");

    // Onto the locked track only if one insists.
    let (is_done, said) = shift(&board, &["R1", "to", "20,22", "--flip", "--anyway"]);
    assert!(is_done && said.contains("shorting"), "{said}");
}
