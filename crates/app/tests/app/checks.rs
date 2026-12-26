//! Mistakes in schematics.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::checks::Decision;
use ecad_app::input::Key;
use ecad_guide::Stage;
use std::time::Duration;

impl Person {
    /// The messages for the schematic as it is now.
    pub fn hears_of_mistakes(&mut self) -> Vec<String> {
        // Starts to look, if there is something new.
        self.wait(0.01);
        while self.app.checks.found().is_none() {
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
        self.app.checks.found().unwrap().iter().map(|f| f.message.clone()).collect()
    }
}

#[test]
fn mistakes_come_and_go_with_changes() {
    let (mut p, dir) = Person::with_schematic("checks");
    let before = p.hears_of_mistakes();
    p.clicks(50.8, 50.8);
    p.presses(Key::Delete);
    let after = p.hears_of_mistakes();
    assert_ne!(before, after);
    p.app.run(Command::Undo);
    assert_eq!(p.hears_of_mistakes(), before);

    // One click goes to the place, also on another sheet.
    p.presses(Key::F(7));
    assert!(p.app.checks.open);
    let count = before.len();
    assert!(count > 0);
    for i in 0..count {
        p.app.show_finding(i);
        let f = &p.app.checks.found().unwrap()[i];
        assert_eq!(p.doc().pages.as_ref().unwrap().sheet, f.sheet.unwrap(), "{}", f.message);
        assert!(!p.doc().selection.is_empty(), "{}", f.message);
    }
    p.presses(Key::F(7));
    assert!(!p.app.checks.open);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_is_fine_leaves_the_list_and_can_come_back() {
    let (mut p, dir) = Person::with_schematic("fine");
    p.presses(Key::F(7));
    let all = p.hears_of_mistakes();
    assert_eq!(p.app.checks.left_out(), [0, 0]);
    p.app.decide(Decision::Leave(0));
    assert_eq!(p.hears_of_mistakes(), all[1..]);
    assert_eq!(p.app.checks.left_out(), [1, 0]);
    // It is kept with the project, so another program start knows it.
    let q = ecad_app::document::Document::open(&dir.join("test.kicad_sch")).unwrap();
    let mut q = Person::at(q);
    assert_eq!(q.hears_of_mistakes(), all[1..]);

    p.app.decide(Decision::Mind(0));
    assert_eq!(p.hears_of_mistakes(), all);
    p.app.decide(Decision::Hide(0));
    let left = p.hears_of_mistakes();
    assert!(left.len() < all.len() && p.app.checks.left_out() == [0, 1]);
    p.app.decide(Decision::Unhide(0));
    assert_eq!(p.hears_of_mistakes(), all);
    assert_eq!(p.app.checks.left_out(), [0, 0]);
    assert!(!p.doc().is_unsaved(), "the schematic is as it was");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_is_fine_on_a_board_stays_fine() {
    let dir = std::env::temp_dir().join(format!("ecad-fine-board-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("test.kicad_pcb");
    let via = |x: f64, id: u8| {
        let id = format!("a0000000-0000-4000-8000-00000000000{id}");
        format!(
            r#"(via (at {x} 20) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "") (uuid "{id}"))"#
        )
    };
    let vias = [20.0, 20.5, 30.0, 30.5].into_iter().zip(1..).map(|(x, id)| via(x, id));
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (gr_rect (start 0 0) (end 80 40) (stroke (width 0.1)) (layer "Edge.Cuts") (uuid "edge"))
  {})"#,
        vias.collect::<String>()
    );
    std::fs::write(&file, text).unwrap();
    let start = || Person::at(ecad_app::document::Document::open(&file).unwrap());
    let mut p = start();
    p.presses(Key::F(7));
    let holes = |p: &mut Person| {
        p.hears_of_mistakes();
        let found = p.app.checks.found().unwrap().iter().enumerate();
        let near = |f: &ecad_app::checks::Finding| {
            f.kind.title() == "Drilled hole too close to other hole"
        };
        found.filter(|(_, f)| near(f)).map(|(i, f)| (i, f.at)).collect::<Vec<_>>()
    };
    let all = holes(&mut p);
    assert_eq!(all.len(), 2);
    p.app.decide(Decision::Leave(all[0].0));
    let left = holes(&mut p);
    assert_eq!((left.len(), left[0].1), (1, all[1].1));
    // Another program start knows it.
    let mut q = start();
    assert_eq!(holes(&mut q), left);
    assert_eq!(q.app.checks.left_out(), [1, 0]);

    p.app.decide(Decision::Mind(0));
    assert_eq!(holes(&mut p), all);
    p.app.decide(Decision::Hide(all[1].0));
    assert_eq!(holes(&mut p), []);
    assert_eq!(p.app.checks.left_out(), [0, 1]);
    p.app.decide(Decision::Unhide(0));
    assert_eq!(holes(&mut p), all);
    assert!(!p.doc().is_unsaved(), "the board is as it was");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_board_has_a_list_of_its_own() {
    let mut p = Person::at(ecad_app::document::Document::new("t.kicad_pcb".into(), {
        let via = |x: f64, net: u8| {
            format!(
                r#"(via (at {x} 20) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net {net}) (uuid "v{net}"))"#
            )
        };
        ecad_board::Board::parse(format!(
            r#"(kicad_pcb (version 20240108) (generator "test")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 80 40) (stroke (width 0.1)) (layer "Edge.Cuts") (uuid "edge"))
  {} {})"#,
            via(20.0, 1),
            via(20.5, 2)
        ))
        .unwrap()
    }));
    let near = |p: &mut Person| {
        p.hears_of_mistakes();
        let found = p.app.checks.found().unwrap();
        found.iter().position(|f| f.kind.title() == "Drilled hole too close to other hole")
    };
    let i = near(&mut p).expect("the holes are too close");
    // The way to a finished board tells of it. KiCad counts this as a warning.
    let step = |p: &mut Person| {
        while p.app.guide.is_behind() || p.app.guide.is_checked {
            std::thread::sleep(Duration::from_millis(1));
            p.wait(0.01);
        }
        p.app.guide.path().unwrap().step(Stage::Check).clone()
    };
    let check = step(&mut p);
    assert!(check.note().ends_with("to look at"));
    assert!(check.tips.iter().any(|t| t.key == "hole_to_hole" && !t.nodes.is_empty()));
    p.app.show_finding(i);
    p.wait(1.0);
    assert_eq!(p.doc().selection.len(), 2);
    // One of them moves away.
    p.presses(Key::Escape);
    p.clicks(20.7, 20.0);
    p.presses(Key::Delete);
    assert_eq!(near(&mut p), None);
    assert!(!step(&mut p).tips.iter().any(|t| t.key == "hole_to_hole"));
}
