//! What fast signals do on the board: clocks that ring, and how loud they are for a radio.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::{Button, Event, Key, Mods};
use ecad_board::Board;

/// Two chips with a clock of 60 mm between them, 0.2 mm over its ground.
fn board() -> String {
    let whole = "(xy 1 1) (xy 119 1) (xy 119 59) (xy 1 59)";
    let chip = |name: &str, x: f64| {
        format!(
            r#"(footprint "Package_DFN:QFN-56" (layer "F.Cu") (at {x} 20) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "CHIP" (at 0 0) (layer "F.Fab"))
            (pad "1" smd rect (at 0 0) (size 0.3 0.2) (layers "F.Cu") (net "/SPI_SCK") (pinfunction "SCK") (pintype "bidirectional"))
            (pad "2" smd rect (at 0 3) (size 0.3 0.2) (layers "F.Cu") (net "GND") (pinfunction "GND") (pintype "passive")))"#
        )
    };
    format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (setup (stackup
            (layer "F.Cu" (type "copper") (thickness 0.035))
            (layer "dielectric 1" (type "prepreg") (thickness 0.2) (epsilon_r 4.3) (loss_tangent 0.02))
            (layer "In1.Cu" (type "copper") (thickness 0.0175))
            (layer "dielectric 2" (type "core") (thickness 1.1) (epsilon_r 4.4) (loss_tangent 0.02))
            (layer "In2.Cu" (type "copper") (thickness 0.0175))
            (layer "dielectric 3" (type "prepreg") (thickness 0.2) (epsilon_r 4.3) (loss_tangent 0.02))
            (layer "B.Cu" (type "copper") (thickness 0.035))))
        (gr_rect (start 0 0) (end 120 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {}{}
        (segment (start 10 20) (end 70 20) (width 0.36) (layer "F.Cu") (net "/SPI_SCK"))
        (zone (net "GND") (layer "In1.Cu") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
            (fill yes) (polygon (pts {whole})) (filled_polygon (layer "In1.Cu") (pts {whole}))))"#,
        chip("U1", 10.0),
        chip("U2", 70.0),
    )
}

fn clock() -> Person {
    Person::at(Document::new("a.kicad_pcb".into(), Board::parse(board()).unwrap()))
}

impl Person {
    fn asks_for_signals(&mut self) {
        self.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
        self.presses(Key::F(7));
        self.does(Event::Mods(Mods::default()));
    }

    /// How many decibels the clock is over the limit.
    fn hears(&mut self) -> f64 {
        self.waits_until("heard", |p| p.app.noise_found().is_some());
        let all = self.app.noise_found().unwrap().unwrap();
        all.iter().find(|s| s.0 == "/SPI_SCK").expect("the clock is heard").1
    }
}

#[test]
fn a_clock_that_rings_gets_its_resistor() {
    // Near its ground it is calm. A thin and long track far above it has more than 100 ohms.
    let mut p = clock();
    p.asks_for_signals();
    p.waits_until("edges", |p| p.app.edges_found().is_some());
    assert_eq!(p.app.edges_found().unwrap(), [("/SPI_SCK", false, None)]);

    let far = board().replace(r#"(layer "In1.Cu") (hatch"#, r#"(layer "B.Cu") (hatch"#);
    let far =
        far.replace(r#"(filled_polygon (layer "In1.Cu")"#, r#"(filled_polygon (layer "B.Cu")"#);
    let far = far.replace("(width 0.36)", "(width 0.15)").replace(" 70 20)", " 112 20)");
    let far = far.replace("/SPI_SCK", "/CLK").replace("\"SCK\"", "\"CLK\"");
    let mut p = Person::at(Document::new("a.kicad_pcb".into(), Board::parse(far).unwrap()));
    assert!(p.app.edges_found().is_none(), "nothing is worked out before one asks");
    p.asks_for_signals();
    p.waits_until("edges", |p| p.app.edges_found().is_some());
    let all = p.app.edges_found().unwrap();
    let [(net, rings, Some(ohms))] = all[..] else { panic!("{all:?}") };
    assert!(net == "/CLK" && rings && (10.0..100.0).contains(&ohms), "{all:?}");
}

#[test]
fn a_typed_speed_is_taken() {
    let mut p = clock();
    p.asks_for_signals();
    let usual = p.hears();
    p.wait(0.1);
    let [x, y] = p.app.place_of_speed("/SPI_SCK").expect("the loudest one is open");
    p.does(Event::Pointer([x, y]));
    p.does(Event::Press(Button::Left));
    p.does(Event::Release(Button::Left));
    p.command('a');
    p.types("1");
    p.presses(Key::Enter);
    p.wait(0.1);
    let slow = p.hears();
    assert!(slow < usual - 10.0, "{usual} dB, and {slow} dB at 1 MHz");
}

#[test]
fn a_changed_board_is_said_to_be_old() {
    let mut p = clock();
    p.asks_for_signals();
    let before = p.hears();
    assert!(!p.app.is_noise_old());
    p.clicks(40.0, 20.0);
    p.presses(Key::Delete);
    p.wait(0.5);
    assert!(p.app.is_noise_old());
    // What was found stays until one asks again.
    assert_eq!(p.hears(), before);
}

#[test]
fn only_one_panel_is_open_at_a_time() {
    let mut p = clock();
    use Command::{Analyzer, Check, Live, Returns, Signals, Simulate, Wanted};
    let all = [Signals, Returns, Check, Wanted, Simulate, Live, Analyzer];
    for before in all {
        for next in all.into_iter().filter(|&c| c != before) {
            p.app.run(before);
            p.app.run(next);
            assert_eq!(p.app.beside(), [next], "after {before:?}");
            p.app.run(next);
            assert_eq!(p.app.beside(), []);
        }
    }
}

/// The keys of what a finished board does say what is missing when there is no board yet.
#[test]
fn a_schematic_says_what_has_to_come_first() {
    let (mut p, dir) = Person::with_schematic("noise-early");
    p.wait(1.0);
    p.app.notice = None;
    p.asks_for_signals();
    let words = p.app.notice.as_ref().map(|n| n.text.clone());
    assert_eq!(words.as_deref(), Some("Place the parts first"));
    assert!(p.doc().is_schematic() && p.app.beside().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}
