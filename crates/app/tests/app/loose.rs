//! Connections that a board still needs.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::Key;
use ecad_board::Board;
use std::path::PathBuf;
use std::time::Duration;

/// Three parts in a row. The first two are joined by a track, and one net has nothing yet.
const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (37 "F.SilkS" user) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "VCC") (net 2 "GND")
  (footprint "R" (layer "F.Cu") (at 10 10)
    (property "Reference" "R1" (at 0 -3) (layer "F.SilkS") (effects (font (size 1 1))))
    (pad "1" smd rect (at -2 0) (size 1 1) (layers "F.Cu") (net 2 "GND"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 1 "VCC")))
  (footprint "R" (layer "F.Cu") (at 30 10)
    (property "Reference" "R2" (at 0 -3) (layer "F.SilkS") (effects (font (size 1 1))))
    (pad "1" smd rect (at -2 0) (size 1 1) (layers "F.Cu") (net 1 "VCC"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 2 "GND")))
  (footprint "R" (layer "F.Cu") (at 50 10)
    (property "Reference" "R3" (at 0 -3) (layer "F.SilkS") (effects (font (size 1 1))))
    (pad "1" smd rect (at -2 0) (size 1 1) (layers "F.Cu") (net 1 "VCC"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 2 "GND")))
  (gr_rect (start 0 0) (end 60 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))
  (segment (start 12 10) (end 28 10) (width 0.5) (layer "F.Cu") (net 1))
)"#;

fn person() -> Person {
    let board = Board::parse(BOARD).unwrap();
    let mut p = Person::at(Document::new(PathBuf::from("test.kicad_pcb"), board));
    p.waits_for_lines();
    p
}

impl Person {
    fn waits_for_lines(&mut self) {
        self.wait(0.02);
        while self.app.is_looking_for_loose() {
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
    }

    /// The ends of all lines in millimetres, from left to right.
    fn lines(&self) -> Vec<[f64; 4]> {
        let lines = self.doc().loose.as_ref().expect("lines were looked for").lines.iter();
        sorted(lines.map(|l| l.ends.map(|e| e.at)))
    }

    fn pulled(&self) -> Vec<[f64; 4]> {
        sorted(self.app.pulled().iter().copied())
    }

    fn says(&self) -> &str {
        self.app.notice.as_ref().map_or("", |n| &n.text)
    }
}

fn sorted(lines: impl Iterator<Item = [ecad_geom::Pt; 2]>) -> Vec<[f64; 4]> {
    let ends = |mut l: [ecad_geom::Pt; 2]| {
        l.sort_by_key(|p| p.x);
        let [a, b] = l.map(|p| [p.x as f64 / 1e6, p.y as f64 / 1e6]);
        [a[0], a[1], b[0], b[1]]
    };
    let mut out: Vec<_> = lines.map(ends).collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

#[test]
fn lines_join_what_is_not_connected_yet() {
    let mut p = person();
    let all = [[8.0, 10.0, 32.0, 10.0], [28.0, 10.0, 48.0, 10.0], [32.0, 10.0, 52.0, 10.0]];
    assert_eq!(p.lines(), all);
    // Without the track one more is missing.
    p.clicks(20.0, 10.0);
    p.presses(Key::Delete);
    p.waits_for_lines();
    assert_eq!(p.lines().len(), 4);
    p.command('z');
    p.waits_for_lines();
    assert_eq!(p.lines(), all);
}

#[test]
fn lines_follow_what_moves() {
    let mut p = person();
    p.clicks(50.0, 10.0);
    p.presses(Key::Letter('m'));
    p.points(20.0, 16.0);
    // R3 is between the others now, so GND goes through it.
    let now = [[8.0, 10.0, 22.0, 16.0], [12.0, 10.0, 18.0, 16.0], [22.0, 16.0, 32.0, 10.0]];
    assert_eq!(p.pulled(), now);
    // What the board gets is what was shown.
    p.clicks(20.0, 16.0);
    p.waits_for_lines();
    assert_eq!(p.lines(), now);
}

#[test]
fn a_part_on_its_tracks_needs_no_line() {
    let mut p = person();
    p.clicks(30.0, 10.0);
    p.presses(Key::Letter('m'));
    p.points(30.0, 14.0);
    let gnd = [[8.0, 10.0, 32.0, 14.0], [32.0, 14.0, 52.0, 10.0]];
    assert_eq!(p.pulled().len(), 3);
    assert!(gnd.iter().all(|l| p.pulled().contains(l)));
    // The track stays where it is, and a line shows that something is missing.
    p.presses(Key::Letter('t'));
    assert_eq!(p.pulled().len(), 4);
}

#[test]
fn one_can_go_from_one_open_connection_to_the_next() {
    let mut p = person();
    p.app.run(Command::NextLoose);
    let first = p.has();
    assert_eq!(first.len(), 2);
    assert!(p.says().starts_with("1 of 3: "), "{}", p.says());
    assert!(p.says().ends_with(", 20 mm"), "{}", p.says());
    p.app.run(Command::NextLoose);
    assert!(p.says().starts_with("2 of 3: "));
    assert_ne!(p.has(), first);
    p.app.run(Command::NextLoose);
    assert_eq!(p.says(), "3 of 3: GND from R1.1 to R2.2, 24 mm");
    p.app.run(Command::NextLoose);
    assert_eq!(p.has(), first);
}

#[test]
fn lines_to_a_copper_area_end_at_its_edge() {
    let text = r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (footprint "R:R" (layer "F.Cu") (at 5 10) (property "Reference" "R1" (at 0 0) (layer "F.SilkS"))
            (pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net "GND")))
        (via (at 38 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND"))
        (zone (net "GND") (layer "B.Cu") (polygon (pts (xy 20 10) (xy 40 5) (xy 40 15)))
            (filled_polygon (layer "B.Cu") (pts (xy 20 10) (xy 40 5) (xy 40 15)))))"#;
    let board = ecad_board::Board::parse(text).unwrap();
    let mut p = Person::at(Document::new("area.kicad_pcb".into(), board));
    p.waits_for_lines();
    assert_eq!(p.lines(), [[5.0, 10.0, 20.0, 10.0]]);
    p.app.run(Command::NextLoose);
    assert_eq!(p.says(), "1 of 1: GND from R1.1 to the copper area, 15 mm");
}
