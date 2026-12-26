//! One edge on small boards of four layers: how high, how late, and what is left of quick changes.

use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_channel::{Drive, Step, steps};
use ecad_rules::{NoShapes, Rules};

/// Two chips 60 mm apart, with a track that has about 50 ohms, 0.2 mm over its plane.
fn board() -> Board {
    let whole = "(xy 1 1) (xy 119 1) (xy 119 59) (xy 1 59)";
    let chip = |name: &str, x: f64| {
        format!(
            r#"(footprint "Package_DFN:QFN-56" (layer "F.Cu") (at {x} 20) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "CHIP" (at 0 0) (layer "F.Fab"))
            (pad "1" smd rect (at 0 0) (size 0.3 0.2) (layers "F.Cu") (net "/LINE") (pinfunction "PA1") (pintype "bidirectional"))
            (pad "2" smd rect (at 0 3) (size 0.3 0.2) (layers "F.Cu") (net "GND") (pinfunction "GND") (pintype "passive")))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (setup (stackup
            (layer "F.Cu" (type "copper") (thickness 0.035))
            (layer "dielectric 1" (type "prepreg") (thickness 0.2) (epsilon_r 4.3) (loss_tangent 0.02))
            (layer "In1.Cu" (type "copper") (thickness 0.0175))
            (layer "dielectric 2" (type "core") (thickness 1.1) (epsilon_r 4.4) (loss_tangent 0.02))
            (layer "In2.Cu" (type "copper") (thickness 0.0175))
            (layer "dielectric 3" (type "prepreg") (thickness 0.2) (epsilon_r 4.3) (loss_tangent 0.02))
            (layer "B.Cu" (type "copper") (thickness 0.035))))
        (gr_rect (start 0 0) (end 120 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {}{}
        (segment (start 10 20) (end 70 20) (width 0.36) (layer "F.Cu") (net "/LINE"))
        (zone (net "GND") (layer "In1.Cu") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
            (fill yes) (polygon (pts {whole})) (filled_polygon (layer "In1.Cu") (pts {whole}))))"#,
        chip("U1", 10.0),
        chip("U2", 70.0),
    );
    Board::parse(text).unwrap()
}

/// From the first chip to the second one.
fn step(board: &Board, drive: Drive) -> Step {
    let advisor = Advisor::new(board, &Rules::load(board, &NoShapes));
    let net = board.nets.iter().position(|n| &**n == "/LINE").unwrap();
    let all = steps(&advisor, board, NetId(net as u32), Some(drive));
    assert_eq!(all.len(), 2, "both ways");
    all.into_iter().find(|s| board.footprints[s.from as usize].reference() == "U1").unwrap()
}

const QUICK: Drive = Drive { ohms: 50.0, edge: 0.3e-9, farads: 0.1e-12 };

#[test]
fn a_chip_as_strong_as_its_line_makes_a_clean_edge() {
    let own = step(&board(), QUICK);
    let shape = own.shape();
    assert!((own.end() - 1.0).abs() < 0.01, "{}", own.end());
    assert!(shape.over < 0.05 && shape.back < 0.07 && !shape.is_twice, "{shape:?}");
    // 60 mm at 5.7 to 6 ps for each, and 30 ps in both chips.
    assert!((0.38e-9..0.46e-9).contains(&shape.late), "{shape:?}");
    assert!(own.at(-1e-9) == 0.0 && own.at(1.0) == own.end());
}

/// The first wave of a strong chip is 50 / 60 V, and doubles at an open end. Then it comes back upside down.
#[test]
fn a_strong_chip_rings() {
    let shape = step(&board(), Drive { ohms: 10.0, ..QUICK }).shape();
    assert!((shape.over - 0.667).abs() < 0.08, "{shape:?}");
    assert!((shape.back - 0.444).abs() < 0.08, "{shape:?}");
    assert!(shape.calm > 2.5e-9);
}

#[test]
fn many_edges_add_up() {
    let own = step(&board(), QUICK);
    let late = own.shape().late;
    // Up at 10 ns to 3.3 V, down at 20 ns.
    let changes = [(10e-9, 3.3), (20e-9, 0.0)];
    let seen = own.follow(0.0, &changes, &[5e-9, 10e-9 + late, 18e-9, 20e-9 + late, 40e-9]);
    for (seen, known) in seen.iter().zip([0.0, 1.65, 3.3, 1.65, 0.0]) {
        assert!((seen - known).abs() < 0.12, "{seen} {known}");
    }
    // A blink that is much shorter than the edge does not get through.
    let blink = own.follow(0.0, &[(10e-9, 3.3), (10.02e-9, 0.0)], &[10e-9 + late, 10.1e-9 + late]);
    assert!(blink.iter().all(|v| *v < 0.5), "{blink:?}");
}
