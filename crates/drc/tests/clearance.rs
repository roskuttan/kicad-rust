//! Copper that is too close to other copper. `ecad-compare --drc` compares large boards with KiCad.

use ecad_board::Board;
use ecad_drc::{Finding, Kind, check};

fn findings(items: &str) -> Vec<Finding<Kind>> {
    let layers = r#"(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (2 "B.Cu" signal))"#;
    let board = Board::parse(format!("(kicad_pcb (version 20260206) {layers} {items})")).unwrap();
    let wanted = [Kind::Clearance, Kind::HoleClearance, Kind::ShortingItems, Kind::TracksCrossing];
    let mut all = check(board, true).findings;
    all.retain(|f| wanted.contains(&f.kind));
    all
}

fn messages(items: &str) -> Vec<String> {
    findings(items).into_iter().map(|f| f.message).collect()
}

fn clearance(actual: &str) -> String {
    format!("Clearance violation (netclass 'Default' clearance 0.2000 mm; actual {actual} mm)")
}

fn hole_clearance(actual: &str) -> String {
    format!("Hole clearance violation (board setup constraints hole clearance 0.2500 mm; actual {actual} mm)")
}

/// A track that is 0.2 mm wide.
fn track(net: &str, from: [f64; 2], to: [f64; 2]) -> String {
    let ends = format!("(start {} {}) (end {} {})", from[0], from[1], to[0], to[1]);
    format!(r#"(segment {ends} (width 0.2) (layer "F.Cu") (net "{net}") (uuid "{}-{}"))"#, from[0], from[1])
}

/// The copper of a zone, and nothing else of it.
fn zone(net: &str, layer: &str, [left, top, right, bottom]: [f64; 4]) -> String {
    let corners = format!("(pts (xy {left} {top}) (xy {right} {top}) (xy {right} {bottom}) (xy {left} {bottom}))");
    let areas = format!(r#"(polygon {corners}) (filled_polygon (layer "{layer}") {corners})"#);
    format!(r#"(zone (net "{net}") (layer "{layer}") (uuid "{left}") (connect_pads (clearance 0)) (fill yes) {areas})"#)
}

fn footprint(content: &str) -> String {
    let reference = r#"(property "Reference" "R1" (at 0 0) (layer "F.Fab"))"#;
    format!(r#"(footprint "x" (layer "F.Cu") (at 0 0) {reference} {content})"#)
}

#[test]
fn tracks_keep_their_distance() {
    let first = track("A", [0.0, 0.0], [5.0, 0.0]);
    let beside = |net: &str, y: f64| first.clone() + &track(net, [0.0, y], [5.0, y]);
    let found = findings(&beside("B", 0.35));
    assert_eq!(found.iter().map(|f| &f.message).collect::<Vec<_>>(), [&clearance("0.1500")]);
    assert_eq!((found[0].wanted, found[0].actual), (Some(200_000), Some(150_000)));
    assert!(messages(&beside("B", 0.4)).is_empty());
    assert!(messages(&beside("A", 0.35)).is_empty());
}

#[test]
fn tracks_that_meet_are_a_short() {
    // Loose tracks that touch take the same net, so these two begin at pads.
    let pad = |net: &str, y: f64| {
        footprint(&format!(r#"(pad "1" smd rect (at 0 {y}) (size 0.1 0.1) (layers "F.Cu") (net "{net}"))"#))
    };
    let pads = pad("A", 0.0) + &pad("B", -3.0);
    let first = pads + &track("A", [0.0, 0.0], [5.0, 0.0]) + &track("B", [0.0, -3.0], [2.0, -3.0]);
    let found = |end: f64| {
        let found = findings(&(first.clone() + &track("B", [2.0, -3.0], [2.0, end])));
        found.into_iter().map(|f| (f.message, f.at.x, f.at.y)).collect::<Vec<_>>()
    };
    assert_eq!(found(-0.15), [("Items shorting two nets (nets A and B)".to_owned(), 2_000_000, 0)]);
    assert_eq!(found(5.0), [("Tracks crossing".to_owned(), 2_000_000, 0)]);
}

#[test]
fn holes_ask_for_more_than_copper() {
    let via = r#"(via (at 0 0) (size 0.44) (drill 0.4) (layers "F.Cu" "B.Cu") (net "A") (uuid "1"))"#;
    let beside = |y: f64| via.to_owned() + &track("B", [-1.0, y], [1.0, y]);
    assert_eq!(messages(&beside(0.52)), [hole_clearance("0.2200")]);
    assert!(messages(&beside(0.55)).is_empty());
}

#[test]
fn zones_keep_their_distance() {
    let copper = zone("B", "F.Cu", [0.0, 0.0, 10.0, 10.0]);
    assert_eq!(messages(&(copper.clone() + &track("A", [-0.25, 0.0], [-0.25, 9.0]))), [clearance("0.1500")]);
    // A track in the middle of the copper of another net.
    assert_eq!(messages(&(copper.clone() + &track("A", [4.0, 5.0], [6.0, 5.0]))), [clearance("0.0000")]);
    assert!(messages(&(copper.clone() + &track("B", [4.0, 5.0], [6.0, 5.0]))).is_empty());
    // KiCad only looks at zones that overlap.
    assert_eq!(messages(&(copper + &zone("A", "F.Cu", [10.1, 0.0, 20.0, 10.0]))), [clearance("0.1000")]);
}

#[test]
fn no_copper_may_lie_in_a_hole() {
    let hole = footprint(r#"(pad "" np_thru_hole circle (at 5 5) (size 2 2) (drill 2) (layers "*.Mask"))"#);
    // KiCad misses copper on layers that a hole does not name.
    let found = findings(&(hole.clone() + &zone("A", "In1.Cu", [0.0, 0.0, 10.0, 10.0])));
    assert_eq!(found.iter().map(|f| &f.message).collect::<Vec<_>>(), [&hole_clearance("0.0000")]);
    assert_eq!(found[0].layer.as_deref(), Some("In1.Cu"));
    assert!(messages(&(hole + &zone("A", "In1.Cu", [0.0, 0.0, 3.0, 10.0]))).is_empty());
}

#[test]
fn net_ties_join_nets_on_purpose() {
    let pads = [("1", 0, "A"), ("2", 2, "B")].map(|(number, x, net)| {
        format!(r#"(pad "{number}" smd circle (at {x} 0) (size 1 1) (layers "F.Cu") (net "{net}"))"#)
    });
    let line = r#"(fp_line (start 0 0) (end 2 0) (stroke (width 0.5) (type solid)) (layer "F.Cu"))"#;
    let part = |ties: &str| footprint(&(ties.to_owned() + &pads.concat() + line));
    assert_eq!(messages(&part("")), [clearance("0.0000"), clearance("0.0000")]);
    assert!(messages(&part(r#"(net_tie_pad_groups "1,2")"#)).is_empty());
    // A keyword did the same in boards of KiCad 6.
    let old = |version: u32| {
        let items = part(r#"(tags "net tie")"#).replace(r#"(net "A")"#, r#"(net 1 "A")"#).replace(r#"(net "B")"#, r#"(net 2 "B")"#);
        let nets = r#"(net 0 "") (net 1 "A") (net 2 "B")"#;
        let text = format!(r#"(kicad_pcb (version {version}) (layers (0 "F.Cu" signal) (31 "B.Cu" signal)) {nets} {items})"#);
        let found = ecad_drc::check(ecad_board::Board::parse(text).unwrap(), true).findings;
        found.iter().filter(|f| f.kind == Kind::Clearance).count()
    };
    assert_eq!((old(20211014), old(20221018)), (0, 2));
}
