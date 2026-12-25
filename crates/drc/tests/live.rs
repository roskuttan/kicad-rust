//! What is found while something moves. `ecad-compare --live` does the same with real boards.

mod common;

use common::{board, messages};
use ecad_board::{Board, Edit, EditError};
use ecad_drc::{Decisions, Finding, Kind, Live};
use ecad_geom::pt;
use ecad_sexpr::NodeId;

const MM: i32 = 1_000_000;

/// A part of 2 by 2 mm with a pad of 1 by 1 mm, and more in it.
fn part(name: &str, x: f64, net: &str, more: &str) -> String {
    format!(
        r#"(footprint "{name}" (layer "F.Cu") (at {x} 0) (property "Reference" "{name}" (at 0 0) (layer "F.Fab"))
        (fp_rect (start -1 -1) (end 1 1) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
        (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "{net}")) {more})"#
    )
}

fn track(from: f64, to: f64, y: f64, net: &str) -> String {
    format!(r#"(segment (start {from} {y}) (end {to} {y}) (width 0.2) (layer "F.Cu") (net "{net}"))"#)
}

fn with_layers(items: &str) -> String {
    let layers = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (31 "F.CrtYd" user)
        (29 "B.CrtYd" user) (35 "F.Fab" user))"#;
    format!("{layers} {items}")
}

/// Moves the first part to the right, by this many millimetres.
fn slide(board: &Board, by: f64) -> impl Fn(&mut Edit) -> Result<(), EditError> + use<> {
    let node = board.footprints[0].node;
    move |e| e.translate(&[node], pt((by * f64::from(MM)) as i32, 0))
}

fn kinds(found: &[Finding<Kind>]) -> Vec<Kind> {
    found.iter().map(|f| f.kind).collect()
}

#[test]
fn a_part_meets_what_is_in_its_way() {
    let items = part("A", 0.0, "X", "") + &part("B", 10.0, "Y", "") + &track(20.0, 30.0, 0.0, "Z");
    let board = board("meets", "", &with_layers(&items));
    let mut live = Live::new(board.clone(), &[board.footprints[0].node], &[]);
    let mut at = |by: f64| kinds(&live.check(slide(&board, by)).unwrap());
    assert_eq!(at(5.0), []);
    assert_eq!(at(8.5), [Kind::CourtyardsOverlap]);
    assert_eq!(at(9.5), [Kind::ShortingItems, Kind::CourtyardsOverlap]);
    // Each look goes on from where the part was at first, not from the last one.
    assert_eq!(at(5.0), []);
    assert_eq!(at(25.0), [Kind::ShortingItems]);
    assert_eq!(at(8.5), [Kind::CourtyardsOverlap]);
}

#[test]
fn what_was_wrong_before_is_not_told_again() {
    // Two of its own pads are too close, and so are two things that stay.
    let pad = r#"(pad "2" smd rect (at 1.05 0) (size 1 1) (layers "F.Cu") (net "Y"))"#;
    let items = part("A", 0.0, "X", pad) + &track(20.0, 30.0, 0.0, "Z") + &track(20.0, 30.0, 0.25, "W");
    let rule = r#"(rule "C" (constraint clearance (min 0.2mm)))"#;
    let board = board("before", rule, &with_layers(&items));
    let found = ecad_drc::check(board.clone(), false).findings;
    assert_eq!(found.iter().filter(|f| f.kind == Kind::Clearance).count(), 2);
    let mut live = Live::new(board.clone(), &[board.footprints[0].node], &[]);
    assert!(live.check(slide(&board, 5.0)).unwrap().is_empty());
}

#[test]
fn tracks_can_be_pulled_along() {
    // The track goes from the part to a place far away, and crosses another one once the part is
    // on the other side of that.
    let across = r#"(segment (start 5 -3) (end 5 3) (width 0.2) (layer "F.Cu") (net "Z"))"#;
    let items = part("A", 0.0, "X", "") + &track(0.0, -10.0, 0.0, "X") + across;
    let board = board("pulled", "", &with_layers(&items));
    let (part, pulled) = (board.footprints[0].node, board.tracks[0].node);
    let mut live = Live::new(board.clone(), &[part], &[pulled]);
    let change = |by: i32| {
        move |e: &mut Edit| {
            e.translate(&[part], pt(by * MM, 0))?;
            e.change(pulled, |doc| {
                let start = doc.find(pulled, "start").unwrap();
                let x = doc.arg(start, 0).unwrap();
                doc.set_atom(x, &by.to_string());
            })
        }
    };
    assert_eq!(kinds(&live.check(change(2)).unwrap()), []);
    assert_eq!(kinds(&live.check(change(10)).unwrap()), [Kind::TracksCrossing]);
    assert_eq!(kinds(&live.check(change(2)).unwrap()), []);
}

#[test]
fn copies_are_checked_against_what_they_are_copies_of() {
    let mut board = board("copies", "", &with_layers(&part("A", 0.0, "X", "")));
    let part = board.footprints[0].node;
    let copies: Vec<NodeId> = board.edit("Copy", |e| e.duplicate(&[part])).unwrap();
    let mut live = Live::new(board, &copies, &[]);
    let mut at = |by: i32| kinds(&live.check(|e| e.translate(&copies, pt(by * MM, 0))).unwrap());
    assert_eq!(at(1), [Kind::CourtyardsOverlap]);
    assert_eq!(at(3), []);
}

#[test]
fn rules_know_what_surrounds_things_that_stay() {
    // The long track is in the room of a part that is far from where the other one goes to.
    let items = part("A", 0.0, "X", "") + &part("FAR", 50.0, "Z", "") + &track(10.0, 50.0, 2.0, "Z");
    let rule = r#"(rule "R" (condition "B.intersectsCourtyard('FAR')") (constraint clearance (min 3mm)))"#;
    let far = items.replace("(at 50 0)", "(at 50 2)");
    for (name, items, wanted) in [("around-no", &items, 0), ("around", &far, 1)] {
        let board = board(name, rule, &with_layers(items));
        let mut live = Live::new(board.clone(), &[board.footprints[0].node], &[]);
        let found = live.check(slide(&board, 15.0)).unwrap();
        assert_eq!(kinds(&found), vec![Kind::Clearance; wanted], "{:?}", messages(&found));
    }
}

#[test]
fn rules_know_the_ways_between_pads_that_stay() {
    let ends = part("B", 10.0, "Z", "") + &part("C", 40.0, "Z", "");
    let items = part("A", 0.0, "X", "") + &ends + &track(10.0, 25.0, 0.0, "Z") + &track(25.0, 40.0, 0.0, "Z");
    let stub = track(30.0, 30.1, 5.0, "Z");
    let rule = r#"(rule "R" (condition "B.fromTo('B-1', 'C-1')") (constraint clearance (min 30mm)))"#;
    let board = board("ways", rule, &with_layers(&(items + &stub)));
    let part = board.footprints[0].node;
    let mut live = Live::new(board, &[part], &[]);
    // The pads are on the way as well.
    let found = live.check(|e| e.translate(&[part], pt(25 * MM, 25 * MM))).unwrap();
    assert_eq!(kinds(&found), [Kind::Clearance; 4], "{:?}", messages(&found));
    assert!(found.iter().all(|f| f.message.contains("rule 'R'")));
}

#[test]
fn accepted_findings_stay_quiet() {
    let items = part("A", 0.0, "X", "") + &part("B", 10.0, "Y", "");
    let ids = ["1", "2"].map(|n| format!("(uuid \"f0000000-0000-4000-8000-00000000000{n}\") (at"));
    let items = items.replacen("(at 0 0)", &format!("{} 0 0)", ids[0]), 1);
    let items = items.replacen("(at 10 0)", &format!("{} 10 0)", ids[1]), 1);
    let mut board = board("quiet", "", &with_layers(&items));
    std::fs::write(board.path.with_extension("kicad_pro"), "{}").unwrap();
    board.edit("Move", slide(&board.clone(), 8.5)).unwrap();
    let found = ecad_drc::check(board.clone(), false).findings;
    let overlap = found.iter().find(|f| f.kind == Kind::CourtyardsOverlap).unwrap();
    let mut decisions = Decisions::of(&board);
    decisions.exclude(overlap, "They fit");
    decisions.save(&board).unwrap();
    let mut live = Live::new(board.clone(), &[board.footprints[0].node], &[]);
    assert_eq!(kinds(&live.check(slide(&board, 0.0)).unwrap()), []);
}

#[test]
fn a_change_that_fails_leaves_nothing_behind() {
    let items = part("A", 0.0, "X", "") + &part("B", 10.0, "Y", "");
    let board = board("fails", "", &with_layers(&items));
    let (moving, other) = (board.footprints[0].node, board.footprints[1].node);
    let mut live = Live::new(board.clone(), &[moving], &[]);
    // The other one was not named.
    assert!(live.check(|e| e.translate(&[moving, other], pt(MM, 0))).is_err());
    assert_eq!(kinds(&live.check(slide(&board, 8.5)).unwrap()), [Kind::CourtyardsOverlap]);
}
