//! A regulator that feeds two chips, over tracks of all kinds.

use ecad_advice::Advisor;
use ecad_board::{Board, Layer};
use ecad_guide::{Change, Tip};
use ecad_rules::{NoShapes, Rules};
use ecad_signal::current::Bar;

/// The regulator is at 10 mm and gives 3 A of `volts`, the chips are at 80 mm.
fn board(volts: &str, copper: &str) -> Board {
    let part = |library: &str, name: &str, value: &str, about: &str, x: f64, y: f64, pads: &str| {
        format!(
            r#"(footprint "{library}" (layer "F.Cu") (at {x} {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "{value}" (at 0 0) (layer "F.Fab")) (property "Description" "{about}" (at 0 0) (layer "F.Fab")) {pads})"#
        )
    };
    let pad = |number: u32, x: f64, y: f64, net: &str, function: &str, kind: &str| {
        format!(
            r#"(pad "{number}" smd rect (at {x} {y}) (size 1.5 0.6) (layers "F.Cu") (net "{net}") (pinfunction "{function}") (pintype "{kind}"))"#
        )
    };
    let regulator = [
        pad(1, -3.0, 0.0, "+12V", "VIN", "power_in"),
        pad(2, 0.0, 3.0, "GND", "GND", "power_in"),
        pad(3, 3.0, 0.0, volts, "VOUT", "power_out"),
    ];
    let inlet = [pad(1, 0.0, 0.0, "+12V", "", "passive"), pad(2, 0.0, 3.0, "GND", "", "passive")];
    let chip =
        [pad(1, 0.0, 0.0, volts, "VDD", "power_in"), pad(2, 0.0, 3.0, "GND", "GND", "power_in")];
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 100 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {}{}{}{}{})"#,
        part("Connector:Barrel_Jack", "J1", "12V", "", 3.0, 40.0, &inlet.concat()),
        part(
            "Package_TO_SOT_SMD:TO-263",
            "U1",
            "LM1085",
            "3A Low Dropout Voltage Regulator",
            10.0,
            20.0,
            &regulator.concat()
        ),
        part("Package_SO:SOIC-8", "U2", "CHIP", "", 80.0, 20.0, &chip.concat()),
        part("Package_SO:SOIC-8", "U3", "CHIP", "", 80.0, 30.0, &chip.concat()),
        copper.replace("SUPPLY", volts),
    );
    Board::parse(text).unwrap()
}

fn track(width: f64, points: &[(f64, f64)]) -> String {
    let one = |p: &[(f64, f64)]| {
        let ((a, b), (c, d)) = (p[0], p[1]);
        format!(
            r#"(segment (start {a} {b}) (end {c} {d}) (width {width}) (layer "F.Cu") (net "SUPPLY"))"#
        )
    };
    points.windows(2).map(one).collect()
}

fn tips(board: &Board) -> Vec<Tip> {
    Advisor::new(board, &Rules::load(board, &NoShapes)).tracks(board)
}

fn fixed(board: &Board, tip: &Tip) -> Board {
    let mut board = board.clone();
    let fix = tip.fix.clone().expect("a fix");
    let Change::Board(change) = fix.change else { panic!("not of a board") };
    board.edit(&fix.label, |e| change(e)).unwrap();
    board
}

/// From the regulator to the first chip, and from there to the second.
fn chain(first: f64, second: f64) -> String {
    track(first, &[(13.0, 20.0), (80.0, 20.0)]) + &track(second, &[(80.0, 20.0), (80.0, 30.0)])
}

#[test]
fn a_thin_supply_gets_as_wide_as_it_has_to_be() {
    let board = board("+5V", &chain(0.5, 0.3));
    let tips = tips(&board);
    assert_eq!(tips.len(), 1, "{tips:#?}");
    let tip = &tips[0];
    assert_eq!((tip.key, &*tip.title), ("thin-supply", "+5V is too thin for 3 A"));
    let bar = Bar { width: 0.5, thickness: 0.035, is_inner: false };
    let warmer =
        format!("0.5 mm wide then gets about {:.0} °C warmer", bar.neck_warming(3.0, 67.0));
    assert!(tip.says.contains(&warmer), "{}, not {warmer}", tip.says);
    // The second chip takes an unknown part of it, so nothing is said about the way to there.
    assert_eq!(tip.nodes.len(), 1);
    assert_eq!(tip.fix.as_ref().unwrap().label, "Make it 1.9 mm wide");
    let better = fixed(&board, tip);
    assert_eq!(better.tracks.iter().map(|t| t.width).collect::<Vec<_>>(), [1_900_000, 300_000]);
    assert!(self::tips(&better).is_empty());
}

#[test]
fn what_is_wide_or_short_or_shared_is_fine() {
    for copper in [
        chain(2.0, 0.3),
        // Wide with a short neck at the pad.
        track(0.5, &[(13.0, 20.0), (15.0, 20.0)]) + &track(2.0, &[(15.0, 20.0), (80.0, 20.0)]),
        // One track for each chip.
        track(0.8, &[(13.0, 20.0), (80.0, 20.0)]) + &track(0.8, &[(13.0, 20.0), (80.0, 30.0)]),
        // Two ways to both of them.
        track(1.0, &[(13.0, 20.0), (80.0, 20.0), (80.0, 30.0), (13.0, 30.0), (13.0, 20.0)]),
        // Not joined to anything yet.
        track(0.2, &[(13.0, 20.0), (60.0, 20.0)]),
    ] {
        let tips = tips(&board("+5V", &copper));
        assert!(tips.is_empty(), "{copper}: {tips:#?}");
    }
}

#[test]
fn keeps_clear_of_what_is_beside_the_ends() {
    // A pad of another net next to where the track starts.
    let beside = r#"(footprint "TestPoint:Pad" (layer "F.Cu") (at 14 21.2) (property "Reference" "TP1" (at 0 0) (layer "F.SilkS"))
        (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "/A")))"#;
    let board = board("+5V", &(chain(0.5, 0.3) + beside));
    let tips = tips(&board);
    assert_eq!(tips.len(), 1, "{tips:#?}");
    let better = fixed(&board, &tips[0]);
    let mut tracks: Vec<_> = better.tracks.iter().map(|t| (t.start.x, t.end.x, t.width)).collect();
    tracks.sort_unstable();
    let [(13_000_000, a, 500_000), (b, 80_000_000, 1_900_000), (80_000_000, _, 300_000)] =
        tracks[..]
    else {
        panic!("{tracks:?}")
    };
    assert!(a == b && (15_000_000..16_000_000).contains(&a), "{a}");
    assert!(better.tracks.iter().all(|t| t.net == better.tracks[0].net && t.layer == Layer::F_CU));
    assert!(self::tips(&better).is_empty());
}

#[test]
fn counts_what_is_lost_on_the_way() {
    // 0.9 V and 3 A over 67 mm: warm is no matter with 2 mm, but every tenth of a volt is.
    let board = board("+0V9", &chain(2.0, 1.0));
    let tips = tips(&board);
    assert_eq!(tips.len(), 1, "{tips:#?}");
    assert!(
        tips[0].says.contains("Of 0.9 V, 0.06 V are then lost on the way to U3"),
        "{}",
        tips[0].says
    );
    assert!(self::tips(&fixed(&board, &tips[0])).is_empty());
}

#[test]
fn the_capacitor_of_a_battery_guard_goes_to_the_battery() {
    let board = |back: &str| {
        let pad = |number: u32, x: f64, net: &str, more: &str| {
            format!(r#"(pad "{number}" smd rect (at {x} 0) (size 0.6 0.6) (layers "F.Cu") (net "{net}") {more})"#)
        };
        let part = |library: &str, name: &str, x: f64, pads: &str| {
            format!(
                r#"(footprint "{library}" (layer "F.Cu") (at {x} 10) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS")) {pads})"#
            )
        };
        let chip = pad(1, 0.0, "GUARD_VCC", r#"(pinfunction "VCC") (pintype "power_in")"#)
            + &pad(2, 1.0, "BAT_N", r#"(pinfunction "VSS") (pintype "power_in")"#)
            + &pad(3, 2.0, "GND", r#"(pinfunction "VM") (pintype "input")"#);
        let capacitor = pad(1, 0.0, "GUARD_VCC", "") + &pad(2, -1.0, back, "");
        let text = format!(
            r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
            (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
            (gr_rect (start 0 0) (end 30 20) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
            {}{})"#,
            part("Package_TO_SOT_SMD:SOT-23-6", "U1", 10.0, &chip),
            part("Capacitor_SMD:C_0402_1005Metric", "C1", 8.0, &capacitor),
        );
        Board::parse(text).unwrap()
    };
    let lacks = |back: &str| {
        let board = board(back);
        Advisor::new(&board, &Rules::load(&board, &NoShapes)).places(&board).iter().any(|t| t.key == "no-capacitor")
    };
    assert!(!lacks("BAT_N"));
    assert!(!lacks("GND"));
    assert!(lacks("PACK_SENSE"));
}
