//! Mistakes on a board that are repaired from their list.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::Key;
use ecad_board::Board;
use std::path::PathBuf;

/// Two pads that belong together and one between them, with tracks in millimetres on the front.
fn board(tracks: &[(&str, [f64; 4])]) -> Person {
    let layers = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user)
        (5 "F.SilkS" user) (25 "Edge.Cuts" user) (35 "F.Fab" user))"#;
    let edge = r#"(gr_rect (start 0 0) (end 20 10) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))"#;
    let pad = |i: usize, x: f64, net: &str| {
        format!(
            r#"(pad "{i}" thru_hole circle (at {x} 5) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") (net "{net}") (uuid "pad-{i}"))"#
        )
    };
    let pads = pad(1, 3.0, "A") + &pad(2, 17.0, "A") + &pad(3, 10.0, "B");
    let part = format!(
        r#"(footprint "x:J" (layer "F.Cu") (at 0 0) (uuid "J1") (property "Reference" "J1" (at 5 -5) (layer "F.Fab")) {pads})"#
    );
    let one = |(net, [a, b, c, d]): &(&str, [f64; 4])| {
        format!(
            r#"(segment (start {a} {b}) (end {c} {d}) (width 0.2) (layer "F.Cu") (net "{net}") (uuid "{net} {a} {b}"))"#
        )
    };
    let tracks: String = tracks.iter().map(one).collect();
    let text = format!(
        "(kicad_pcb (version 20260206) (generator \"test\") {layers} {edge} {part} {tracks})"
    );
    let path = PathBuf::from("/none/repair.kicad_pcb");
    let mut p = Person::at(Document::new(path, Board::parse(text).unwrap()));
    p.presses(Key::F(7));
    assert!(p.app.checks.open);
    p
}

/// Too close to the pad in the middle, and a loose end.
const BAD: [(&str, [f64; 4]); 3] =
    [("A", [3.0, 5.0, 10.0, 6.0]), ("A", [10.0, 6.0, 17.0, 5.0]), ("A", [10.0, 6.0, 10.0, 8.0])];

impl Person {
    /// Goes to the first mistake whose message holds these words.
    fn looks_at(&mut self, words: &str) {
        let all = self.hears_of_mistakes();
        let i = all.iter().position(|m| m.contains(words));
        self.app.show_finding(i.unwrap_or_else(|| panic!("no {words} in {all:?}")));
        self.wait(0.05);
    }

    fn sees_a_repair(&mut self) {
        self.waits_until("a repair is shown", |p| p.app.repaired().is_some());
    }
}

#[test]
fn a_repair_is_shown_first_and_taken_with_one_click() {
    let mut p = board(&BAD);
    let old = p.file();
    let close =
        |p: &mut Person| p.hears_of_mistakes().iter().filter(|m| m.contains("Clearance")).count();
    let before = close(&mut p);
    p.looks_at("Clearance");
    p.sees_a_repair();
    // It is only a picture so far, and goes with the list.
    assert_eq!(p.file(), old);
    p.presses(Key::F(7));
    p.wait(0.05);
    assert!(p.app.repaired().is_none());
    p.presses(Key::F(7));
    p.wait(0.05);
    p.sees_a_repair();

    p.app.repair();
    assert_ne!(p.file(), old);
    assert!(p.app.repaired().is_none());
    assert!(close(&mut p) < before);
    p.app.run(Command::Undo);
    assert_eq!(p.file(), old);
    assert_eq!(close(&mut p), before);
}

#[test]
fn all_are_repaired_in_one_step() {
    let mut p = board(&BAD);
    let old = p.file();
    p.hears_of_mistakes();
    p.app.run(Command::Repair);
    p.waits_until("all is repaired", |p| p.file() != old);
    let left = p.hears_of_mistakes();
    let is_copper = |m: &&String| m.contains("Clearance") || m.contains("Track has");
    assert_eq!(left.iter().find(is_copper), None);
    p.app.run(Command::Undo);
    assert_eq!(p.file(), old);
}

#[test]
fn a_change_of_the_board_ends_the_work_on_it() {
    let mut p = board(&BAD);
    p.looks_at("Clearance");
    p.sees_a_repair();
    // The view has to arrive first.
    p.wait(1.0);
    p.clicks(10.0, 7.5);
    p.presses(Key::Delete);
    p.wait(0.01);
    assert!(p.app.repaired().is_none());
    let now = p.file();
    p.app.repair();
    assert_eq!(p.file(), now);
}
