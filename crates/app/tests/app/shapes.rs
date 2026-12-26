//! The shape of the board, chosen and typed.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::Key;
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
    p.presses(Key::Tab);
    retypes(&mut p, "48");
    p.presses(Key::Enter);
    p.presses(Key::Enter);
    assert_eq!(shape(&p).as_deref(), Some("48x36"), "{:?}", p.app.notice.as_ref().map(|n| &n.text));
    let holes = |p: &Person| {
        let is_circle = |s: &&ecad_board::Shape| {
            matches!(s.geometry, ecad_board::Geometry::Circle { .. })
        };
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
