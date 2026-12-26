//! From a schematic to a finished board without drawing anything on it.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_guide::{Stage, State};
use std::time::Duration;

impl Person {
    pub fn waits_until(&mut self, what: &str, is_so: impl Fn(&Person) -> bool) {
        for _ in 0..60_000 {
            if is_so(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
        panic!("never: {what}");
    }
}

const PAIR: &str = r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
    (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
    (footprint "R:R" (layer "F.Cu") (at 10 30) (property "Reference" "R1" (at 0 0) (layer "F.SilkS"))
        (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu") (net "A")) (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu") (net "B")))
    (footprint "R:R" (layer "F.Cu") (at 90 30) (property "Reference" "R2" (at 0 0) (layer "F.SilkS"))
        (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu") (net "A")) (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu") (net "B"))))"#;

#[test]
fn parts_are_placed_and_one_undo_takes_it_back() {
    use ecad_app::{document::Document, input::Key};
    let board = ecad_board::Board::parse(PAIR).unwrap();
    let mut p = Person::at(Document::new("pair.kicad_pcb".into(), board));
    p.waits_for_the_path();
    assert_eq!(p.app.guide.path().unwrap().step(Stage::Placement).state, State::Open);
    let apart = |p: &Person| {
        let f = &p.doc().board.footprints;
        f[0].transform.translate.distance(f[1].transform.translate)
    };
    let before = apart(&p);
    p.app.run(Command::Arrange);
    p.waits_until("the parts are placed", |p| apart(p) < before / 4.0);
    p.waits_for_the_path();
    assert_eq!(p.app.guide.path().unwrap().step(Stage::Placement).state, State::Done);

    // No track comes along, also not once the router knows how good each layout is.
    p.waits_until("all is known", |p| p.app.layouts_wait() == Some((false, true)));
    assert!(p.doc().board.tracks.is_empty());

    // Another layout takes the place of the first, and is one step as well.
    p.app.choose_layout(1);
    assert!(apart(&p) < before / 4.0);
    assert!(p.doc().board.tracks.is_empty());

    // Routing lays the tracks and moves no part.
    let places = |p: &Person| {
        let all = p.doc().board.footprints.iter();
        all.map(|f| (f.transform.translate, f.side)).collect::<Vec<_>>()
    };
    let placed = places(&p);
    p.app.run(Command::Route);
    p.waits_until("the tracks are there", |p| p.doc().board.tracks.len() > 1);
    assert_eq!(places(&p), placed);
    p.command('z');
    assert_eq!(apart(&p), before);
    assert_eq!(p.doc().board.tracks.len(), 0);
    p.presses(Key::Escape);
}

/// Ground belongs to the tracks: it comes whether the parts were placed by the app or by hand.
#[test]
fn a_new_board_gets_ground_with_its_tracks() {
    use ecad_app::document::Document;
    let part = |i: i32, a: &str, b: &str| {
        format!(
            r#"(footprint "R:R" (layer "F.Cu") (at {} 30) (property "Reference" "R{i}" (at 0 0) (layer "F.SilkS"))
            (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu") (net "{a}")) (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu") (net "{b}")))"#,
            10 * i
        )
    };
    let parts = part(1, "A", "GND") + &part(2, "A", "GND") + &part(3, "A", "GND");
    let end = PAIR.find("(footprint").unwrap();
    let text = format!("{}{parts})", &PAIR[..end]);
    let board = ecad_board::Board::parse(&text).unwrap();
    let mut p = Person::at(Document::new("ground.kicad_pcb".into(), board));
    p.app.run(Command::Arrange);
    p.waits_until("it is placed", |p| !p.doc().board.shapes.is_empty());
    p.waits_until("all is known", |p| p.app.layouts_wait() == Some((false, true)));
    assert!(p.doc().board.zones.is_empty() && p.doc().board.tracks.is_empty());
    let is_routed = |p: &Person| {
        let board = &p.doc().board;
        !board.tracks.is_empty() && board.zones.iter().any(|z| !z.fills.is_empty())
    };
    p.app.run(Command::Route);
    p.waits_until("it is routed", is_routed);
    assert_eq!(p.doc().board.zones.len(), 2, "on both sides");
    p.command('z');
    let board = &p.doc().board;
    assert!(board.zones.is_empty() && board.tracks.is_empty() && board.shapes.is_empty());

    // The same with an edge and places that a person gave it.
    let edge = r#"(gr_rect (start 0 10) (end 60 50) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#;
    let own = format!("{}{edge})", &text[..text.len() - 1]);
    let board = ecad_board::Board::parse(&own).unwrap();
    let mut p = Person::at(Document::new("by-hand.kicad_pcb".into(), board));
    p.app.run(Command::Route);
    p.waits_until("it is routed", is_routed);
    assert_eq!(p.doc().board.zones.len(), 2);
    p.command('z');
    assert!(p.doc().board.zones.is_empty() && p.doc().board.tracks.is_empty());
}

#[test]
fn a_board_with_tracks_stays_until_another_is_picked() {
    use ecad_app::document::Document;
    let edge = r#"(gr_rect (start 0 0) (end 100 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#;
    let track = r#"(segment (start 9 30) (end 89 30) (width 0.2) (layer "B.Cu") (net "A") (uuid "00000000-0000-0000-0000-000000000001"))"#;
    let text = format!("{}{edge}{track})", &PAIR[..PAIR.len() - 1]);
    let board = ecad_board::Board::parse(&text).unwrap();
    let mut p = Person::at(Document::new("mine.kicad_pcb".into(), board));
    let text = |p: &Person| p.doc().board.doc.write(Default::default());
    let mine = text(&p);
    p.app.run(Command::Arrange);
    p.waits_until("all is known", |p| p.app.layouts_wait() == Some((true, true)));
    assert_eq!(text(&p), mine);

    p.app.choose_layout(0);
    assert_eq!(p.app.layouts_wait(), Some((false, true)));
    assert_ne!(text(&p), mine);
    p.app.keep_own_layout();
    assert_eq!(p.app.layouts_wait(), Some((true, true)));
    assert_eq!(text(&p), mine);

    // An undo is the same, and the layouts are still there.
    p.app.choose_layout(1);
    p.command('z');
    p.wait(0.1);
    assert_eq!(p.app.layouts_wait(), Some((true, true)));
    assert_eq!(text(&p), mine);
}
