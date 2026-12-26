//! The shape of the board, chosen and typed.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::{Event, Key};
use ecad_app::question::Next;
use ecad_board::Board;
use ecad_outline::{Form, Kind, find};

const PARTS: &str = r#"(kicad_pcb (version 20240108) (generator "test")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND")
  (footprint "R" (layer "F.Cu") (uuid "r1") (at 20 20)
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu") (net 1 "GND") (uuid "p1"))
    (pad "2" smd rect (at 10 0) (size 2 2) (layers "F.Cu") (uuid "p2")))
  EDGE)"#;
const EDGE: &str = r#"(gr_rect (start 0 0) (end 60 40) (stroke (width 0.05)) (layer "Edge.Cuts")
    (uuid "edge"))
  (gr_circle (center 5 5) (end 6.6 5) (stroke (width 0.05)) (layer "Edge.Cuts") (uuid "hole"))
  (gr_circle (center 30 30) (end 31.6 30) (stroke (width 0.05)) (layer "Edge.Cuts") (uuid "mid"))"#;

fn person(edge: &str) -> Person {
    let board = Board::parse(&PARTS.replace("EDGE", edge)).unwrap();
    Person::at(Document::new("board.kicad_pcb".into(), board))
}

fn shape(p: &Person) -> Option<String> {
    find(&p.doc().board)?.form.map(|f| f.to_string())
}

/// Takes what is in the field away and types this.
fn retypes(p: &mut Person, text: &str) {
    p.command('a');
    p.types(text);
}

#[test]
fn a_shape_is_chosen_and_its_size_typed() {
    let mut p = person("");
    p.presses(Key::Letter('o'));
    p.app.choose_shape(Kind::Circle);
    p.presses(Key::Tab);
    retypes(&mut p, "5cm");
    p.presses(Key::Enter);
    assert_eq!(p.app.board_shape(), Some(Form::Circle { diameter: 50_000_000 }));
    // Only shown until now.
    assert_eq!(shape(&p), None);
    p.presses(Key::Enter);
    assert_eq!(shape(&p).as_deref(), Some("circle 50"));
    // It is around the part.
    let c = find(&p.doc().board).unwrap().center();
    assert_eq!((c.x, c.y), (25_000_000, 20_000_000));
    p.app.run(Command::Undo);
    assert_eq!(shape(&p), None);
}

#[test]
fn an_edge_is_changed_and_holes_outside_of_it_go() {
    let mut p = person(EDGE);
    p.presses(Key::Letter('o'));
    assert_eq!(p.app.board_shape().unwrap().to_string(), "60x40");
    // From field to field, and in the end around again.
    p.presses(Key::Tab);
    retypes(&mut p, "50");
    p.presses(Key::Tab);
    retypes(&mut p, "nothing");
    p.presses(Key::Tab);
    assert_eq!(p.app.board_shape().unwrap().to_string(), "50x40", "it stays in the field");
    retypes(&mut p, "36");
    // Past the two heights.
    for _ in 0..3 {
        p.presses(Key::Tab);
    }
    retypes(&mut p, "48");
    p.presses(Key::Enter);
    p.presses(Key::Enter);
    assert_eq!(shape(&p).as_deref(), Some("48x36"), "{:?}", p.app.notice.as_ref().map(|n| &n.text));
    let holes = |p: &Person| {
        let is_circle =
            |s: &&ecad_board::Shape| matches!(s.geometry, ecad_board::Geometry::Circle { .. });
        p.doc().board.shapes.iter().filter(is_circle).count()
    };
    // The one in the corner would be outside.
    assert_eq!(holes(&p), 1);
    p.app.run(Command::Undo);
    assert_eq!((shape(&p).as_deref(), holes(&p)), (Some("60x40"), 2));
}

#[test]
fn an_undo_below_the_open_panel_is_noticed() {
    let mut p = person("");
    p.presses(Key::Letter('o'));
    p.app.choose_shape(Kind::Rounded);
    p.presses(Key::Enter);
    assert!(shape(&p).unwrap().contains(" r"));
    p.presses(Key::Letter('o'));
    assert_eq!(p.app.board_shape().map(|f| f.kind()), Some(Kind::Rounded));
    p.command('z');
    p.wait(0.1);
    if let Some(form) = p.app.board_shape() {
        assert_eq!(form.kind(), Kind::Rectangle, "that is what a new board begins with");
    }
    assert_eq!(shape(&p), None);
}

#[test]
fn escape_leaves_the_field_first_and_then_the_tool() {
    let mut p = person(EDGE);
    p.presses(Key::Letter('o'));
    p.presses(Key::Tab);
    p.types("9");
    p.presses(Key::Escape);
    assert_eq!(p.app.board_shape().unwrap().to_string(), "60x40");
    p.presses(Key::Escape);
    assert_eq!(p.app.board_shape(), None);
    assert_eq!(shape(&p).as_deref(), Some("60x40"));
}

fn drawing(name: &str) -> std::path::PathBuf {
    let file = std::env::temp_dir().join(format!("ecad-{}-{name}.dxf", std::process::id()));
    std::fs::write(&file, include_bytes!("../../../outline/tests/case.dxf")).unwrap();
    file
}

#[test]
fn a_drawing_of_the_case_becomes_the_edge() {
    let mut p = person(EDGE);
    let file = drawing("case");
    p.does(Event::File(file.clone()));
    let plan = |p: &Person| p.app.drawing_shown().cloned();
    let first = plan(&p).unwrap();
    assert_eq!((first.gap, first.holes.len()), (500_000, 5));
    p.wait(1.0);
    // The board was from 0 to 60 and 0 to 40, and its middle stays. The drawing's inner line is
    // 79 mm wide, the posts on the left are 33.5 mm from its middle, 18 up and down.
    p.clicks(30.0 - 33.5 + 1.6, 20.0 - 18.0);
    let left = plan(&p).unwrap();
    assert_eq!(left.holes.len(), 4, "this hole is left out");
    p.clicks(30.0 - 33.5 + 1.6, 20.0 - 18.0);
    assert_eq!(plan(&p).unwrap().holes.len(), 5, "and comes back");
    // The outside of the wall, and back to the inside.
    p.clicks(30.0, 20.0 - 27.0);
    assert_eq!(plan(&p).unwrap().board, 0);
    p.clicks(30.0, 20.0 - 24.0);
    assert_eq!((plan(&p).unwrap().board, plan(&p).unwrap().holes.len()), (1, 5));
    p.presses(Key::Tab);
    retypes(&mut p, "1");
    p.presses(Key::Enter);
    assert_eq!(plan(&p).unwrap().gap, 1_000_000);
    p.presses(Key::Enter);
    assert!(plan(&p).is_none());
    let found = find(&p.doc().board).unwrap();
    let r = found.bounds;
    assert_eq!(
        (r.size(), found.center().x, found.center().y),
        ((77_000_000, 46_000_000), 30_000_000, 20_000_000)
    );
    // Its own holes are gone with the old edge, as the drawing has them all.
    let is_circle =
        |s: &&ecad_board::Shape| matches!(s.geometry, ecad_board::Geometry::Circle { .. });
    assert_eq!(p.doc().board.shapes.iter().filter(is_circle).count(), 4);
    p.app.run(Command::Undo);
    assert_eq!(shape(&p).as_deref(), Some("60x40"));
    let _ = std::fs::remove_file(file);
}

#[test]
fn a_drawing_that_is_none_is_refused_in_words() {
    let mut p = person(EDGE);
    let file = drawing("none");
    std::fs::write(&file, "0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n").unwrap();
    p.does(Event::File(file.clone()));
    assert!(p.app.drawing_shown().is_none());
    assert!(p.app.notice.as_ref().unwrap().text.ends_with("The drawing has no lines"));
    let _ = std::fs::remove_file(file);
}

#[test]
fn a_shape_stays_on_the_board_when_the_schematic_comes_to_the_front() {
    let (_, dir) = Person::with_schematic("shape-and-pages");
    let file = dir.join("test.kicad_pcb");
    std::fs::write(&file, PARTS.replace("EDGE", EDGE)).unwrap();
    let mut p = Person::at(Document::open(&file).unwrap());
    p.app.meet(Document::open(&dir.join("test.kicad_sch")).unwrap());
    p.presses(Key::Letter('o'));
    p.app.choose_shape(Kind::Circle);
    p.app.leave(Next::Open(dir.join("test.kicad_sch")));
    p.wait(0.05);
    assert!(p.doc().is_schematic());
    p.presses(Key::Enter);
    p.app.take_shape();
    assert!(!p.doc().is_unsaved());
    p.app.run(Command::Switch);
    assert_eq!(shape(&p).as_deref(), Some("60x40"));
    std::fs::remove_dir_all(&dir).unwrap();
}
