//! Laying all tracks at once.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::{Event, Key, Mods};
use ecad_board::Board;
use std::time::Duration;

pub const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test") (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "/A")
  (gr_rect (start 0 0) (end 40 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts") (uuid "d"))
  (footprint "R" (layer "F.Cu") (uuid "r1") (at 10 10)
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu") (net 1 "GND") (uuid "p1"))
    (pad "2" smd rect (at 5 0) (size 2 2) (layers "F.Cu") (net 2 "/A") (uuid "p2")))
  (footprint "R" (layer "F.Cu") (uuid "r2") (at 25 10)
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu") (net 1 "GND") (uuid "p3"))
    (pad "2" smd rect (at 5 0) (size 2 2) (layers "F.Cu") (net 2 "/A") (uuid "p4"))))"#;

fn person() -> Person {
    Person::at(Document::new("a.kicad_pcb".into(), Board::parse(BOARD).unwrap()))
}

impl Person {
    pub fn waits_for_tracks(&mut self) {
        while self.app.auto.is_busy() {
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
        self.wait(0.3);
    }
}

#[test]
fn one_key_lays_all_tracks_and_one_undo_takes_them_back() {
    let mut p = person();
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::Letter('w'));
    p.does(Event::Mods(Mods::default()));
    p.waits_for_tracks();
    let found = p.app.auto.outcome.as_ref().unwrap();
    assert_eq!((found.wanted, found.open.len()), (2, 0));
    let count = p.doc().board.tracks.len();
    assert!(count >= 2);
    while !p.doc().loose.as_ref().unwrap().lines.is_empty() {
        std::thread::sleep(Duration::from_millis(1));
        p.wait(0.01);
    }

    // There is nothing left to do.
    p.app.run(Command::Route);
    p.waits_for_tracks();
    assert_eq!(p.app.auto.outcome.as_ref().unwrap().wanted, 0);
    assert_eq!(p.doc().board.tracks.len(), count);

    p.app.run(Command::Undo);
    p.wait(0.1);
    assert!(p.doc().board.tracks.is_empty());
    assert!(p.app.auto.outcome.is_none(), "it was about the tracks that are gone");
}

#[test]
fn a_change_ends_routing_and_is_kept() {
    let mut p = person();
    p.app.run(Command::Route);
    p.clicks(10.0, 10.0);
    p.presses(Key::Delete);
    p.waits_for_tracks();
    assert_eq!(p.doc().board.footprints.len(), 1);
}
