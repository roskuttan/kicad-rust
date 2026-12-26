//! Laying tracks and dragging them.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::{Document, Target};
use ecad_app::input::{Button, Event, Key, Mods};
use ecad_app::origin::Origin;
use ecad_board::{Board, Layer};
use ecad_geom::{Pt, pt};
use ecad_scene::Surface;

/// Two pads of net A, two of net B, and a track of net C that runs between them.
const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user)
    (5 "F.SilkS" user) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C")
  (gr_rect (start 0 0) (end 60 40) (stroke (width 0.1)) (fill no) (layer "Edge.Cuts") (uuid "edge"))
  (footprint "R" (layer "F.Cu") (uuid "r1") (at 10 10)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "A") (uuid "a1"))
    (pad "2" smd rect (at 0 20) (size 1 1) (layers "F.Cu") (net 2 "B") (uuid "b1")))
  (footprint "R" (layer "F.Cu") (uuid "r2") (at 30 10)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "A") (uuid "a2"))
    (pad "2" smd rect (at 0 20) (size 1 1) (layers "F.Cu") (net 2 "B") (uuid "b2")))
  (segment (start 15 20) (end 25 20) (width 0.25) (layer "F.Cu") (net 3) (uuid "c1"))
  (via (at 45 20) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 3) (uuid "v1")))"#;

fn person() -> Person {
    let mut p = Person::at(Document::new("board.kicad_pcb".into(), Board::parse(BOARD).unwrap()));
    while p.app.is_looking_for_loose() {
        p.wait(0.01);
    }
    p
}

fn mm(x: f64, y: f64) -> Pt {
    pt((x * 1e6) as i32, (y * 1e6) as i32)
}

/// The ends of the tracks of a net, by its number.
fn tracks(p: &Person, net: u32) -> Vec<[Pt; 2]> {
    let all = p.doc().board.tracks.iter().filter(|t| t.net.0 == net);
    all.map(|t| [t.start, t.end]).collect()
}

fn ends_at(tracks: &[[Pt; 2]], at: Pt) -> bool {
    tracks.iter().flatten().any(|&p| p == at)
}

#[test]
fn a_track_goes_from_pad_to_pad() {
    let mut p = person();
    p.points(10.1, 10.2);
    p.presses(Key::Letter('w'));
    p.waits_for_the_router();
    assert_eq!(p.doc().active, Some(Surface::Layer(Layer::F_CU)));
    p.points(20.0, 14.0);
    p.waits_for_the_router();
    let (head, pushed, hidden) = p.app.laid().unwrap();
    assert!(head.sheets.iter().any(|s| !s.bars.is_empty()));
    assert!(pushed.sheets.iter().all(|s| s.bars.is_empty()));
    assert!(hidden.is_empty());
    assert!(tracks(&p, 1).is_empty());
    // It ends by itself at the other pad, and the tool is ready for the next one.
    p.clicks(30.2, 10.1);
    p.waits_for_the_router();
    let new = tracks(&p, 1);
    assert!(ends_at(&new, mm(10.0, 10.0)) && ends_at(&new, mm(30.0, 10.0)), "{new:?}");
    assert!(p.app.laid().is_none());
    p.presses(Key::Escape);
    assert_eq!(p.doc().active, None);
    p.app.run(Command::Undo);
    assert!(tracks(&p, 1).is_empty());
}

#[test]
fn others_move_aside_and_come_back() {
    let mut p = person();
    let before = tracks(&p, 3);
    p.app.run(Command::Track);
    p.clicks(10.0, 30.0);
    p.points(20.0, 20.0);
    p.waits_for_the_router();
    let item = p.doc().first_track;
    assert_eq!(p.app.laid().unwrap().2, [item]);
    p.points(10.0, 25.0);
    p.waits_for_the_router();
    assert!(p.app.laid().unwrap().2.is_empty());
    // Until something is kept, the board stays as it was.
    p.points(20.0, 20.0);
    p.waits_for_the_router();
    p.presses(Key::Escape);
    p.waits_for_the_router();
    assert_eq!(tracks(&p, 3), before);
    assert!(!p.app.doc.as_ref().unwrap().can_undo());
    p.wait(1.0);
    p.clicks(10.0, 30.0);
    p.clicks(20.0, 20.0);
    p.presses(Key::Escape);
    p.waits_for_the_router();
    assert_ne!(tracks(&p, 3), before);
    let new = tracks(&p, 2);
    assert!(ends_at(&new, mm(10.0, 30.0)) && ends_at(&new, mm(20.0, 20.0)), "{new:?}");
    p.app.run(Command::Undo);
    assert_eq!((tracks(&p, 3), tracks(&p, 2).len()), (before, 0));
}

#[test]
fn a_via_changes_sides_and_the_view_with_it() {
    let mut p = person();
    p.app.run(Command::Track);
    p.clicks(10.0, 10.0);
    p.points(15.0, 10.0);
    p.presses(Key::Letter('v'));
    p.clicks(15.0, 10.0);
    p.waits_for_the_router();
    assert_eq!(p.doc().active, Some(Surface::Layer(Layer::B_CU)));
    p.points(20.0, 10.0);
    // The second one leads back.
    p.presses(Key::Letter('v'));
    p.clicks(20.0, 10.0);
    p.clicks(30.0, 10.0);
    p.waits_for_the_router();
    let board = &p.doc().board;
    let new: Vec<Pt> = board.vias.iter().filter(|v| v.net.0 == 1).map(|v| v.position).collect();
    assert_eq!(new, [mm(15.0, 10.0), mm(20.0, 10.0)]);
    let back: Vec<_> = board.tracks.iter().filter(|t| t.layer == Layer::B_CU).collect();
    assert_eq!(back.len(), 1);
    assert_eq!(p.doc().active, Some(Surface::Layer(Layer::F_CU)));
}

#[test]
fn clicks_can_be_taken_back_one_by_one() {
    let mut p = person();
    p.app.run(Command::Track);
    for (x, y) in [(10.0, 10.0), (12.0, 10.0), (12.0, 15.0)] {
        p.clicks(x, y);
        p.wait(1.0);
    }
    p.presses(Key::Backspace);
    p.command('z');
    p.waits_for_the_router();
    // Both corners are gone, and the track still follows the pointer.
    assert!(p.app.laid().is_some());
    p.presses(Key::Backspace);
    p.waits_for_the_router();
    assert!(p.app.laid().is_none());
    assert!(tracks(&p, 1).is_empty());
}

#[test]
fn it_ends_at_the_last_click_if_it_cannot_go_on() {
    let mut p = person();
    p.app.run(Command::Track);
    p.clicks(10.0, 10.0);
    // A pad of another net, which does not move aside.
    p.points(10.0, 30.0);
    p.waits_for_the_router();
    p.clicks(10.0, 30.0);
    p.presses(Key::Enter);
    p.waits_for_the_router();
    assert!(p.app.laid().is_none());
    assert!(!tracks(&p, 1).is_empty());
}

#[test]
fn it_starts_at_the_open_connection_that_is_shown() {
    let mut p = person();
    p.points(55.0, 38.0);
    p.presses(Key::Letter('j'));
    let chosen = p.has();
    p.wait(1.0);
    p.presses(Key::Letter('w'));
    p.waits_for_the_router();
    let head = p.app.laid().expect("a track is begun").0;
    assert!(head.sheets.iter().any(|s| !s.bars.is_empty()));
    p.presses(Key::Enter);
    p.waits_for_the_router();
    let net = if chosen[0].contains('A') { 1 } else { 2 };
    assert!(!tracks(&p, net).is_empty(), "{chosen:?}");
}

#[test]
fn a_track_is_dragged_and_stays_selected() {
    let mut p = person();
    p.clicks(18.0, 20.0);
    p.wait(1.0);
    assert_eq!(p.doc().selection, [Target::Item(p.doc().first_track)]);
    p.drags([18.0, 20.0], [18.0, 17.0]);
    p.waits_for_the_router();
    let new = tracks(&p, 3);
    assert_eq!(new.len(), 3);
    assert!(new.contains(&[mm(18.0, 17.0), mm(22.0, 17.0)]), "{new:?}");
    assert!(ends_at(&new, mm(15.0, 20.0)) && ends_at(&new, mm(25.0, 20.0)), "{new:?}");
    assert_eq!(p.doc().selection.len(), 1);
    p.app.run(Command::Undo);

    // With the key it follows until the next click.
    p.clicks(45.0, 20.0);
    p.presses(Key::Letter('m'));
    p.points(48.0, 24.0);
    p.waits_for_the_router();
    assert_eq!(p.app.laid().unwrap().2, [p.doc().first_via]);
    p.presses(Key::Escape);
    p.waits_for_the_router();
    assert_eq!(p.doc().board.vias[0].position, mm(45.0, 20.0));
    p.points(45.0, 20.0);
    p.presses(Key::Letter('m'));
    p.clicks(48.0, 24.0);
    p.waits_for_the_router();
    assert_eq!(p.doc().board.vias[0].position, mm(48.0, 24.0));
}

#[test]
fn without_the_router_a_track_moves_alone() {
    let mut p = person();
    p.clicks(18.0, 20.0);
    p.presses(Key::Letter('t'));
    p.wait(1.0);
    p.drags([18.0, 20.0], [18.0, 10.0]);
    assert_eq!(tracks(&p, 3), [[mm(15.0, 10.0), mm(25.0, 10.0)]]);
}

#[test]
fn keys_of_other_tools_work() {
    let mut p = person();
    p.app.prefs.origin = Some(Origin::Altium);
    p.points(10.0, 10.0);
    p.presses(Key::Letter('p'));
    p.presses(Key::Letter('t'));
    p.points(20.0, 14.0);
    p.waits_for_the_router();
    let bars = |p: &Person| -> Vec<_> {
        let head = p.app.laid().unwrap().0;
        head.sheets.iter().flat_map(|s| &s.bars).map(|b| (b.center, b.along)).collect()
    };
    let before = bars(&p);
    // It bends the other way, and goes on.
    p.presses(Key::Space);
    p.waits_for_the_router();
    assert_ne!(bars(&p), before);
}

#[test]
fn nothing_is_lost_when_something_else_comes() {
    let mut p = person();
    p.app.run(Command::Track);
    p.clicks(10.0, 10.0);
    p.clicks(12.0, 14.0);
    p.points(20.0, 14.0);
    p.presses(Key::Letter('d'));
    let new = tracks(&p, 1);
    assert!(ends_at(&new, mm(12.0, 14.0)), "{new:?}");
}

#[test]
fn the_width_can_be_chosen_on_the_way() {
    let mut p = person();
    p.app.run(Command::Track);
    p.clicks(10.0, 10.0);
    p.points(12.0, 10.0);
    p.waits_for_the_router();
    let widths = |p: &Person| -> Vec<i32> {
        p.doc().board.tracks.iter().filter(|t| t.net.0 == 1).map(|t| t.width).collect()
    };
    p.presses(Key::Letter('w'));
    p.clicks(14.0, 10.0);
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::Letter('w'));
    p.presses(Key::Letter('w'));
    p.does(Event::Mods(Mods::default()));
    p.points(16.0, 10.0);
    p.presses(Key::Enter);
    p.waits_for_the_router();
    let new = widths(&p);
    assert!(new.len() == 2 && new[0] > new[1], "{new:?}");
}

#[test]
fn a_track_can_be_pulled_like_a_line() {
    let mut p = person();
    p.app.run(Command::Track);
    p.points(10.0, 10.0);
    p.does(Event::Press(Button::Left));
    p.points(20.0, 10.0);
    p.points(30.0, 10.0);
    p.does(Event::Release(Button::Left));
    p.waits_for_the_router();
    assert!(ends_at(&tracks(&p, 1), mm(30.0, 10.0)));
}

/// A clock over a layer of ground that has a slot, and a clock pair of 100 ohms.
fn fast() -> Person {
    let slot = "(xy 1 1) (xy 29 1) (xy 29 35) (xy 31 35) (xy 31 1) (xy 59 1) (xy 59 39) (xy 1 39)";
    let chip = |name: &str, x: i32| {
        format!(
            r#"(footprint "Package_DFN:QFN-56" (layer "F.Cu") (uuid "{name}") (at {x} 10)
  (property "Reference" "{name}" (at 0 0) (layer "F.SilkS")) (property "Value" "CHIP" (at 0 0) (layer "F.Fab"))
  (pad "1" smd rect (at 0 0) (size 0.3 0.2) (layers "F.Cu") (net 1 "/USB_D+") (pinfunction "USB_D+") (uuid "{name}1"))
  (pad "2" smd rect (at 0 0.6) (size 0.3 0.2) (layers "F.Cu") (net 2 "/USB_D-") (pinfunction "USB_D-") (uuid "{name}2"))
  (pad "3" smd rect (at 0 10) (size 0.3 0.2) (layers "F.Cu") (net 3 "/CLK") (pinfunction "CLK") (uuid "{name}3"))
  (pad "4" smd rect (at 0 15) (size 0.3 0.2) (layers "F.Cu") (net 4 "GND") (pinfunction "GND") (uuid "{name}4")))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20240108) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (setup (stackup
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "prepreg") (thickness 0.2) (epsilon_r 4.3))
    (layer "In1.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 2" (type "core") (thickness 1.1) (epsilon_r 4.4))
    (layer "In2.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 3" (type "prepreg") (thickness 0.2) (epsilon_r 4.3))
    (layer "B.Cu" (type "copper") (thickness 0.035))))
  (net 0 "") (net 1 "/USB_D+") (net 2 "/USB_D-") (net 3 "/CLK") (net 4 "GND")
  (gr_rect (start 0 0) (end 60 40) (stroke (width 0.1)) (fill no) (layer "Edge.Cuts") (uuid "edge"))
  {} {}
  (zone (net 4) (net_name "GND") (layer "In1.Cu") (uuid "z1") (fill yes) (polygon (pts {slot}))
    (filled_polygon (layer "In1.Cu") (pts {slot}))))"#,
        chip("U1", 10),
        chip("U2", 50)
    );
    let board = Board::parse(&text).unwrap();
    let mut p = Person::at(Document::new("board.kicad_pcb".into(), board));
    while p.app.is_looking_for_loose() {
        p.wait(0.01);
    }
    p
}

impl Person {
    fn waits_for_advice(&mut self) {
        while self.app.is_routing() || self.app.is_advising() {
            self.wait(0.01);
        }
    }
}

#[test]
fn a_fast_track_gets_its_width_by_itself() {
    let mut p = fast();
    p.app.run(Command::Track);
    p.points(10.0, 10.0);
    p.waits_for_advice();
    p.clicks(10.0, 10.0);
    p.clicks(50.0, 10.0);
    p.waits_for_advice();
    let widths = |p: &Person| p.doc().board.tracks.iter().map(|t| t.width).collect::<Vec<_>>();
    let width = |p: &Person| widths(p).into_iter().max().unwrap();
    assert!((210_000..=350_000).contains(&width(&p)), "{}", width(&p));
    let needed = width(&p);
    // It is as narrow as the pads there.
    let sides = widths(&p);
    assert_eq!((sides[0], *sides.last().unwrap()), (200_000, 200_000), "{sides:?}");
    // What the person has chosen counts more.
    p.app.run(Command::Undo);
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('w'));
    p.clicks(50.0, 10.0);
    p.waits_for_advice();
    assert!(width(&p) > needed, "{needed}");
    // Also that it keeps its width.
    p.app.run(Command::Undo);
    p.app.use_necks(false);
    p.clicks(10.0, 10.0);
    p.clicks(50.0, 10.0);
    p.waits_for_advice();
    assert!(widths(&p).iter().all(|&w| w == width(&p)), "{:?}", widths(&p));
}

#[test]
fn it_says_what_is_wrong_while_a_track_is_laid() {
    let mut p = fast();
    p.app.run(Command::Track);
    p.clicks(10.0, 20.0);
    p.points(25.0, 20.0);
    p.waits_for_advice();
    assert!(p.app.track_tips().is_empty(), "{:?}", p.app.track_tips());
    p.points(45.0, 20.0);
    p.waits_for_advice();
    let keys: Vec<_> = p.app.track_tips().iter().map(|t| t.key).collect();
    assert_eq!(keys, ["plane-gap"]);
    p.points(25.0, 20.0);
    p.waits_for_advice();
    assert!(p.app.track_tips().is_empty());
}

/// The ends of all tracks of a net on a board like `fast`.
fn has_ends(p: &Person, net: u32, ends: [Pt; 2]) -> bool {
    let all = tracks(p, net);
    ends.iter().all(|&e| ends_at(&all, e))
}

#[test]
fn both_lines_of_a_pair_go_together() {
    let mut p = fast();
    p.app.run(Command::Track);
    p.points(10.0, 10.0);
    p.waits_for_advice();
    assert!(p.app.track_note().unwrap().contains("both lines"), "{:?}", p.app.track_note());
    p.clicks(10.0, 10.0);
    p.points(30.0, 14.0);
    p.waits_for_advice();
    assert!(p.app.track_note().unwrap().starts_with("/USB_D+ / -"), "{:?}", p.app.track_note());
    p.clicks(50.0, 10.0);
    p.waits_for_advice();
    assert!(p.app.laid().is_none());
    assert!(has_ends(&p, 1, [mm(10.0, 10.0), mm(50.0, 10.0)]), "{:?}", tracks(&p, 1));
    assert!(has_ends(&p, 2, [mm(10.0, 10.6), mm(50.0, 10.6)]), "{:?}", tracks(&p, 2));
    // One step back takes both away.
    p.app.run(Command::Undo);
    assert!(tracks(&p, 1).is_empty() && tracks(&p, 2).is_empty());
}

#[test]
fn a_pair_can_be_split_and_joined_on_the_way() {
    let mut p = fast();
    p.app.run(Command::Track);
    p.clicks(10.0, 10.0);
    p.points(30.0, 10.0);
    p.presses(Key::Letter('b'));
    p.waits_for_advice();
    assert!(p.app.track_note().unwrap().starts_with("/USB_D+   "), "{:?}", p.app.track_note());
    p.presses(Key::Letter('b'));
    p.waits_for_advice();
    assert!(p.app.track_note().unwrap().starts_with("/USB_D+ / -"), "{:?}", p.app.track_note());
    p.presses(Key::Letter('b'));
    p.clicks(50.0, 10.0);
    p.waits_for_advice();
    assert!(has_ends(&p, 1, [mm(10.0, 10.0), mm(50.0, 10.0)]));
    assert!(tracks(&p, 2).is_empty());
    // It stays so until it is changed again.
    p.wait(1.0);
    p.clicks(10.0, 10.6);
    p.clicks(50.0, 10.6);
    p.waits_for_advice();
    assert!(has_ends(&p, 2, [mm(10.0, 10.6), mm(50.0, 10.6)]));
}

#[test]
fn a_pair_changes_sides_with_two_vias() {
    let mut p = fast();
    p.app.run(Command::Pair);
    p.clicks(10.0, 10.0);
    p.points(20.0, 10.0);
    p.presses(Key::Letter('v'));
    p.clicks(20.0, 10.3);
    p.points(30.0, 10.3);
    p.waits_for_advice();
    p.presses(Key::Enter);
    p.waits_for_advice();
    let board = &p.doc().board;
    let vias: Vec<u32> = board.vias.iter().map(|v| v.net.0).collect();
    assert!(vias == [1, 2] || vias == [2, 1], "{vias:?}");
    for net in [1, 2] {
        let back = board.tracks.iter().filter(|t| t.net.0 == net && t.layer == Layer::B_CU);
        assert!(back.count() > 0, "{net}");
    }
}

#[test]
fn a_click_on_a_pad_finds_the_way_around_corners() {
    let wall = |[a, b, c, d]: [i32; 4], id: usize| {
        format!(
            "(segment (start {a} {b}) (end {c} {d}) (width 0.25) (locked yes) (layer \"F.Cu\") (net 3) (uuid \"w{id}\"))\n"
        )
    };
    let walls = [[27, 6, 27, 14], [27, 6, 35, 6], [27, 14, 35, 14], [35, 6, 35, 9]];
    let walls: String = walls.into_iter().zip(1..).map(|(w, id)| wall(w, id)).collect();
    let text = BOARD.replace("  (via", &(walls + "  (via"));
    let mut p = Person::at(Document::new("board.kicad_pcb".into(), Board::parse(&text).unwrap()));
    p.presses(Key::Letter('w'));
    p.clicks(10.0, 10.0);
    p.points(30.0, 10.0);
    p.waits_for_the_router();
    assert!(p.app.laid().is_some());
    p.clicks(30.0, 10.0);
    p.waits_for_the_router();
    let new = tracks(&p, 1);
    assert!(ends_at(&new, mm(10.0, 10.0)) && ends_at(&new, mm(30.0, 10.0)), "{new:?}");
    assert!(p.app.laid().is_none());
}

#[test]
fn a_click_where_the_key_has_started_changes_nothing() {
    let mut p = fast();
    p.points(10.0, 20.0);
    p.presses(Key::Letter('w'));
    p.waits_for_advice();
    p.clicks(10.0, 20.0);
    p.points(20.0, 20.0);
    p.waits_for_advice();
    assert!(p.app.laid().is_some());
}

#[test]
fn a_net_without_a_partner_makes_no_pair() {
    let mut p = fast();
    p.app.run(Command::Pair);
    p.clicks(10.0, 20.0);
    p.waits_for_advice();
    assert!(p.app.laid().is_none());
    // The other tool lays it.
    p.app.run(Command::Track);
    p.clicks(10.0, 20.0);
    p.points(20.0, 20.0);
    p.waits_for_advice();
    assert!(p.app.laid().is_some());
}

/// The height of the longest straight track of a net.
fn height(p: &Person, net: u32) -> f64 {
    let all = tracks(p, net);
    let long = all.iter().max_by_key(|t| (t[1].x - t[0].x).abs()).unwrap();
    assert_eq!(long[0].y, long[1].y, "{all:?}");
    f64::from(long[0].y) * 1e-6
}

#[test]
fn both_lines_of_a_pair_are_dragged() {
    let mut p = fast();
    p.app.run(Command::Track);
    p.clicks(10.0, 10.0);
    p.clicks(50.0, 10.0);
    p.waits_for_advice();
    p.presses(Key::Escape);
    p.wait(1.0);
    let (first, second) = (height(&p, 1), height(&p, 2));
    let apart = second - first;
    assert!((0.1..1.0).contains(&apart), "{apart}");

    p.points(30.0, first);
    p.presses(Key::Letter('m'));
    p.points(30.0, first + 3.0);
    p.waits_for_the_router();
    let note = p.app.track_note().unwrap();
    assert!(note.starts_with("/USB_D+ / -") && note.contains("B one line"), "{note}");
    // Only one, and both again.
    p.presses(Key::Letter('b'));
    p.waits_for_the_router();
    let note = p.app.track_note().unwrap();
    assert!(note.starts_with("/USB_D+   ") && note.contains("B both lines"), "{note}");
    p.presses(Key::Letter('b'));
    p.clicks(30.0, first + 3.0);
    p.waits_for_the_router();
    let (low, lower) = (height(&p, 1), height(&p, 2));
    assert!((low - first - 3.0).abs() < 0.2, "{first} {low}");
    assert!((lower - low - apart).abs() < 1e-5, "{apart} {low} {lower}");
    assert!(has_ends(&p, 1, [mm(10.0, 10.0), mm(50.0, 10.0)]));
    assert!(has_ends(&p, 2, [mm(10.0, 10.6), mm(50.0, 10.6)]));
    p.app.run(Command::Undo);
    assert_eq!((height(&p, 1), height(&p, 2)), (first, second));
}

/// Three tracks side by side, and one that bends in a wide arc.
fn bus() -> Person {
    let track = |net: u32, y: f64| {
        format!(
            r#"(segment (start 10 {y}) (end 50 {y}) (width 0.25) (layer "F.Cu") (net {net}) (uuid "t{net}"))"#
        )
    };
    let board = format!(
        r#"(kicad_pcb (version 20240108) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C") (net 4 "D")
  (gr_rect (start 0 0) (end 60 40) (stroke (width 0.1)) (fill no) (layer "Edge.Cuts") (uuid "edge"))
  {} {} {}
  (arc (start 20 35) (mid 25 30) (end 30 35) (width 0.25) (layer "F.Cu") (net 4) (uuid "wide")))"#,
        track(1, 10.0),
        track(2, 10.6),
        track(3, 11.2)
    );
    let mut p = Person::at(Document::new("board.kicad_pcb".into(), Board::parse(&board).unwrap()));
    while p.app.is_looking_for_loose() {
        p.wait(0.01);
    }
    p
}

impl Person {
    fn also_clicks(&mut self, x: f64, y: f64) {
        self.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
        self.clicks(x, y);
        self.does(Event::Mods(Mods::default()));
    }
}

#[test]
fn selected_tracks_are_dragged_together() {
    let mut p = bus();
    p.clicks(30.0, 10.0);
    p.also_clicks(30.0, 10.6);
    assert_eq!(p.doc().selection.len(), 2);
    p.wait(1.0);
    // The third one makes way.
    p.points(30.0, 10.6);
    p.presses(Key::Letter('m'));
    for step in 1..=10 {
        p.points(30.0, 10.6 + 0.5 * f64::from(step));
        p.waits_for_the_router();
    }
    assert!(p.app.track_note().unwrap().starts_with("B / A"), "{:?}", p.app.track_note());
    p.clicks(30.0, 15.6);
    p.waits_for_the_router();
    let all = [1, 2, 3].map(|net| height(&p, net));
    assert!((all[1] - 15.6).abs() < 0.5, "{all:?}");
    assert!((all[1] - all[0] - 0.6).abs() < 1e-5 && all[2] - all[1] > 0.44, "{all:?}");
    assert_eq!(p.doc().selection.len(), 2);
}

#[test]
fn what_the_router_cannot_drag_moves_as_it_is() {
    let mut p = bus();
    p.clicks(25.0, 30.0);
    p.also_clicks(30.0, 10.0);
    assert_eq!(p.doc().selection.len(), 2);
    p.wait(1.0);
    p.points(30.0, 10.0);
    p.presses(Key::Letter('m'));
    p.waits_for_the_router();
    p.clicks(30.0, 7.0);
    assert!((height(&p, 1) - 7.0).abs() < 0.2, "{:?}", tracks(&p, 1));
    let arc = p.doc().board.tracks.iter().find(|t| t.net.0 == 4).unwrap();
    assert!((f64::from(arc.start.y) * 1e-6 - 32.0).abs() < 0.2, "{:?}", arc.start);
}

/// Two rows of four pads of the same nets, 20 mm apart, and a pad of a fifth net beside the first.
fn rows() -> Person {
    let mut text = String::from(
        r#"(kicad_pcb (version 20240108) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A0") (net 2 "A1") (net 3 "A2") (net 4 "A3") (net 5 "RUN") (net 6 "LED")
  (gr_rect (start 0 0) (end 60 40) (stroke (width 0.1)) (fill no) (layer "Edge.Cuts") (uuid "edge"))"#,
    );
    let pad = |i: u32, part: &str, net: u32| {
        let y = f64::from(i) * 0.8;
        format!(
            r#"(pad "{i}" smd rect (at 0 {y}) (size 1 0.4) (layers "F.Cu") (net {net}) (uuid "{part}{i}"))"#
        )
    };
    for (part, x, fifth) in [("a", 10, 5), ("b", 30, 6)] {
        text += &format!(r#"(footprint "U" (layer "F.Cu") (uuid "{part}") (at {x} 10)"#);
        text.extend((0..5).map(|i| pad(i, part, if i < 4 { i + 1 } else { fifth })));
        text.push(')');
    }
    text.push(')');
    let mut p = Person::at(Document::new("rows.kicad_pcb".into(), Board::parse(&text).unwrap()));
    while p.app.is_looking_for_loose() {
        p.wait(0.01);
    }
    p
}

#[test]
fn all_that_go_the_same_way_are_laid_side_by_side() {
    let mut p = rows();
    p.app.run(Command::Track);
    p.points(10.1, 10.0);
    p.waits_for_the_router();
    let note = p.app.track_note().unwrap();
    assert!(note.contains("G takes all 4"), "{note}");
    p.presses(Key::Letter('g'));
    p.waits_for_the_router();
    assert!(p.app.track_note().unwrap().starts_with("4 tracks"), "{:?}", p.app.track_note());
    p.clicks(10.0, 10.0);
    p.points(20.0, 16.0);
    p.waits_for_the_router();
    assert!(p.app.track_note().unwrap().starts_with("A0 and 3 more"), "{:?}", p.app.track_note());
    p.clicks(20.0, 16.0);
    p.wait(1.0);
    p.clicks(30.0, 10.0);
    p.waits_for_the_router();
    for net in 1..=4 {
        let (new, y) = (tracks(&p, net), 10.0 + 0.8 * f64::from(net - 1));
        assert!(ends_at(&new, mm(10.0, y)) && ends_at(&new, mm(30.0, y)), "{net}: {new:?}");
    }
    assert!(tracks(&p, 5).is_empty());
    // One step back takes all of them.
    p.app.run(Command::Undo);
    assert!((1..=4).all(|net| tracks(&p, net).is_empty()));
}

#[test]
fn a_group_is_put_together_with_shift() {
    let mut p = rows();
    p.app.run(Command::Track);
    p.also_clicks(10.0, 10.0);
    p.also_clicks(10.0, 11.6);
    p.also_clicks(10.0, 12.4);
    p.also_clicks(10.0, 11.6);
    p.waits_for_the_router();
    assert!(p.app.track_note().unwrap().starts_with("2 tracks"), "{:?}", p.app.track_note());
    p.clicks(10.0, 10.0);
    p.points(20.0, 11.0);
    p.waits_for_the_router();
    // One line goes on alone.
    p.presses(Key::Letter('b'));
    p.waits_for_the_router();
    assert_eq!(p.app.track_note().unwrap().split("   ").next(), Some("A0"));
    p.presses(Key::Escape);
    p.presses(Key::Escape);
    p.waits_for_the_router();
    assert!(p.app.laid().is_none());
}

#[test]
fn selected_pads_are_laid_together() {
    let mut p = rows();
    let pads = |p: &Person| -> Vec<Target> {
        let doc = p.doc();
        let is_mine = |i: &u32| match doc.item(*i).source {
            ecad_scene::Source::Pad { footprint, pad } => footprint == 0 && (1..3).contains(&pad),
            _ => false,
        };
        (0..doc.scene.items.len() as u32).filter(is_mine).map(Target::Item).collect()
    };
    let chosen = pads(&p);
    p.app.doc.as_mut().unwrap().selection = chosen;
    p.points(20.0, 11.0);
    p.presses(Key::Letter('w'));
    p.waits_for_the_router();
    assert!(p.app.track_note().unwrap().starts_with("A1 / 2"), "{:?}", p.app.track_note());
    p.clicks(30.0, 10.8);
    p.waits_for_the_router();
    assert!([2, 3].iter().all(|&net| !tracks(&p, net).is_empty()));
    assert!([1, 4].iter().all(|&net| tracks(&p, net).is_empty()));
}

#[test]
fn it_says_when_nothing_goes_the_same_way() {
    let mut p = rows();
    p.app.run(Command::Track);
    p.clicks(10.0, 13.2);
    p.points(15.0, 13.2);
    p.waits_for_the_router();
    p.presses(Key::Letter('g'));
    p.waits_for_the_router();
    assert!(p.app.laid().is_some());
    assert_eq!(p.app.track_note().unwrap().split("   ").next(), Some("RUN"));
}
