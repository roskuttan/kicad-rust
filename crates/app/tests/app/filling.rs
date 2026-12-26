//! Copper areas flow around things.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::{Event, Key, Mods};
use ecad_board::Board;
use std::time::Duration;

const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test") (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "/A")
  (gr_rect (start 0 0) (end 40 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts") (uuid "d"))
  (via (at 10 10) (size 2) (drill 1) (layers "F.Cu" "B.Cu") (net 2) (uuid "v")))"#;

fn person() -> Person {
    Person::at(Document::new("a.kicad_pcb".into(), Board::parse(BOARD).unwrap()))
}

fn copper(p: &Person) -> String {
    format!("{:?}", p.doc().board.zones.iter().map(|z| &z.fills).collect::<Vec<_>>())
}

impl Person {
    /// Waits for copper that is not `before`.
    fn waits_for_copper(&mut self, before: &str) {
        for _ in 0..5000 {
            if copper(self) != before {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
        panic!("the copper stays as it is");
    }
}

#[test]
fn copper_follows_each_change_and_is_undone_with_it() {
    let mut p = person();
    p.presses(Key::Letter('p'));
    p.presses(Key::Enter);
    p.presses(Key::Escape);
    p.waits_for_copper("[[]]");
    let first = copper(&p);

    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('m'));
    p.clicks(25.0, 10.0);
    p.waits_for_copper(&first);
    let second = copper(&p);
    // What was moved is still selected.
    assert_eq!(p.doc().selection.len(), 1);
    p.app.run(Command::Undo);
    assert_eq!(copper(&p), first);
    p.wait(0.2);
    p.app.run(Command::Redo);
    assert_eq!(copper(&p), second);
    p.app.run(Command::Undo);
    p.app.run(Command::Undo);
    assert!(p.doc().board.zones.is_empty());
}

#[test]
fn copper_waits_until_a_move_is_over() {
    let mut p = person();
    p.presses(Key::Letter('p'));
    p.presses(Key::Enter);
    p.presses(Key::Escape);
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('m'));
    p.points(20.0, 10.0);
    let held = copper(&p);
    std::thread::sleep(Duration::from_millis(100));
    p.wait(0.1);
    assert_eq!(copper(&p), held);
    p.clicks(20.0, 10.0);
    p.waits_for_copper(&held);
}

#[test]
fn a_page_is_tidied_only_when_asked() {
    let (mut p, dir) = Person::with_schematic("tidy");
    let sheet = |p: &Person| p.doc().pages.as_ref().unwrap().page().doc.write(Default::default());
    let before = sheet(&p);
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::Letter('t'));
    p.does(Event::Mods(Mods::default()));
    for _ in 0..5000 {
        if p.app.notice.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
        p.wait(0.01);
    }
    let said = p.app.notice.as_ref().unwrap().text.clone();
    if sheet(&p) == before {
        assert_eq!(said, "The page is tidy already");
    } else {
        assert!(said.contains("Ctrl Z"), "{said}");
        p.app.run(Command::Undo);
        assert_eq!(sheet(&p), before);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// `ECAD_BOARDS` names a list of boards.
#[test]
#[ignore = "needs a list of boards"]
fn how_long_copper_takes_on_real_boards() {
    let list = std::env::var("ECAD_BOARDS").expect("ECAD_BOARDS is set");
    for path in std::fs::read_to_string(list).unwrap().lines() {
        let Ok(board) = Board::open(std::path::Path::new(path)) else { continue };
        let mut p = Person::at(Document::new(path.into(), board));
        let start = std::time::Instant::now();
        p.app.run(Command::Fill);
        let mut worst = Duration::ZERO;
        while p.app.notice.is_none() {
            std::thread::sleep(Duration::from_millis(1));
            let step = std::time::Instant::now();
            p.does(Event::PointerLeft);
            worst = worst.max(step.elapsed());
        }
        let said = &p.app.notice.as_ref().unwrap().text;
        println!("{:?}, at most {worst:?} at once, {said}: {path}", start.elapsed());
    }
}

#[test]
fn an_answer_stays_when_copper_follows() {
    let mut p = person();
    p.presses(Key::Letter('p'));
    p.presses(Key::Enter);
    p.presses(Key::Escape);
    p.waits_for_copper("[[]]");
    let first = copper(&p);
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('m'));
    p.clicks(25.0, 10.0);
    // It asks before the copper has followed.
    p.presses(Key::Letter('?'));
    assert!(p.app.asked().is_some());
    p.waits_for_copper(&first);
    p.wait(0.1);
    assert!(p.app.asked().is_some());
    while p.app.is_reasoning() {
        std::thread::sleep(Duration::from_millis(1));
        p.wait(0.01);
    }
    assert!(!p.app.why().is_empty());
}

/// Two pads are joined by an area alone. The pad of U1 is as long as the area is wide, and cuts it
/// apart once it is moved up.
const JOINED: &str = r#"(kicad_pcb (version 20241229) (generator "test") (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "/A")
  (gr_rect (start 0 0) (end 40 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts") (uuid "d"))
  (footprint "R1" (layer "F.Cu") (uuid "f1") (at 5 10)
    (property "Reference" "R1" (at 0 -2 0) (layer "F.SilkS") (uuid "r1"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "GND") (uuid "p1")))
  (footprint "R2" (layer "F.Cu") (uuid "f2") (at 35 10)
    (property "Reference" "R2" (at 0 -2 0) (layer "F.SilkS") (uuid "r2"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "GND") (uuid "p2")))
  (footprint "U1" (layer "F.Cu") (uuid "f3") (at 20 14)
    (property "Reference" "U1" (at 0 -2 0) (layer "F.SilkS") (uuid "r3"))
    (pad "1" smd rect (at 0 0) (size 1 8) (layers "F.Cu") (net 2 "/A") (uuid "p3")))
  (zone (net 1) (net_name "GND") (layer "F.Cu") (uuid "z") (hatch edge 0.5)
    (connect_pads (clearance 0.3)) (min_thickness 0.25)
    (fill (thermal_gap 0.3) (thermal_bridge_width 0.5))
    (polygon (pts (xy 1 6) (xy 39 6) (xy 39 14) (xy 1 14)))))"#;

#[test]
fn what_an_area_joins_no_more_gets_a_track() {
    let board = Board::parse(JOINED).unwrap();
    let mut p = Person::at(Document::new("a.kicad_pcb".into(), board));
    p.app.run(Command::Fill);
    p.waits_for_copper("[[]]");
    let open = |p: &Person| {
        let found = ecad_drc::check((*p.doc().board).clone(), true).findings;
        found.iter().filter(|f| f.kind == ecad_drc::Kind::UnconnectedItems).count()
    };
    assert_eq!(open(&p), 0);
    let before = copper(&p);

    p.clicks(20.0, 14.0);
    p.presses(Key::Letter('m'));
    p.points(20.0, 10.0);
    p.clicks(20.0, 10.0);
    p.waits_for_copper(&before);
    p.wait(0.1);
    assert!(!p.doc().board.tracks.is_empty(), "{:?}", p.app.notice.as_ref().map(|n| &n.text));
    assert_eq!(open(&p), 0);
    // All of it is one change.
    p.app.run(Command::Undo);
    assert!(p.doc().board.tracks.is_empty());
    assert_eq!(copper(&p), before);
}
