//! Makes tracks longer from the command line.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Three straight tracks of 30, 27 and 20 mm, with room between them, and one that is not
/// connected all the way.
const BOARD: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (5 "F.SilkS" user))
(footprint "P" (layer "F.Cu") (uuid "f1") (at 10 10) (property "Reference" "J1" (at 0 0) (layer "F.SilkS") (uuid "r1"))
  (pad "1" smd rect (at 0 0) (size 0.4 0.4) (layers "F.Cu") (net "/BUS.D0") (uuid "a1"))
  (pad "2" smd rect (at 0 10) (size 0.4 0.4) (layers "F.Cu") (net "/BUS.D1") (uuid "a2"))
  (pad "3" smd rect (at 0 20) (size 0.4 0.4) (layers "F.Cu") (net "/BUS.D2") (uuid "a3"))
  (pad "4" smd rect (at 0 30) (size 0.4 0.4) (layers "F.Cu") (net "LED") (uuid "a4")))
(footprint "P" (layer "F.Cu") (uuid "f2") (at 40 10) (property "Reference" "U1" (at 0 0) (layer "F.SilkS") (uuid "r2"))
  (pad "1" smd rect (at 0 0) (size 0.4 0.4) (layers "F.Cu") (net "/BUS.D0") (uuid "b1"))
  (pad "2" smd rect (at -3 10) (size 0.4 0.4) (layers "F.Cu") (net "/BUS.D1") (uuid "b2"))
  (pad "3" smd rect (at -10 20) (size 0.4 0.4) (layers "F.Cu") (net "/BUS.D2") (uuid "b3"))
  (pad "4" smd rect (at 0 30) (size 0.4 0.4) (layers "F.Cu") (net "LED") (uuid "b4")))
(segment (start 10 10) (end 40 10) (width 0.2) (layer "F.Cu") (net "/BUS.D0") (uuid "t1"))
(segment (start 10 20) (end 37 20) (width 0.2) (layer "F.Cu") (net "/BUS.D1") (uuid "t2"))
(segment (start 10 30) (end 30 30) (width 0.2) (layer "F.Cu") (net "/BUS.D2") (uuid "t3"))
(segment (start 10 40) (end 20 40) (width 0.2) (layer "F.Cu") (net "LED") (uuid "t4")))"#;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether `ecad tune` did it, and what it said.
fn tune(board: &Path, words: &[&str]) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ecad"));
    let out = command.arg("tune").arg(board).args(words).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn makes_nets_equally_long() {
    let folder = Folder(std::env::temp_dir().join(format!("ecad-cli-tune-{}", std::process::id())));
    std::fs::create_dir_all(&folder.0).unwrap();
    let board = folder.0.join("board.kicad_pcb");
    std::fs::write(&board, BOARD).unwrap();
    let text = || std::fs::read_to_string(&board).unwrap();

    for (words, says) in [
        (&["CLK"][..], "no net fits CLK"),
        (&["--to", "31"], "--to needs the nets"),
        (&["D?", "--to", "long"], "long is no length"),
        (&["D?", "--shape", "spiral"], "the shapes are accordion"),
        (&["D?", "--fast"], "there is no option --fast"),
    ] {
        let (is_done, said) = tune(&board, words);
        assert!(!is_done && said.contains(says), "{words:?}: {said}");
    }
    // Nothing asks for a length here.
    let (is_done, said) = tune(&board, &[]);
    assert!(is_done && said.contains("nothing on this board"), "{said}");
    let (is_done, said) = tune(&board, &["D?", "LED", "--list"]);
    assert!(is_done && said.contains("1 of 4 right"), "{said}");
    assert!(said.contains("/BUS.D1: 27.000 mm: 2.990 mm too short"), "{said}");
    assert!(said.contains("LED: not connected all the way yet"), "{said}");
    let (is_done, said) = tune(&board, &["D?", "--try"]);
    assert!(is_done && said.contains("3 of 3 right, 1 before"), "{said}");
    assert_eq!(text(), BOARD);

    // As long as the longest, and the longest stays as it is.
    let (is_done, said) = tune(&board, &["d*"]);
    assert!(is_done && said.contains("3 of 3 right, 1 before"), "{said}");
    assert!(said.contains("/BUS.D2: 30.0") && said.contains(", was 20.000"), "{said}");
    let shapes = || text().matches("(type tuning_pattern)").count();
    assert_eq!(shapes(), 2, "{said}");
    // Once more has nothing to do.
    let old = text();
    let (is_done, said) = tune(&board, &["D?"]);
    assert!(is_done && said.contains("3 of 3 right") && !said.contains("wrote"), "{said}");
    assert_eq!(text(), old);

    // To a length, with shapes of another kind instead of those that are there.
    let (is_done, said) = tune(&board, &["D?", "--to", "36", "--shape", "trombone", "--again"]);
    assert!(is_done && said.contains("3 of 3 right, 0 before"), "{said}");
    assert!(said.contains("2 shapes taken off"), "{said}");
    assert_eq!((shapes(), text().matches("(shape \"trombone\")").count()), (3, 3));

    // What is too long can't get shorter, and it says so.
    let (is_done, said) = tune(&board, &["D0", "--to", "25"]);
    assert!(is_done && said.contains("too long, also when straight"), "{said}");
    assert_eq!(shapes(), 2, "the shape that made it longer still is gone");
}
