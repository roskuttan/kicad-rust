//! Lays tracks from the command line.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Two parts with a pair of nets between them, a supply, and a pad on the back.
const BOARD: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (5 "F.SilkS" user))
(footprint "P" (layer "F.Cu") (uuid "f1") (at 10 10) (property "Reference" "J1" (at 0 0) (layer "F.SilkS") (uuid "r1"))
  (pad "1" smd rect (at 0 0) (size 1 0.4) (layers "F.Cu") (net "USB_D+") (uuid "a1"))
  (pad "2" smd rect (at 0 0.8) (size 1 0.4) (layers "F.Cu") (net "USB_D-") (uuid "a2"))
  (pad "3" smd rect (at 0 4) (size 1 1) (layers "F.Cu") (net "LED") (uuid "a3")))
(footprint "P" (layer "F.Cu") (uuid "f2") (at 30 10) (property "Reference" "U1" (at 0 0) (layer "F.SilkS") (uuid "r2"))
  (pad "1" smd rect (at 0 0) (size 1 0.4) (layers "F.Cu") (net "USB_D+") (uuid "b1"))
  (pad "2" smd rect (at 0 0.8) (size 1 0.4) (layers "F.Cu") (net "USB_D-") (uuid "b2"))
  (pad "3" smd rect (at 0 4) (size 1 1) (layers "B.Cu") (net "LED") (uuid "b3"))))"#;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether `ecad track` did it, and what it said.
fn track(board: &Path, words: &[&str]) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ecad"));
    let out = command.arg("track").arg(board).args(words).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn tracks_and_pairs_between_pads_and_points() {
    let folder = Folder(std::env::temp_dir().join(format!("ecad-cli-track-{}", std::process::id())));
    std::fs::create_dir_all(&folder.0).unwrap();
    let board = folder.0.join("board.kicad_pcb");
    std::fs::write(&board, BOARD).unwrap();
    let count = |what: &str| std::fs::read_to_string(&board).unwrap().matches(what).count();

    // What it can't do, it says, and changes nothing.
    for (words, says) in [
        (&["J1.3"][..], "two places"),
        (&["J1.9", "U1.3"], "J1 has no pad 9"),
        (&["J7.1", "U1.3"], "there is no part J7"),
        (&["J1.3", "U1.1"], "U1.1 belongs to USB_D+, and the track to LED"),
        (&["J1.3", "U1.3"], "it needs a via on the way"),
        (&["20,20", "U1.3"], "nothing to start at"),
        (&["J1.3", "--layer", "In1.Cu", "U1.3"], "no copper layer of the board"),
    ] {
        let (is_done, said) = track(&board, words);
        assert!(!is_done && said.contains(says), "{words:?}: {said}");
    }
    let (is_done, said) = track(&board, &["J1.1", "U1.1", "--width", "0.3", "--try"]);
    assert!(is_done && !said.contains("wrote"), "{said}");
    assert_eq!(std::fs::read_to_string(&board).unwrap(), BOARD);

    // Both lines of a pair, as they start next to each other.
    let (is_done, said) = track(&board, &["J1.1", "U1.1", "--width", "0.3"]);
    assert!(is_done && said.contains("USB_D+: 2") && said.contains("USB_D-: 2"), "{said}");
    assert!(said.contains("mm apart"), "{said}");

    // Over to the other side at a point.
    let (is_done, said) = track(&board, &["J1.3", "20,18", "via", "U1.3", "--width", "0.3"]);
    assert!(is_done && said.contains("LED") && said.contains("1 via"), "{said}");
    assert!(said.contains("0.3 mm wide\n"), "{said}");
    assert_eq!(count("(via"), 1);
    assert!(count("(width 0.3)") >= 2);
    let (is_done, said) = track(&board, &["J1.3", "U1.3"]);
    assert!(!is_done, "{said}");
}

#[test]
fn several_tracks_side_by_side() {
    let folder = Folder(std::env::temp_dir().join(format!("ecad-cli-group-{}", std::process::id())));
    std::fs::create_dir_all(&folder.0).unwrap();
    let board = folder.0.join("board.kicad_pcb");
    let pads = |part: &str| -> String {
        let pad = |i: usize| {
            let y = i as f64 * 0.8;
            format!(r#"(pad "{i}" smd rect (at 0 {y}) (size 1 0.4) (layers "F.Cu") (net "D{i}") (uuid "{part}{i}"))"#)
        };
        (1..=5).map(pad).collect()
    };
    let part = |name: &str, x: usize| {
        let named = format!(r#"(property "Reference" "{name}" (at 0 0) (layer "F.SilkS") (uuid "r{name}"))"#);
        format!(r#"(footprint "P" (layer "F.Cu") (uuid "{name}") (at {x} 10) {named} {})"#, pads(name))
    };
    let head = BOARD.split_once("(footprint").unwrap().0;
    std::fs::write(&board, format!("{head}{}{})", part("U1", 10), part("U2", 30))).unwrap();

    let (is_done, said) = track(&board, &["U1.1", "U2.1", "--together", "--try"]);
    assert!(is_done && (1..=5).all(|i| said.contains(&format!("D{i}: 20.00 mm"))), "{said}");
    let (is_done, said) = track(&board, &["U1.1", "U2.1", "--with", "U1.2,U1.4"]);
    assert!(is_done && said.contains("D2: ") && said.contains("D4: ") && !said.contains("D3: "), "{said}");
    let (is_done, said) = track(&board, &["U1.3", "U2.3", "--with", "U1.9"]);
    assert!(!is_done && said.contains("U1 has no pad 9"), "{said}");
}
