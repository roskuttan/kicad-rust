//! Rules about physical distance.

use ecad_board::Board;
use ecad_drc::{Checked, Finding, Kind, check};
use std::path::Path;

/// Checks a board that has a file with these rules next to it.
fn checked(name: &str, rules: &str, items: &str) -> Checked {
    let layers = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (1 "F.Mask" user))"#;
    let mut board = Board::parse(format!("(kicad_pcb (version 20260206) {layers} {items})")).unwrap();
    board.path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name).with_extension("kicad_pcb");
    std::fs::write(board.path.with_extension("kicad_dru"), format!("(version 1) {rules}")).unwrap();
    let checked = check(board, true);
    assert!(checked.rule_error.is_none());
    checked
}

fn findings(name: &str, rules: &str, items: &str) -> Vec<Finding<Kind>> {
    let is_wanted = |f: &Finding<Kind>| matches!(f.kind, Kind::Clearance | Kind::HoleClearance);
    checked(name, rules, items).findings.into_iter().filter(is_wanted).collect()
}

const ROOM: &str = "(rule room (constraint physical_clearance (min 0.3mm)))";

fn line(layer: &str, y: f64) -> String {
    let ends = format!("(start 0 {y}) (end 5 {y}) (stroke (width 0.1) (type solid))");
    format!(r#"(gr_line {ends} (layer "{layer}") (uuid "{layer}-{y}"))"#)
}

#[test]
fn drawings_keep_their_distance() {
    let two = |layer: &str, y: f64| findings("lines", ROOM, &(line("F.SilkS", 0.0) + &line(layer, y)));
    let found = two("F.SilkS", 0.3);
    let message = "Clearance violation (rule 'room' clearance 0.3000 mm; actual 0.2000 mm)";
    assert_eq!(found.iter().map(|f| &f.message[..]).collect::<Vec<_>>(), [message]);
    assert_eq!(found[0].layer.as_deref(), Some("F.SilkS"));
    assert!(two("F.SilkS", 0.4).is_empty());
    assert!(two("F.Mask", 0.3).is_empty());
}

#[test]
fn rules_can_name_what_they_are_about() {
    let rule = r#"(rule only (layer "F.Mask") (constraint physical_clearance (min 0.3mm)))"#;
    let two = |layer: &str| findings("named", rule, &(line(layer, 0.0) + &line(layer, 0.3))).len();
    assert_eq!([two("F.SilkS"), two("F.Mask")], [0, 1]);
}

#[test]
fn too_many_findings_are_counted() {
    // Each of 450 lines is too close to all others.
    let lines: String = (0..450).map(|i| line("F.SilkS", f64::from(i) * 1e-4)).collect();
    let found = checked("many", ROOM, &lines);
    let pairs = found.findings.iter().filter(|f| f.kind == Kind::Clearance).count();
    assert_eq!((pairs, found.left_out), (100_000, 450 * 449 / 2 - 100_000));
}

#[test]
fn holes_go_through_all_layers() {
    let rule = "(rule drill (constraint physical_hole_clearance (min 0.3mm)))";
    let via = r#"(via (at 2 0) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (uuid "via"))"#;
    let found = |y: f64| {
        let found = findings("holes", rule, &(via.to_owned() + &line("F.SilkS", y)));
        found.into_iter().map(|f| (f.kind, f.message)).collect::<Vec<_>>()
    };
    let message = "Hole clearance violation (rule 'drill' clearance 0.3000 mm; actual 0.1500 mm)";
    assert_eq!(found(0.4), [(Kind::HoleClearance, message.to_owned())]);
    assert!(found(0.55).is_empty());
}

#[test]
fn copper_keeps_its_distance_from_itself() {
    // A shape like the letter U, whose arms are 0.4 mm apart before the pen makes them wider.
    let corners = "(xy 0 0) (xy 1 0) (xy 1 3) (xy 1.4 3) (xy 1.4 0) (xy 2.4 0) (xy 2.4 4) (xy 0 4)";
    let shape = |width: f64| {
        let stroke = format!("(stroke (width {width}) (type solid)) (fill yes)");
        format!(r#"(gr_poly (pts {corners}) {stroke} (layer "F.Cu") (uuid "u"))"#)
    };
    let found = |width: f64| {
        let found = findings("folds", ROOM, &shape(width));
        found.into_iter().map(|f| f.message).collect::<Vec<_>>()
    };
    let message = "Internal clearance violation (rule 'room' clearance 0.3000 mm; actual 0.2000 mm)";
    assert!(found(0.05).is_empty());
    assert!(!found(0.2).is_empty() && found(0.2).iter().all(|m| m == message), "{:?}", found(0.2));
}

#[test]
fn islands_of_a_zone_keep_their_distance() {
    let corners = |left: f64| format!("(pts (xy {left} 0) (xy {0} 0) (xy {0} 3) (xy {left} 3))", left + 2.0);
    let part = |left: f64| format!(r#"(filled_polygon (layer "F.Cu") {})"#, corners(left));
    let zone = |gap: f64| {
        let parts = part(0.0) + &part(2.0 + gap);
        format!(r#"(zone (net "A") (layer "F.Cu") (uuid "z") (fill yes) (polygon {}) {parts})"#, corners(0.0))
    };
    let found = findings("islands", ROOM, &zone(0.25));
    let message = "Clearance violation (rule 'room' clearance 0.3000 mm; actual 0.2500 mm)";
    assert_eq!(found.iter().map(|f| &f.message[..]).collect::<Vec<_>>(), [message]);
    assert!(findings("islands", ROOM, &zone(0.35)).is_empty());
}
