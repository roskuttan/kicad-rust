//! Where the current of a fast signal comes back, seen on the board.

use crate::person::Person;
use crate::tiny::squeeze;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::{Event, Key, Mods};
use ecad_board::Board;

/// Two clocks over a ground that has a slot under the shorter one.
fn board() -> String {
    let whole = "(xy 1 1) (xy 79 1) (xy 79 59) (xy 51 59) (xy 51 32) (xy 49 32) (xy 49 59) (xy 1 59)";
    let chip = |name: &str, x: f64, y: f64, net: &str, pin: &str| {
        format!(
            r#"(footprint "Package_DFN:QFN-56" (layer "F.Cu") (at {x} {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "CHIP" (at 0 0) (layer "F.Fab"))
            (pad "1" smd rect (at 0 0) (size 0.3 0.2) (layers "F.Cu") (net "{net}") (pinfunction "{pin}") (pintype "bidirectional"))
            (pad "2" smd rect (at 0 1) (size 0.3 0.2) (layers "F.Cu") (net "GND") (pinfunction "GND") (pintype "passive")))
            (via (at {x} {}) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND"))
            (segment (start {x} {}) (end {x} {}) (width 0.2) (layer "F.Cu") (net "GND"))"#,
            y + 1.8,
            y + 1.0,
            y + 1.8
        )
    };
    let chips = [
        chip("U1", 10.0, 15.0, "/SPI_SCK", "SCK"),
        chip("U2", 70.0, 15.0, "/SPI_SCK", "SCK"),
        chip("U3", 30.0, 45.0, "/CLK", "CLK"),
        chip("U4", 70.0, 45.0, "/CLK", "CLK"),
    ];
    format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 80 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {}
        (segment (start 10 15) (end 70 15) (width 0.3) (layer "F.Cu") (net "/SPI_SCK"))
        (segment (start 30 45) (end 70 45) (width 0.3) (layer "F.Cu") (net "/CLK"))
        (zone (net "GND") (layer "In1.Cu") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
            (fill yes) (polygon (pts {whole})) (filled_polygon (layer "In1.Cu") (pts {whole}))))"#,
        chips.concat()
    )
}

fn clocks() -> Person {
    Person::at(Document::new("a.kicad_pcb".into(), Board::parse(board()).unwrap()))
}

impl Person {
    fn asks_for_the_way_back(&mut self) {
        self.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
        self.presses(Key::F(12));
        self.does(Event::Mods(Mods::default()));
    }

    /// The part near the track and how many millimetres half of the current goes aside.
    fn sees_current_of(&mut self, net: &str) -> (f64, f64) {
        self.waits_until(net, |p| matches!(p.app.way_back(), Some(Ok((n, ..))) if n == net));
        let Some(Ok((_, near, aside))) = self.app.way_back() else { panic!() };
        (near, aside)
    }
}

#[test]
fn the_signal_with_the_largest_loop_comes_first() {
    let mut p = clocks();
    p.wait(0.2);
    assert!(p.app.way_back().is_none(), "nothing is worked out before one asks");
    p.asks_for_the_way_back();
    // It has to go around the slot, 13 mm away.
    let (_, aside) = p.sees_current_of("/CLK");
    assert!((6.0..20.0).contains(&aside), "{aside} mm");
    // A click on the other track shows that one.
    p.clicks(40.0, 15.0);
    let (near, aside) = p.sees_current_of("/SPI_SCK");
    assert!(near > 0.7 && aside < 2.0, "{near} and {aside} mm");
    // It stays when nothing is selected any more, and the choice of the program does not come back.
    p.presses(Key::Escape);
    p.wait(0.5);
    p.sees_current_of("/SPI_SCK");
    assert_eq!(p.app.beside(), [Command::Returns]);
}

#[test]
fn a_slow_current_goes_elsewhere() {
    let mut p = clocks();
    p.clicks(40.0, 15.0);
    p.asks_for_the_way_back();
    let fast = p.sees_current_of("/SPI_SCK");
    p.wait(0.1);
    p.clicks_button("slow current");
    p.wait(0.1);
    let slow = p.sees_current_of("/SPI_SCK");
    assert!(slow.0 < fast.0 / 2.0, "{} near the track, and {} if it is slow", fast.0, slow.0);
}

#[test]
fn a_changed_board_is_worked_out_again() {
    let mut p = clocks();
    p.asks_for_the_way_back();
    p.sees_current_of("/CLK");
    p.clicks(40.0, 45.0);
    p.presses(Key::Delete);
    // No track is left of it, and this is said.
    p.waits_until("a reason", |p| matches!(p.app.way_back(), Some(Err(_))));
    p.command('z');
    p.sees_current_of("/CLK");
}

#[test]
fn the_window_may_have_any_size() {
    let mut p = clocks();
    p.asks_for_the_way_back();
    p.sees_current_of("/CLK");
    let mut wrong = Vec::new();
    squeeze(&mut p, "the way back", &mut wrong);
    assert!(wrong.is_empty(), "{wrong:#?}");
}
