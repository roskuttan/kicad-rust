//! Leads the pads of a chip out from the command line.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A chip of 6 by 6 balls and a connector with a pad for each of them. The pads in the middle are
/// ground, which has a layer of its own.
fn board() -> String {
    let (mut chip, mut others) = (String::new(), String::new());
    for i in 0..36 {
        let (x, y) = (i % 6, i / 6);
        let is_deep = (2..4).contains(&x) && (2..4).contains(&y);
        let net = if is_deep { "GND".to_owned() } else { format!("S{i}") };
        let row = (b'A' + y as u8) as char;
        chip += &format!(
            r#"(pad "{row}{}" smd circle (at {:.1} {:.1}) (size 0.4 0.4) (layers "F.Cu" "F.Mask") (net "{net}"))"#,
            x + 1, f64::from(x) * 0.8, f64::from(y) * 0.8
        );
        others += &format!(
            r#"(pad "{}" smd rect (at {} 0) (size 0.6 1) (layers "F.Cu" "F.Mask") (net "{net}"))"#,
            i + 1, f64::from(i)
        );
    }
    format!(
        r#"(kicad_pcb (version 20260710) (generator "x")
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (5 "F.SilkS" user) (1 "F.Mask" user))
        (gr_rect (start 0 0) (end 50 40) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))
        (footprint "B" (layer "F.Cu") (at 20 20) (property "Reference" "U1" (at 0 0) (layer "F.SilkS")) {chip})
        (footprint "J" (layer "F.Cu") (at 5 35) (property "Reference" "J1" (at 0 0) (layer "F.SilkS")) {others})
        (zone (net "GND") (layer "In1.Cu") (hatch edge 0.5) (connect_pads (clearance 0.1)) (min_thickness 0.1)
          (fill yes (thermal_gap 0.2) (thermal_bridge_width 0.2)) (polygon (pts (xy 1 1) (xy 49 1) (xy 49 39) (xy 1 39)))))"#
    )
}

const PROJECT: &str = r#"{"board":{"design_settings":{"rules":{"min_track_width":0.1,"min_via_diameter":0.4,"min_through_hole_diameter":0.2,"min_hole_clearance":0.15,"min_hole_to_hole":0.2,"min_via_annular_width":0.1}}},
    "net_settings":{"classes":[{"name":"Default","clearance":0.1,"track_width":0.1,"via_diameter":0.5,"via_drill":0.25}]}}"#;

fn fanout(board: &Path, words: &[&str]) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ecad"));
    let out = command.arg("fanout").arg(board).args(words).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn a_chip_is_led_out() {
    let folder = Folder(std::env::temp_dir().join(format!("ecad-cli-fanout-{}", std::process::id())));
    std::fs::create_dir_all(&folder.0).unwrap();
    let file = folder.0.join("board.kicad_pcb");
    let text = board();
    std::fs::write(&file, &text).unwrap();
    std::fs::write(folder.0.join("board.kicad_pro"), PROJECT).unwrap();
    let read = || ecad_board::Board::open(&file).unwrap();

    for (words, says) in [
        (&[][..], "which part"),
        (&["U7"], "no part U7"),
        (&["U1.Z9"], "no pad Z9"),
        (&["U1", "--via", "0.2/0.4"], "a diameter and a hole"),
        (&["U1", "--width", "wide"], "no length"),
        (&["U1", "--layers", "F.Silk"], "F.Silk"),
        (&["U1", "--spin"], "what is --spin"),
    ] {
        let (is_done, said) = fanout(&file, words);
        assert!(!is_done && said.contains(says), "{words:?}: {said}");
    }

    // One layer is not enough: it names the pads that stay, why, and what would help.
    let (is_done, said) = fanout(&file, &["U1", "--layers", "F.Cu", "--width", "0.3", "--try"]);
    assert!(is_done && said.contains("no way out for") && said.contains("tried: "), "{said}");
    assert!(said.contains("(--in-pads)") || said.contains("(leave out --"), "{said}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);

    // A single pad, and then the rest around it. Named twice is not led out twice.
    let (is_done, said) = fanout(&file, &["U1.B2", "u1.B2"]);
    assert!(is_done && said.contains("the pad is led out") && said.contains("wrote"), "{said}");
    let (is_done, said) = fanout(&file, &["U1"]);
    assert!(is_done && said.contains("all 35 pads are led out") && said.contains("In1.Cu"), "{said}");
    let found = ecad_drc::check(read(), true).findings;
    let bad = [ecad_drc::Kind::Clearance, ecad_drc::Kind::ShortingItems, ecad_drc::Kind::HoleClearance, ecad_drc::Kind::TracksCrossing];
    assert!(found.iter().all(|f| !bad.contains(&f.kind)), "{found:?}");
    let (is_done, said) = fanout(&file, &["U1"]);
    assert!(is_done && said.contains("nothing to lead out") && !said.contains("wrote"), "{said}");
}
