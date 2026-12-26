//! An antenna to buy on a small board, with its line and places for parts.

#![allow(dead_code)]

#[path = "../../antenna/tests/boards/mod.rs"]
mod boards;

use boards::Kind;
use ecad_advice::Advisor;
use ecad_antenna::{Found, find};
use ecad_board::Board;
use ecad_roles::PadRef;
use ecad_rules::{NoShapes, Rules};
use ecad_vna::{Fault, Load, Part, Radio, radio, way};
use ecad_wave::dense::Square;
use ecad_wave::touchstone::reflection;
use ecad_wave::{Complex, Touchstone};

const BAND: [f64; 2] = [2400e6, 2483.5e6];

/// A capacitor from the line to ground.
const TO_GROUND: &str = r#"(footprint "Capacitor_SMD:C_0402_1005Metric" (layer "F.Cu") (at 25.5 8)
    (property "Reference" "C2" (at 0 0) (layer "F.SilkS")) (property "Value" "1p" (at 0 0) (layer "F.Fab"))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.6) (layers "F.Cu") (net "/ANT") (pintype "passive"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.6) (layers "F.Cu") (net "GND") (pintype "passive")))"#;

fn open(more: &str) -> (Board, Advisor) {
    let board = Board::parse(boards::board([40.0, 40.0], Kind::Bought, more)).unwrap();
    let rules = Rules::load(&board, &NoShapes);
    let advisor = Advisor::new(&board, &rules);
    (board, advisor)
}

fn seen(more: &str, ohms: Complex) -> (Board, Radio) {
    let (board, advisor) = open(more);
    let found = find(&advisor, &board);
    let [Found::Part { net, part }] = found[..] else { panic!("{found:?}") };
    let load = Load::part(&board, net, part).unwrap();
    let back = Square { size: 1, values: vec![reflection(ohms, 50.0)] };
    let antenna = Touchstone { hertz: vec![1e9, 4e9], values: vec![back.clone(), back], ohms: vec![50.0] };
    let radio = radio(&advisor, &board, &load, &antenna, BAND).unwrap();
    (board, radio)
}

#[test]
fn a_good_antenna_on_a_good_line() {
    let (board, on) = seen("", Complex::from(50.0));
    let chip = on.chip.unwrap();
    assert_eq!(board.footprints[chip.part as usize].reference(), "U1");
    // Of 11 mm of line, some hundredths are lost, and what is left is as good as it gets.
    assert!(on.now.least > 0.93 && on.now.least < 0.999, "{:?}", on.now);
    assert!(on.fitted.is_empty() && on.best.parts.iter().all(|p| *p == Part::None), "{:?}", on.best);
}

#[test]
fn parts_beside_an_antenna_of_low_resistance() {
    let (_, on) = seen("", Complex::from(12.5));
    assert!((on.now.least - 0.62).abs() < 0.04, "{:?}", on.now);
    assert!(on.best.least > 0.88 && on.best.least_real > 0.85, "{:?}", on.best);
}

#[test]
fn a_place_that_is_there_gets_a_value() {
    // Half of the current goes through 1 pF, which is about 65 ohms.
    let (board, on) = seen(TO_GROUND, Complex::new(40.0, 0.0));
    assert_eq!(on.fitted.len(), 1);
    assert_eq!(board.footprints[on.fitted[0] as usize].reference(), "C2");
    assert_eq!(on.now.parts, [Part::Capacitor(1e-12)]);
    // Left out, more gets through.
    assert!(on.now.least < on.best.least && on.best.parts == [Part::None], "{:?} {:?}", on.now, on.best);
}

#[test]
fn from_pad_to_pad() {
    let (board, advisor) = open("");
    let pad = |name: &str, pad: u32| {
        let part = board.footprints.iter().position(|f| f.reference() == name).unwrap() as u32;
        PadRef { part, pad }
    };
    let hertz = [1e9, 2.4e9];
    let on = way(&advisor, &board, pad("U1", 0), Some(pad("AE1", 0)), &hertz).unwrap();
    assert_eq!(on.seen.ports(), 2);
    for s in &on.seen.values {
        // What goes in comes out or comes back, but for a little loss, and both ways are the same.
        let all = s.at(0, 0).magnitude().powi(2) + s.at(1, 0).magnitude().powi(2);
        assert!(all > 0.95 && all < 1.0, "{all}");
        assert!((s.at(1, 0) - s.at(0, 1)).magnitude() < 1e-9);
    }
    let apart = way(&advisor, &board, pad("U1", 0), Some(pad("U1", 2)), &hertz);
    assert!(matches!(apart, Err(Fault::Apart)));
}
