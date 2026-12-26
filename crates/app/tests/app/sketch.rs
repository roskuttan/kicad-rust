//! Drawing on boards.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::{Document, Target};
use ecad_app::facts::Unit;
use ecad_app::input::{Button, Event, Key, Mods};
use ecad_app::settings::{Control, Setting};
use ecad_board::{Board, Geometry, Layer, NetId};
use ecad_geom::pt;
use ecad_scene::Surface;

const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test")
  (layers (0 "F.Cu" signal) (1 "In1.Cu" signal) (31 "B.Cu" signal) (36 "B.SilkS" user)
    (37 "F.SilkS" user "Front print") (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "/A")
  (gr_line (start 0 0) (end 80.3 0) (stroke (width 0.1)) (layer "Edge.Cuts") (uuid "edge"))
  (footprint "R" (layer "F.Cu") (uuid "r1") (at 20 20)
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu") (net 1 "GND") (uuid "p1"))
    (pad "2" smd rect (at 10 0) (size 2 2) (layers "F.Cu") (net 2 "/A") (uuid "p2"))
    (pad "3" smd rect (at 20 0) (size 2 2) (layers "F.Cu") (net 1 "GND") (uuid "p3")))
  (gr_line (start 0 0) (end 0 60) (stroke (width 0.1)) (layer "Edge.Cuts") (uuid "edge2")))"#;

fn person() -> Person {
    Person::at(Document::new("board.kicad_pcb".into(), Board::parse(BOARD).unwrap()))
}

fn mm(x: f64, y: f64) -> ecad_geom::Pt {
    pt((x * 1e6) as i32, (y * 1e6) as i32)
}

#[test]
fn lines_go_from_click_to_click_and_catch_the_ends_of_others() {
    let mut p = person();
    let count = p.doc().board.shapes.len();
    let before = p.doc().layers.len();
    p.app.run(Command::Line);
    assert_eq!(p.doc().active, Some(Surface::Layer(Layer::F_SILK)));
    assert!(p.doc().layers.len() > before);
    p.clicks(10.0, 30.0);
    p.clicks(40.0, 40.0);
    // Near the end of the board's edge, which is not on the grid.
    p.clicks(80.2, 0.1);
    assert_eq!(p.doc().board.shapes.len(), count);
    p.presses(Key::Enter);
    let new = &p.doc().board.shapes[count..];
    let lines: Vec<_> = new.iter().map(|s| s.geometry.clone()).collect();
    assert!(matches!(lines[0], Geometry::Line(a, b) if (a, b) == (mm(10.0, 30.0), mm(40.0, 40.0))));
    assert!(matches!(lines[1], Geometry::Line(a, b) if (a, b) == (mm(40.0, 40.0), mm(80.3, 0.0))));
    assert_eq!(lines.len(), 2);
    assert!(new.iter().all(|s| s.layers.contains(Layer::F_SILK)));

    // All of it was one step, and the tool goes away with its layers.
    p.presses(Key::Escape);
    assert_eq!(p.doc().active, None);
    p.app.run(Command::Undo);
    assert_eq!(p.doc().board.shapes.len(), count);
}

#[test]
fn an_outline_is_pulled_open_in_one_go() {
    let mut p = person();
    p.presses(Key::Letter('o'));
    p.drags([10.0, 10.0], [50.0, 40.0]);
    // It takes the place of the edge that was never closed.
    let new = p.doc().board.shapes.last().unwrap();
    assert_eq!(p.doc().board.shapes.len(), 1);
    assert!(new.layers.contains(Layer::EDGE));
    let Geometry::Rect { a, b, .. } = new.geometry else { panic!("{:?}", new.geometry) };
    assert_eq!((a, b), (mm(10.0, 10.0), mm(50.0, 40.0)));
    // The tool is done.
    p.clicks(70.0, 50.0);
    p.clicks(75.0, 55.0);
    assert_eq!(p.doc().board.shapes.len(), 1);
}

#[test]
fn a_copper_area_takes_the_net_under_its_first_corner() {
    let mut p = person();
    // Without a hint it is for the net with the most pads.
    for (first, net) in [([10.0, 30.0], "GND"), ([30.0, 20.0], "/A")] {
        p.presses(Key::Letter('p'));
        p.clicks(first[0], first[1]);
        p.clicks(60.0, 25.0);
        p.clicks(60.0, 50.0);
        p.clicks(10.0, 50.0);
        p.presses(Key::Enter);
        let board = &p.doc().board;
        let zone = board.zones.last().unwrap();
        assert_eq!(board.nets[zone.net.0 as usize], net);
        assert_ne!(zone.net, NetId::NONE);
        assert!(zone.layers.contains(Layer::F_CU));
        assert!(matches!(p.doc().selection[..], [Target::Item(_)]));
    }
    // The second lies over the first, so it goes before it.
    let zones = &p.doc().board.zones;
    assert_eq!((zones.len(), zones[0].priority, zones[1].priority), (2, 0, 1));
}

#[test]
fn the_layer_can_be_changed_while_drawing() {
    let mut p = person();
    p.presses(Key::Letter('s'));
    p.clicks(10.0, 30.0);
    p.presses(Key::PageDown);
    p.clicks(20.0, 40.0);
    let last = |p: &Person| p.doc().board.shapes.last().unwrap().layers;
    assert!(last(&p).contains(Layer::B_CU));
    // The next one goes there too, but an area of copper never goes on the print.
    p.clicks(30.0, 30.0);
    p.clicks(40.0, 40.0);
    assert!(last(&p).contains(Layer::B_CU));
}

#[test]
fn text_on_the_back_can_be_read_from_the_back() {
    let mut p = person();
    p.app.run(Command::Flip);
    p.wait(1.0);
    p.app.run(Command::BoardText);
    p.clicks(20.0, 40.0);
    p.types("Back");
    p.presses(Key::Enter);
    let text = p.doc().board.texts.last().unwrap();
    assert_eq!((text.text.as_str(), text.layer), ("Back", Layer::B_SILK));
    assert!(text.mirror);
    // Nothing typed, nothing made.
    p.clicks(20.0, 50.0);
    p.presses(Key::Enter);
    assert_eq!(p.doc().board.texts.len(), 1);
}

#[test]
fn escape_and_undo_take_back_what_is_begun_only() {
    let mut p = person();
    let count = p.doc().board.shapes.len();
    p.presses(Key::Letter('c'));
    p.clicks(20.0, 40.0);
    p.clicks(25.0, 40.0);
    p.clicks(50.0, 40.0);
    p.app.run(Command::Undo);
    assert_eq!(p.doc().board.shapes.len(), count + 1);
    p.clicks(50.0, 40.0);
    p.presses(Key::Escape);
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.does(Event::Press(Button::Left));
    p.does(Event::Release(Button::Left));
    assert_eq!(p.doc().board.shapes.len(), count + 1);
}

#[test]
fn an_area_goes_to_another_net() {
    let mut p = person();
    p.presses(Key::Letter('p'));
    p.drags([10.0, 30.0], [60.0, 30.0]);
    p.clicks(60.0, 50.0);
    p.presses(Key::Enter);
    let zone = p.doc().selection[0];
    let doc = p.app.doc.as_mut().unwrap();
    let net = |d: &Document| d.board.nets[d.board.zones[0].net.0 as usize].clone();
    assert_eq!(net(doc), "GND");
    let choices = doc.control(&Setting::Net);
    assert_eq!(choices, Control::Choose(["GND", "/A", "no net"].map(str::to_owned).into()));
    doc.set(&[zone], &Setting::Net, "/A", Unit::Millimetre).unwrap();
    assert_eq!(net(doc), "/A");
    let zone = doc.selection[0];
    assert!(doc.set(&[zone], &Setting::Net, "/B", Unit::Millimetre).is_err());
    doc.set(&[zone], &Setting::Net, "no net", Unit::Millimetre).unwrap();
    assert_eq!(doc.board.zones[0].net, NetId::NONE);
}

#[test]
fn a_copper_area_is_pulled_open_or_covers_the_board() {
    let mut p = person();
    let corners = |p: &Person| {
        let zone = p.doc().board.zones.last().unwrap();
        zone.outline[0].points().to_vec()
    };
    p.presses(Key::Letter('p'));
    p.drags([10.0, 30.0], [60.0, 50.0]);
    let pulled = [mm(10.0, 30.0), mm(60.0, 30.0), mm(60.0, 50.0), mm(10.0, 50.0)];
    assert_eq!(corners(&p), pulled);
    p.presses(Key::Letter('p'));
    p.presses(Key::Enter);
    assert_eq!(p.doc().board.zones.len(), 2);
    assert_eq!(corners(&p), [mm(0.0, 0.0), mm(80.3, 0.0), mm(80.3, 60.0), mm(0.0, 60.0)]);
    // The large one lies below the small one.
    let priorities: Vec<u32> = p.doc().board.zones.iter().map(|z| z.priority).collect();
    assert_eq!(priorities, [1, 0]);
}
