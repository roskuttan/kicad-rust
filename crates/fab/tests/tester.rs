//! The file for the electrical test, on a board with all kinds of places.

use ecad_board::Board;
use ecad_fab::{Job, Stamp, test_points};
use ecad_geom::Pt;

const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test") (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user))
  (net 0 "") (net 1 "/Supply/Regulator/OUT") (net 2 "gnd") (net 3 "GND")
  (footprint "Lib:Part" (layer "F.Cu") (uuid "a") (at 25.4 25.4 90)
    (property "Reference" "U1" (at 0 -3) (layer "F.Cu") (effects (font (size 1 1))))
    (pad "1" smd rect (at 0 0 90) (size 1.27 2.54) (layers "F.Cu" "F.Mask") (net 1 "/Supply/Regulator/OUT"))
    (pad "2" thru_hole circle (at 2.54 0 90) (size 1.27 1.27) (drill 0.635) (layers "*.Cu" "*.Mask") (net 2 "gnd"))
    (pad "3" np_thru_hole circle (at 5.08 0 90) (size 1.27 1.27) (drill 1.27) (layers "*.Cu" "*.Mask")))
  (via blind (at 50.8 25.4) (size 0.635) (drill 0.254) (layers "F.Cu" "In1.Cu") (net 3) (uuid "b"))
)"#;

#[test]
fn lists_where_nets_can_be_touched() {
    let board = Board::parse(BOARD).unwrap();
    let job = Job { board: &board, name: "p", stamp: &Stamp::now() };
    let text = test_points(&job, Pt::default()).text;
    assert!(text.lines().all(|l| l.len() == 80), "{text}");
    let lines: Vec<&str> = text.lines().skip(6).map(str::trim_end).collect();
    // Two nets that differ only in small letters get other names, as does one with a long name.
    let all = [
        "P  NNAMEM0000 /Supply/Regulator/OUT",
        "P  NNAMEM0001 GND",
        "P  NNAMEM0002 gnd",
        "327M0000            U1    -1          A01X+010000Y-010000X0500Y1000R270 S2",
        "307M0001            VIA        MD0100PA01X+020000Y-010000               S3L01L02",
        "027M0001            VIA               A01X+020000Y-010000X0250Y0000R000 S3",
        "317M0002            U1    -2    D0250PA00X+010000Y-009000X0500Y0000R270 S0",
        "367N/C              U1         MD0500UA00X+010000Y-008000X0500Y0000R270 S0",
        "999",
    ];
    for (line, wanted) in lines.iter().zip(all) {
        assert_eq!(*line, wanted);
    }
    assert_eq!(lines.len(), all.len());
}
