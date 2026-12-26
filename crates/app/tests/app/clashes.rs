//! What is too close to something that moves, told while it moves.

use crate::person::Person;
use ecad_app::document::Document;
use ecad_app::input::Key;
use ecad_board::Board;
use std::path::PathBuf;
use std::time::Duration;

/// Two parts, and a track of another net below them.
const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (37 "F.SilkS" user) (44 "Edge.Cuts" user)
    (47 "F.CrtYd" user))
  (net 0 "") (net 1 "VCC") (net 2 "GND") (net 3 "/A{slash}B")
  (footprint "R" (layer "F.Cu") (at 10 10)
    (property "Reference" "R1" (at 0 -3) (layer "F.SilkS") (effects (font (size 1 1))))
    (fp_rect (start -3 -1) (end 3 1) (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd"))
    (pad "1" smd rect (at -2 0) (size 1 1) (layers "F.Cu") (net 2 "GND"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 1 "VCC")))
  (footprint "R" (layer "F.Cu") (at 30 10)
    (property "Reference" "R2" (at 0 -3) (layer "F.SilkS") (effects (font (size 1 1))))
    (fp_rect (start -3 -1) (end 3 1) (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd"))
    (pad "1" smd rect (at -2 0) (size 1 1) (layers "F.Cu") (net 1 "VCC"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 2 "GND")))
  (gr_rect (start 0 0) (end 60 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))
  (segment (start 5 15.85) (end 50 15.85) (width 0.5) (layer "F.Cu") (net 3))
)"#;

impl Person {
    fn waits_for_clashes(&mut self) {
        self.wait(0.02);
        while self.app.is_looking_for_clashes() {
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
    }

    /// Goes there with what moves, and says what is told: how many places, and the worst in words.
    fn holds_it_at(&mut self, x: f64, y: f64) -> (usize, String) {
        self.points(x, y);
        self.waits_for_clashes();
        (self.app.clashes().count(), self.app.move_warning().unwrap_or_default())
    }
}

fn person() -> Person {
    let board = Board::parse(BOARD).unwrap();
    Person::at(Document::new(PathBuf::from("test.kicad_pcb"), board))
}

fn nothing() -> (usize, String) {
    (0, String::new())
}

#[test]
fn what_is_in_the_way_is_told_while_a_part_moves() {
    let mut p = person();
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('m'));
    // Tracks stay where they are.
    p.presses(Key::Letter('t'));
    assert_eq!(p.holds_it_at(20.0, 10.0), nothing());
    // Its lower pads are 0.1 mm away from the track there.
    assert_eq!(
        p.holds_it_at(20.0, 15.0),
        (2, "0.1 mm from a track of /A/B, 0.2 mm wanted, and 1 more".into())
    );
    assert_eq!(p.holds_it_at(20.0, 16.0), (2, "Touches a track of /A/B, and 1 more".into()));
    // Pad 2 of R1 is on the net of pad 1 of R2, so only the parts themselves are too close.
    let (count, words) = p.holds_it_at(25.0, 10.0);
    assert_eq!((count, words.as_str()), (1, "Overlaps R2"));
    let (count, words) = p.holds_it_at(20.0, -5.0);
    assert!(count > 0 && words.contains("Outside of the board"), "{words}");
    // Back where it was nothing is new.
    assert_eq!(p.holds_it_at(10.0, 10.0), nothing());
    // Once it is down, no marks stay behind.
    p.holds_it_at(20.0, 16.0);
    p.clicks(20.0, 16.0);
    p.wait(0.05);
    assert_eq!((p.app.clashes().count(), p.app.move_warning()), (0, None));
}

#[test]
fn turned_and_flipped_things_are_looked_at_as_they_are() {
    let mut p = person();
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('m'));
    p.presses(Key::Letter('t'));
    assert_eq!(p.holds_it_at(20.0, 14.0), nothing());
    // Upright, its lower pad is on the track.
    p.presses(Key::Letter('r'));
    assert_eq!(p.holds_it_at(20.0, 14.0), (1, "Touches a track of /A/B".into()));
    // The track is on the front.
    p.presses(Key::Letter('f'));
    assert_eq!(p.holds_it_at(20.0, 14.0), nothing());
}

#[test]
fn a_track_makes_way_for_a_part() {
    let mut p = person();
    let before = p.doc().board.tracks[0].clone();
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('m'));
    // It would touch the track, but that goes around it.
    assert_eq!(p.holds_it_at(20.0, 15.0), nothing());
    let (shown, _) = p.app.in_motion().expect("the part moves");
    assert!(!shown.sheets.is_empty());
    p.clicks(20.0, 15.0);
    let (tracks, net) = (&p.doc().board.tracks, before.net);
    let places: Vec<_> = tracks.iter().map(|t| (t.start, t.end, t.net)).collect();
    assert!(tracks.len() > 2 && tracks.iter().all(|t| t.net == net), "{places:?}");
    let is_at = |at| tracks.iter().any(|t| t.start == at || t.end == at);
    assert!(is_at(before.start) && is_at(before.end), "its ends stay");
    let found = ecad_drc::check((*p.doc().board).clone(), true).findings;
    assert!(found.iter().all(|f| f.kind != ecad_drc::Kind::Clearance), "{found:?}");
    // All of it is one change.
    p.command('z');
    assert_eq!(p.doc().board.tracks.len(), 1);
}

#[test]
fn a_locked_track_does_not_make_way() {
    let locked = BOARD.replace("(width 0.5) (layer \"F.Cu\") (net 3)", "(width 0.5) (locked yes) (layer \"F.Cu\") (net 3)");
    let board = Board::parse(&locked).unwrap();
    let mut p = Person::at(Document::new(PathBuf::from("test.kicad_pcb"), board));
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('m'));
    let (count, words) = p.holds_it_at(20.0, 16.0);
    assert_eq!((count, words.as_str()), (2, "Touches a track of /A/B, and 1 more"));
}

#[test]
fn a_copy_is_in_the_way_of_what_it_was_made_of() {
    let mut p = person();
    p.clicks(10.0, 10.0);
    p.command('d');
    assert_eq!(p.holds_it_at(20.0, 12.0), nothing());
    let (count, words) = p.holds_it_at(11.0, 11.0);
    assert!(count > 0 && words.contains("R1"), "{words}");
}
