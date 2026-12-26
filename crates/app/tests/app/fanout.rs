//! Leading all pads of a chip out.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::{Document, Target};
use ecad_app::input::Key;
use ecad_board::{Board, Layer};
use std::fmt::Write;

/// A chip with 6 by 6 balls in the middle of the board, and a connector with a pad for each of
/// them. The four in the middle are ground, which fills the layer below.
fn board(pitch: f64) -> Board {
    let (mut balls, mut pads) = (String::new(), String::new());
    for (n, (x, y)) in (0..6).flat_map(|y| (0..6).map(move |x| (x, y))).enumerate() {
        let is_ground = [x, y].iter().all(|v| (2..4).contains(v));
        let net = if is_ground { "GND".to_owned() } else { format!("S{n}") };
        let at = |v: i32| (f64::from(v) - 2.5) * pitch;
        let _ = write!(
            balls,
            r#"(pad "{}{}" smd circle (at {} {}) (size {4} {4}) (layers "F.Cu") (net "{net}") (uuid "b{n}"))"#,
            char::from(b'A' + y as u8), x + 1, at(x), at(y), pitch / 2.0
        );
        let _ = write!(
            pads,
            r#"(pad "{n}" thru_hole circle (at {n} 0) (size 0.6 0.6) (drill 0.3) (layers "*.Cu") (net "{net}") (uuid "p{n}"))"#
        );
    }
    let text = format!(
        r#"(kicad_pcb (version 20260710) (generator "test")
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 40 30) (stroke (width 0.1)) (fill no) (layer "Edge.Cuts") (uuid "edge"))
        (footprint "BGA" (layer "F.Cu") (uuid "f1") (at 20 10) (property "Reference" "U1" (at 0 -5) (layer "F.SilkS")) {balls})
        (footprint "J" (layer "F.Cu") (uuid "f2") (at 2 26) (property "Reference" "J1" (at 0 0) (layer "F.SilkS")) {pads})
        (zone (net "GND") (layer "In1.Cu") (uuid "z1") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
          (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts (xy 1 1) (xy 39 1) (xy 39 29) (xy 1 29)))))"#
    );
    let mut board = Board::parse(&text).unwrap();
    let rules = r#"{"board":{"design_settings":{"rules":{"min_clearance":0.1,"min_track_width":0.1,"min_via_diameter":0.4,"min_through_hole_diameter":0.2}}},
        "net_settings":{"classes":[{"name":"Default","clearance":0.1,"track_width":0.12,"via_diameter":0.4,"via_drill":0.2}]}}"#;
    board.beside.settings = Some(rules.into());
    board
}

fn person(pitch: f64) -> Person {
    Person::at(Document::new("board.kicad_pcb".into(), board(pitch)))
}

fn counts(p: &Person) -> (usize, usize) {
    (p.doc().board.tracks.len(), p.doc().board.vias.len())
}

/// How many tracks are on a layer, of those that are only shown.
fn shown(p: &Person) -> usize {
    p.app.laid_head().map_or(0, |s| s.items.len())
}

#[test]
fn a_chip_is_led_out_and_taken_back() {
    let mut p = person(1.0);
    p.presses(Key::Letter('x'));
    assert!(p.app.fan_note().contains("Click on a chip"), "{}", p.app.fan_note());
    // Nothing is there.
    p.clicks(35.0, 5.0);
    assert!(p.app.fan_note().contains("Click on a chip"));
    p.clicks(20.0, 10.0);
    p.waits_for_the_router();
    // It is only shown yet.
    assert!(shown(&p) > 36, "{}", shown(&p));
    assert!(p.app.fan_open().is_empty());
    assert_eq!(counts(&p), (0, 0));

    p.presses(Key::Enter);
    let (tracks, vias) = counts(&p);
    assert!(tracks >= 36 && vias >= 4, "{tracks} {vias}");
    assert_eq!(p.app.fan_note(), "");
    let words = p.app.notice.as_ref().unwrap().text.clone();
    assert!(words.starts_with("U1: all 36 pads are led out"), "{words}");
    p.command('z');
    assert_eq!(counts(&p), (0, 0));
}

#[test]
fn escape_leaves_the_board_as_it_was() {
    let mut p = person(1.0);
    let part = p.doc().board.footprints.iter().position(|f| f.reference() == "U1").unwrap();
    p.app.select(vec![Target::Part(part as u32)]);
    // With the chip selected, it begins at once.
    p.app.run(Command::Fanout);
    p.waits_for_the_router();
    assert!(shown(&p) > 36);
    p.presses(Key::Escape);
    assert_eq!((shown(&p), counts(&p)), (0, (0, 0)));
}

#[test]
fn pads_without_a_way_are_marked_and_get_one_with_vias_in_them() {
    let mut p = person(0.5);
    p.presses(Key::Letter('x'));
    p.clicks(20.0, 10.0);
    p.waits_for_the_router();
    let open = p.app.fan_open().len();
    assert!(open > 0);
    p.presses(Key::Letter('v'));
    p.waits_for_the_router();
    assert!(p.app.fan_open().len() < open);
    p.presses(Key::Enter);
    let filled = p.doc().board.doc.write(Default::default()).matches("(filling yes)").count();
    assert!(filled > 0 && filled == counts(&p).1, "{filled} of {}", counts(&p).1);
    // Those on the front only are on the front.
    assert!(p.doc().board.tracks.iter().any(|t| t.layer == Layer::F_CU));
}

#[test]
fn a_track_that_was_there_stays_and_its_pad_is_left_alone() {
    let mut p = person(1.0);
    p.presses(Key::Letter('x'));
    p.clicks(20.0, 10.0);
    p.waits_for_the_router();
    p.presses(Key::Enter);
    let before = counts(&p);
    p.presses(Key::Letter('x'));
    p.clicks(20.0, 10.0);
    p.waits_for_the_router();
    assert_eq!(shown(&p), 0);
    p.presses(Key::Enter);
    assert_eq!(counts(&p), before);
    let words = &p.app.notice.as_ref().unwrap().text;
    assert!(words.contains("nothing to lead out"), "{words}");
}
