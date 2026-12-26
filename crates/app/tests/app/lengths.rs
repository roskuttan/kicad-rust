//! Making tracks as long as others.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::{Document, track_length};
use ecad_app::input::{Button, Event, Key, Mods};
use ecad_board::Board;

/// Tracks of 30 and 20 mm next to a track that is in the way, and a USB pair of which one line is
/// 4 mm shorter.
const BOARD: &str = r#"(kicad_pcb (version 20260710) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user)
    (5 "F.SilkS" user) (25 "Edge.Cuts" user))
  (gr_rect (start 0 0) (end 60 45) (stroke (width 0.1)) (fill no) (layer "Edge.Cuts") (uuid "edge"))
  (footprint "J" (layer "F.Cu") (uuid "f1") (at 10 10) (property "Reference" "J1" (at 0 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.4 0.4) (layers "F.Cu") (net "D0") (uuid "a1"))
    (pad "2" smd rect (at 0 10) (size 0.4 0.4) (layers "F.Cu") (net "D1") (uuid "a2"))
    (pad "3" smd rect (at 0 24.8) (size 0.3 0.3) (layers "F.Cu") (net "USB_D+") (uuid "a3"))
    (pad "4" smd rect (at 0 25.2) (size 0.3 0.3) (layers "F.Cu") (net "USB_D-") (uuid "a4")))
  (footprint "J" (layer "F.Cu") (uuid "f2") (at 40 10) (property "Reference" "J2" (at 0 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.4 0.4) (layers "F.Cu") (net "D0") (uuid "b1"))
    (pad "2" smd rect (at -10 10) (size 0.4 0.4) (layers "F.Cu") (net "D1") (uuid "b2"))
    (pad "3" smd rect (at -10 24.8) (size 0.3 0.3) (layers "F.Cu") (net "USB_D+") (uuid "b3"))
    (pad "4" smd rect (at -14 25.2) (size 0.3 0.3) (layers "F.Cu") (net "USB_D-") (uuid "b4")))
  (segment (start 10 10) (end 40 10) (width 0.2) (layer "F.Cu") (net "D0") (uuid "t1"))
  (segment (start 10 20) (end 30 20) (width 0.2) (layer "F.Cu") (net "D1") (uuid "t2"))
  (segment (start 10 34.8) (end 30 34.8) (width 0.2) (layer "F.Cu") (net "USB_D+") (uuid "t3"))
  (segment (start 10 35.2) (end 26 35.2) (width 0.2) (layer "F.Cu") (net "USB_D-") (uuid "t4")))"#;

fn person() -> Person {
    let doc = Document::new("board.kicad_pcb".into(), Board::parse(BOARD).unwrap());
    let mut p = Person::at(doc);
    p.presses(Key::Letter('l'));
    p.waits_for_the_router();
    p
}

/// How long the tracks of a net are, in millimetres.
fn length(p: &Person, net: &str) -> f64 {
    let board = &p.doc().board;
    let own = board.tracks.iter().filter(|t| &*board.nets[t.net.0 as usize] == net);
    own.map(track_length).sum::<f64>() / 1e6
}

fn shapes(p: &Person) -> usize {
    p.doc().board.others.iter().filter(|o| o.0 == "generated").count()
}

fn note(p: &Person) -> String {
    p.app.match_note()
}

#[test]
fn a_length_is_typed_and_a_shape_put_down() {
    let mut p = person();
    p.points(20.0, 20.0);
    p.waits_for_the_router();
    assert!(note(&p).contains("Type a length"), "{}", note(&p));
    // The connection is lit, but nothing would change.
    assert!(p.app.laid().unwrap().2.is_empty());

    p.presses(Key::Letter('2'));
    p.types("2");
    p.types("5");
    // Other keys are no commands now.
    p.presses(Key::Letter('.'));
    p.types(".5");
    p.presses(Key::Enter);
    p.waits_for_the_router();
    let (_, _, hidden) = p.app.laid().expect("a shape is shown");
    assert_eq!(hidden.len(), 1);
    assert_eq!((length(&p, "D1"), shapes(&p)), (20.0, 0));

    p.clicks(20.0, 20.0);
    p.waits_for_the_router();
    assert!((length(&p, "D1") - 25.5).abs() < 0.011, "{}", length(&p, "D1"));
    assert_eq!(shapes(&p), 1);
    // It goes on with the next one.
    p.clicks(20.0, 34.8);
    p.waits_for_the_router();
    assert!((length(&p, "USB_D+") - 25.5).abs() < 0.011, "{}", length(&p, "USB_D+"));
    assert!((length(&p, "USB_D-") - 25.5).abs() < 0.011, "{}", length(&p, "USB_D-"));

    p.command('z');
    p.command('z');
    assert_eq!((length(&p, "D1"), length(&p, "USB_D+"), shapes(&p)), (20.0, 20.0, 0));
}

#[test]
fn a_track_gets_as_long_as_another_one() {
    let mut p = person();
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.clicks(20.0, 10.0);
    p.does(Event::Mods(Mods::default()));
    p.waits_for_the_router();
    // Only between the two places.
    p.drags([22.0, 20.0], [28.0, 20.0]);
    p.waits_for_the_router();
    assert!((length(&p, "D1") - 30.0).abs() < 0.011, "{}", length(&p, "D1"));
    let board = &p.doc().board;
    let own = board.tracks.iter().filter(|t| &*board.nets[t.net.0 as usize] == "D1");
    let off = own.flat_map(|t| [t.start, t.end]).filter(|p| p.y != 20_000_000);
    assert!(off.clone().count() > 4);
    assert!(off.map(|p| p.x).all(|x| (22_000_000..=28_000_000).contains(&x)));
}

#[test]
fn a_shape_is_taken_up_and_put_somewhere_else() {
    let mut p = person();
    p.presses(Key::Letter('2'));
    p.types("4");
    p.presses(Key::Enter);
    p.clicks(15.0, 20.0);
    p.waits_for_the_router();
    let middle = |p: &Person| {
        let board = &p.doc().board;
        let own = board.tracks.iter().filter(|t| &*board.nets[t.net.0 as usize] == "D1");
        let off: Vec<_> =
            own.flat_map(|t| [t.start, t.end]).filter(|p| p.y != 20_000_000).collect();
        let (least, most) = (off.iter().map(|p| p.x).min(), off.iter().map(|p| p.x).max());
        f64::from(least.unwrap()).midpoint(f64::from(most.unwrap())) / 1e6
    };
    assert!((middle(&p) - 15.0).abs() < 0.6, "{}", middle(&p));
    let leg = {
        let board = &p.doc().board;
        let leg =
            board.tracks.iter().find(|t| t.start.x == t.end.x && t.net == board.tracks[1].net);
        let leg = leg.expect("a shape has legs");
        [f64::from(leg.start.x) / 1e6, f64::from(leg.start.y).midpoint(f64::from(leg.end.y)) / 1e6]
    };
    p.points(leg[0], leg[1]);
    p.waits_for_the_router();
    assert!(note(&p).contains("takes this shape up"), "{}", note(&p));

    p.clicks(leg[0], leg[1]);
    p.waits_for_the_router();
    assert_eq!((length(&p, "D1"), shapes(&p)), (20.0, 0));
    // It follows the pointer, also far away from its track.
    p.points(25.0, 15.0);
    p.waits_for_the_router();
    assert!(!p.app.laid().unwrap().2.is_empty());
    // Back it goes.
    p.presses(Key::Escape);
    p.waits_for_the_router();
    assert!((length(&p, "D1") - 24.0).abs() < 0.011 && (middle(&p) - 15.0).abs() < 0.6);

    p.clicks(leg[0], leg[1]);
    p.clicks(25.0, 15.0);
    p.waits_for_the_router();
    assert!((length(&p, "D1") - 24.0).abs() < 0.011, "{}", length(&p, "D1"));
    assert!((middle(&p) - 25.0).abs() < 0.6, "{}", middle(&p));
    // That was one step.
    p.command('z');
    p.waits_for_the_router();
    assert!((middle(&p) - 15.0).abs() < 0.6, "{}", middle(&p));

    // The shape is off before the button goes up, and the click still counts.
    p.clicks(leg[0], leg[1]);
    p.points(25.0, 15.0);
    p.does(Event::Press(Button::Left));
    p.waits_for_the_router();
    assert_eq!(shapes(&p), 0);
    p.does(Event::Release(Button::Left));
    p.waits_for_the_router();
    assert!((middle(&p) - 25.0).abs() < 0.6, "{}", middle(&p));
    p.command('z');
    p.waits_for_the_router();

    p.points(leg[0], leg[1]);
    p.presses(Key::Delete);
    p.waits_for_the_router();
    assert_eq!((length(&p, "D1"), shapes(&p)), (20.0, 0));
    // Nothing is lost if another tool comes while a shape is in the hand.
    p.command('z');
    p.clicks(leg[0], leg[1]);
    p.waits_for_the_router();
    assert_eq!(shapes(&p), 0);
    p.app.run(Command::Track);
    assert_eq!(shapes(&p), 1);
}

#[test]
fn all_that_is_wrong_gets_right_at_once() {
    let mut p = person();
    // Both lines of USB should be equally long, no rule needed.
    p.points(18.0, 35.2);
    p.waits_for_the_router();
    assert_eq!(p.app.laid().unwrap().2.len(), 1, "{}", note(&p));
    p.presses(Key::Letter('j'));
    p.wait(1.0);
    p.waits_for_the_router();
    assert_eq!(p.app.laid().unwrap().2.len(), 1, "{}", note(&p));
    p.presses(Key::Escape);
    p.app.match_everything();
    p.waits_for_the_router();
    let apart = length(&p, "USB_D+") - length(&p, "USB_D-");
    assert!(apart.abs() < 3.0, "{apart}");
    assert_eq!(length(&p, "D1"), 20.0);
    p.command('z');
    assert_eq!(length(&p, "USB_D-"), 16.0);
}
