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

    // The tracks come by themselves, and go and come back with the layout.
    p.waits_until("the tracks are there", |p| p.doc().board.tracks.len() > 1);
    p.wait(0.1);

    // Another layout takes the place of the first, and is one step as well.
    p.app.choose_layout(1);
    assert!(apart(&p) < before / 4.0);
    p.command('z');
    assert_eq!(apart(&p), before);
    assert_eq!(p.doc().board.tracks.len(), 0);
    p.presses(Key::Escape);
}
