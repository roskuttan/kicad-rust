//! Coils of tracks on a board.

use ecad_advice::Advisor;
use ecad_antenna::{Coil, coils};
use ecad_board::Board;
use ecad_rules::{NoShapes, Rules};

/// The corners of a coil with four turns, 30 by 30 mm in the middle of its tracks.
fn corners() -> Vec<[f64; 2]> {
    let mut all = vec![[10.0, 10.0]];
    for i in 0..4 {
        let t = f64::from(i);
        all.extend([[40.0 - t, 10.0 + t], [40.0 - t, 40.0 - t], [10.0 + t, 40.0 - t], [10.0 + t, 11.0 + t]]);
    }
    all
}

/// A chip on the back joins the two ends. The coil is made of tracks, or drawn in a footprint.
fn board(is_drawn: bool, ground: &str) -> Board {
    let all = corners();
    let [inner, outer] = [all[all.len() - 1], all[0]];
    let lines: String = all
        .windows(2)
        .map(|w| {
            let [[a, b], [c, d]] = [w[0], w[1]];
            if is_drawn {
                format!(r#"(fp_line (start {a} {b}) (end {c} {d}) (stroke (width 0.5) (type solid)) (layer "F.Cu"))"#)
            } else {
                format!(r#"(segment (start {a} {b}) (end {c} {d}) (width 0.5) (layer "F.Cu") (net "/NFC"))"#)
            }
        })
        .collect();
    let pad = |number: u32, [x, y]: [f64; 2], net: &str| {
        format!(r#"(pad "{number}" thru_hole circle (at {x} {y}) (size 0.8 0.8) (drill 0.3) (layers "*.Cu") (net "{net}"))"#)
    };
    let part = |name: &str, value: &str, inside: &str| {
        format!(
            r#"(footprint "x:{name}" (layer "F.Cu") (at 0 0) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {inside})"#
        )
    };
    let parts = if is_drawn {
        part("L1", "NFC coil", &format!("{lines}{}{}", pad(1, outer, "/LA"), pad(2, inner, "/LB")))
    } else {
        part("U1", "NT3H2111", &format!("{}{}", pad(1, outer, "/NFC"), pad(2, inner, "/NFC"))) + &lines
    };
    Board::parse(format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 50 50) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {parts} {ground})"#
    ))
    .unwrap()
}

const PLANE: &str = r#"(zone (net "GND") (layer "B.Cu") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
    (fill yes) (polygon (pts (xy 0 0) (xy 50 0) (xy 50 50) (xy 0 50)))
    (filled_polygon (layer "B.Cu") (pts (xy 0 0) (xy 50 0) (xy 50 50) (xy 0 50))))"#;

fn found(board: &Board) -> Vec<Coil> {
    let rules = Rules::load(board, &NoShapes);
    coils(&Advisor::new(board, &rules), board)
}

#[test]
fn of_tracks_and_drawn() {
    // By the formula of Wheeler for four turns, changed for squares (Mohan and others, 1999).
    let (outer, inner) = (30.5, 30.5 - 2.0 * 3.5);
    let (mean, full) = (0.5e-3 * (outer + inner), (outer - inner) / (outer + inner));
    let formula = 2.34 * 1.2566e-6 * 16.0 * mean / (1.0 + 2.75 * full);
    for is_drawn in [false, true] {
        let all = found(&board(is_drawn, ""));
        let [c] = &all[..] else { panic!("{}", all.len()) };
        assert!((c.turns - 4.0).abs() < 0.1, "{}", c.turns);
        assert!(c.size.iter().all(|s| (s - 30.0).abs() < 0.6), "{:?}", c.size);
        assert_eq!(c.band.unwrap().name, "NFC");
        let [henries, ohms] = Coil::of(&c.on_board, 13.56e6);
        println!("{henries:e} against {formula:e}, {ohms} ohms, {:e} F", c.capacitance);
        assert!((henries / formula - 1.0).abs() < 0.04);
        assert!(c.capacitance > 0.2e-12 && c.capacitance < 5e-12);
    }
}

#[test]
fn a_plane_on_the_other_side_takes_half() {
    let all = found(&board(false, PLANE));
    let [alone, there] = [&all[0].alone, &all[0].on_board].map(|c| Coil::of(c, 13.56e6)[0]);
    assert!(there < 0.55 * alone && there > 0.3 * alone, "{alone:e} {there:e}");
}
