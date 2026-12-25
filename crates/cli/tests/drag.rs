//! Drags tracks from the command line.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A pair between two parts, a track below it, and a via at the end of that.
const BOARD: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (5 "F.SilkS" user))
(footprint "P" (layer "F.Cu") (uuid "f1") (at 10 10) (property "Reference" "J1" (at 0 0) (layer "F.SilkS") (uuid "r1"))
  (pad "1" smd rect (at 0 0) (size 1 0.4) (layers "F.Cu") (net "USB_D+") (pinfunction "D+") (uuid "a1"))
  (pad "2" smd rect (at 0 0.6) (size 1 0.4) (layers "F.Cu") (net "USB_D-") (pinfunction "D-") (uuid "a2"))
  (pad "3" smd rect (at 0 3) (size 1 1) (layers "F.Cu") (net "LED") (uuid "a3")))
(footprint "P" (layer "F.Cu") (uuid "f2") (at 40 10) (property "Reference" "U1" (at 0 0) (layer "F.SilkS") (uuid "r2"))
  (pad "1" smd rect (at 0 0) (size 1 0.4) (layers "F.Cu") (net "USB_D+") (pinfunction "D+") (uuid "b1"))
  (pad "2" smd rect (at 0 0.6) (size 1 0.4) (layers "F.Cu") (net "USB_D-") (pinfunction "D-") (uuid "b2")))
(segment (start 10 10) (end 40 10) (width 0.2) (layer "F.Cu") (net "USB_D+") (uuid "s1"))
(segment (start 10 10.6) (end 40 10.6) (width 0.2) (layer "F.Cu") (net "USB_D-") (uuid "s2"))
(segment (start 10 13) (end 35 13) (width 0.3) (layer "F.Cu") (net "LED") (uuid "s3"))
(segment (start 25 9) (end 25 20) (width 0.3) (layer "B.Cu") (net "LED") (uuid "s4"))
(segment (start 5 20) (end 45 20) (width 0.3) (layer "F.Cu") (net "GND") (locked yes) (uuid "s5"))
(via (at 35 13) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "LED") (uuid "v1")))"#;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether `ecad drag` did it, and what it said.
fn drag(board: &Path, words: &[&str]) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ecad"));
    let out = command.arg("drag").arg(board).args(words).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn a_pair_a_single_track_and_a_via() {
    let folder = Folder(std::env::temp_dir().join(format!("ecad-cli-drag-{}", std::process::id())));
    std::fs::create_dir_all(&folder.0).unwrap();
    let board = folder.0.join("board.kicad_pcb");
    std::fs::write(&board, BOARD).unwrap();
    let read = || ecad_board::Board::open(&board).unwrap();
    // The height of the longest level track of a net.
    let height = |net: &str| {
        let board = read();
        let tracks = board.tracks.iter().filter(|t| board.nets[t.net.0 as usize] == net);
        let level = tracks.filter(|t| t.start.y == t.end.y);
        level.max_by_key(|t| (t.start.x - t.end.x).abs()).unwrap().start.y
    };

    // What it can't do, it says, and changes nothing.
    for (words, says) in [
        (&["20,10"][..], "to where"),
        (&["20,16", "20,17"], "no track or via at 20,16"),
        (&["25,13", "25,15"], "tracks on F.Cu and B.Cu"),
        (&["20,20", "20,21"], "locked"),
        (&["20,10", "20,10"], "already"),
        (&["20,13", "by", "0,9"], "gets as near as"),
    ] {
        let (is_done, said) = drag(&board, words);
        assert!(!is_done && said.contains(says), "{words:?}: {said}");
    }
    assert_eq!(std::fs::read_to_string(&board).unwrap(), BOARD);

    // Both lines of the pair, which push the other track.
    let (is_done, said) = drag(&board, &["20,10", "by", "0,2"]);
    assert!(is_done && said.contains("USB_D+ and USB_D-") && said.contains("pushed"), "{said}");
    assert_eq!((height("USB_D+"), height("USB_D-")), (12_000_000, 12_600_000));
    assert!(height("LED") > 13_000_000, "{}", height("LED"));

    // One line, and what else is named.
    let (is_done, said) = drag(&board, &["20,12", "20,8", "--single"]);
    assert!(is_done && said.starts_with("USB_D+: "), "{said}");
    assert_eq!((height("USB_D+"), height("USB_D-")), (8_000_000, 12_600_000));
    let (is_done, said) = drag(&board, &["35,13", "36,15", "--with", "20,8", "--try"]);
    assert!(is_done && said.contains("LED and USB_D+") && !said.contains("wrote"), "{said}");
    let (is_done, said) = drag(&board, &["35,13", "36,15"]);
    assert!(is_done && read().vias[0].position == ecad_geom::pt(36_000_000, 15_000_000), "{said}");

    // As far as there is room.
    let (is_done, said) = drag(&board, &["20,12.6", "by", "0,12", "--far"]);
    assert!(is_done && said.contains("short of it"), "{said}");
}
