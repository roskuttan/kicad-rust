//! Small boards with one mistake each. `ecad-compare --drc` compares large ones with KiCad.

use ecad_board::Board;
use ecad_drc::{Finding, Kind, Severity, check};

fn board(items: &str) -> Board {
    let layers = r#"(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (2 "B.Cu" signal "Bottom"))"#;
    Board::parse(format!("(kicad_pcb (version 20260206) {layers} {items})")).unwrap()
}

fn findings(items: &str, kind: Kind) -> Vec<Finding<Kind>> {
    let mut all = check(board(items), true).findings;
    all.retain(|f| f.kind == kind);
    all
}

fn messages(items: &str, kind: Kind) -> Vec<String> {
    findings(items, kind).into_iter().map(|f| f.message).collect()
}

fn track(from: f64, to: f64, width: f64) -> String {
    let ends = format!("(start {from} 0) (end {to} 0)");
    format!(r#"(segment {ends} (width {width}) (layer "F.Cu") (net "A") (uuid "track-{from}"))"#)
}

fn via(x: f64, y: f64, size: f64, drill: f64) -> String {
    format!(r#"(via (at {x} {y}) (size {size}) (drill {drill}) (layers "F.Cu" "B.Cu") (net "A") (uuid "via-{x}"))"#)
}

fn pad(x: f64, content: &str) -> String {
    let reference = r#"(property "Reference" "R1" (at 0 0) (layer "F.Fab"))"#;
    format!(r#"(footprint "x" (layer "F.Cu") (at {x} 0) {reference} (pad "1" {content} (net "A")))"#)
}

const SMD: &str = r#"smd circle (at 0 0) (size 1 1) (layers "F.Cu")"#;

#[test]
fn a_narrow_track_is_found_with_its_numbers() {
    let found = findings(&(pad(0.0, SMD) + &track(0.0, 3.0, 0.15) + &pad(3.0, SMD)), Kind::TrackWidth);
    let [f] = &found[..] else { panic!("{found:?}") };
    assert_eq!(f.message, "Track width (board setup constraints min width 0.2000 mm; actual 0.1500 mm)");
    assert_eq!((f.at.x, f.layer.as_deref()), (1_500_000, Some("F.Cu")));
    assert_eq!((f.wanted, f.actual, f.severity), (Some(200_000), Some(150_000), Severity::Error));
    assert_eq!(f.items[0].name, "Track [A] on F.Cu, length 3.0000 mm");
}

#[test]
fn tracks_need_something_at_both_ends() {
    let loose = findings(&(pad(0.0, SMD) + &track(0.0, 3.0, 0.2)), Kind::TrackDangling);
    assert_eq!(loose.iter().map(|f| f.at.x).collect::<Vec<_>>(), [3_000_000]);
    // Two short tracks after each other hold only one end of each.
    let two = pad(0.0, SMD) + &track(0.0, 3.0, 0.2) + &track(3.0, 6.0, 0.2);
    let loose = findings(&two, Kind::TrackDangling);
    assert_eq!(loose.iter().map(|f| f.at.x).collect::<Vec<_>>(), [6_000_000]);
    assert!(findings(&(two + &pad(6.0, SMD)), Kind::TrackDangling).is_empty());
}

#[test]
fn vias_need_two_layers() {
    let one = track(0.0, 3.0, 0.2) + &via(3.0, 0.0, 0.8, 0.4);
    assert_eq!(messages(&one, Kind::ViaDangling), ["Via is not connected or connected on only one layer"]);
    let back = r#"(segment (start 3 0) (end 3 5) (width 0.2) (layer "B.Cu") (net "A"))"#;
    assert!(findings(&(one + back), Kind::ViaDangling).is_empty());
}

#[test]
fn a_track_should_end_in_the_middle_of_a_via() {
    let beside = track(0.0, 2.9, 0.2) + &via(3.0, 0.0, 0.8, 0.4);
    let found = findings(&beside, Kind::TrackNotCenteredOnVia);
    assert_eq!(found.iter().map(|f| f.at.x).collect::<Vec<_>>(), [2_900_000]);
    assert_eq!(found[0].items[1].name, "Via [A] on F.Cu - Bottom");
    // Another track that reaches the middle is enough.
    assert!(findings(&(beside + &track(5.0, 3.0, 0.2)), Kind::TrackNotCenteredOnVia).is_empty());
}

#[test]
fn holes_keep_their_distance() {
    let near = via(0.0, 0.0, 0.6, 0.4) + &via(0.6, 0.0, 0.6, 0.4);
    let expected = "Drilled hole too close to other hole (board setup constraints min 0.2500 mm; actual 0.2000 mm)";
    assert_eq!(messages(&near, Kind::HoleToHole), [expected]);
    assert!(messages(&(via(0.0, 0.0, 0.6, 0.4) + &via(0.65, 0.0, 0.6, 0.4)), Kind::HoleToHole).is_empty());
    let same = via(0.0, 0.0, 0.6, 0.4) + &via(0.0004, 0.0, 0.6, 0.4);
    assert_eq!(messages(&same, Kind::HolesCoLocated), ["Drilled holes co-located"]);
}

#[test]
fn holes_need_copper_around_them() {
    let thin = via(0.0, 0.0, 0.5, 0.4);
    let expected = "Annular width (board setup constraints min annular width 0.1000 mm; actual 0.0500 mm)";
    assert_eq!(messages(&thin, Kind::AnnularWidth), [expected]);
    // The hole is not in the middle of the pad.
    let shifted = r#"thru_hole rect (at 0 0) (size 2 2) (drill 1 (offset 0.45 0)) (layers "*.Cu")"#;
    assert_eq!(messages(&pad(0.0, shifted), Kind::AnnularWidth), [expected]);
    let wide = r#"thru_hole rect (at 0 0) (size 2 2) (drill 1 (offset 0.4 0)) (layers "*.Cu")"#;
    assert!(messages(&pad(0.0, wide), Kind::AnnularWidth).is_empty());
}

#[test]
fn copper_without_a_pad_is_an_island() {
    let square = |x: i32| format!("(pts (xy {x} -5) (xy {0} -5) (xy {0} 5) (xy {x} 5))", x + 10);
    let fill = |x: i32| format!(r#"(filled_polygon (layer "F.Cu") {})"#, square(x));
    let outline = "(polygon (pts (xy 0 -5) (xy 30 -5) (xy 30 5) (xy 0 5)))";
    let zone = format!(r#"(zone (net "A") (layer "F.Cu") (fill yes) {outline} {} {})"#, fill(0), fill(20));
    let found = findings(&(zone + &pad(5.0, SMD)), Kind::IsolatedCopper);
    assert_eq!(found.iter().map(|f| f.at.x).collect::<Vec<_>>(), [20_000_000]);
    assert_eq!(found[0].items[0].name, "Zone [A] on F.Cu, priority 0");
}

#[test]
fn it_says_what_it_does_not_check() {
    let missing: Vec<Kind> = ecad_drc::unchecked().collect();
    assert!(ecad_drc::kinds().all(|k| !missing.contains(&k)));
    assert_eq!(ecad_drc::kinds().count() + missing.len(), Kind::ALL.len());
}
