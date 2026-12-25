//! Small pieces of boards whose resistance can be written down.

use ecad_board::{Board, Layer, NetId};
use ecad_copper::{Net, Picture};
use ecad_geom::{MM, Nm, Pt, pt};
use ecad_roles::PadRef;

/// Copper at 20 °C, in ohm millimetres, and its usual thickness.
const RESISTIVITY: f64 = 1.724e-5;
const THICK: f64 = 0.035;

/// `J1` at 0, 0 and `J2` at 50, 0, both on the front with a pad of 1 mm.
fn board(copper: &str) -> Board {
    let part = |name: &str, x: f64| {
        format!(
            r#"(footprint "Pad" (layer "F.Cu") (at {x} 0) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "+5V")))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) {}{}{copper})"#,
        part("J1", 0.0),
        part("J2", 50.0)
    );
    Board::parse(text).unwrap()
}

fn track(a: (f64, f64), b: (f64, f64), width: f64, layer: &str) -> String {
    format!(
        r#"(segment (start {} {}) (end {} {}) (width {width}) (layer "{layer}") (net "+5V"))"#,
        a.0, a.1, b.0, b.1
    )
}

fn via(x: f64, y: f64) -> String {
    format!(r#"(via (at {x} {y}) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "+5V"))"#)
}

fn area(corners: &[(f64, f64)], layer: &str) -> String {
    let points: String = corners.iter().map(|p| format!("(xy {} {})", p.0, p.1)).collect();
    format!(
        r#"(zone (net "+5V") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
        (fill yes (thermal_gap 0.2) (thermal_bridge_width 0.3))
        (polygon (pts {points})) (filled_polygon (layer "{layer}") (pts {points})))"#
    )
}

const PADS: [PadRef; 2] = [PadRef { part: 0, pad: 0 }, PadRef { part: 1, pad: 0 }];

fn net(board: &Board) -> Net {
    let number = board.nets.iter().position(|n| n == "+5V").unwrap();
    Picture::new(board).net(NetId(number as u32), 20.0).unwrap()
}

/// From one pad to the other.
fn ohms(copper: &str) -> f64 {
    let net = net(&board(copper));
    let flow = net.flow(&[(PADS[1], 1.0)], PADS[0], None);
    assert!(flow.apart.is_empty());
    let volts = -flow.volts[net.pads[&PADS[1]] as usize];
    assert!((net.watts(&[(PADS[1], 1.0)], &flow) - volts).abs() < 1e-12);
    volts
}

fn near(a: f64, b: f64, part: f64) {
    assert!((a - b).abs() <= part * b.abs(), "{a} is not near {b}");
}

fn bar(length: f64, width: f64) -> f64 {
    RESISTIVITY * length / (width * THICK)
}

fn mm(x: f64, y: f64) -> Pt {
    pt((x * f64::from(MM)) as Nm, (y * f64::from(MM)) as Nm)
}

#[test]
fn a_track() {
    // The pads hide half a millimetre at each end.
    for width in [0.12, 0.25, 0.8] {
        near(ohms(&track((0.0, 0.0), (50.0, 0.0), width, "F.Cu")), bar(49.0, width), 0.02);
    }
    // At an angle, and with its two halves on top of each other for a while.
    let way = [
        track((0.0, 0.0), (25.0, 20.0), 0.2, "F.Cu"),
        track((25.0, 20.0), (50.0, 0.0), 0.2, "F.Cu"),
    ];
    let length = 2.0 * (25_f64.hypot(20.0) - 0.5 * 25_f64.hypot(20.0) / 25.0);
    near(ohms(&way.concat()), bar(length, 0.2), 0.02);
    let twice = track((10.0, 0.0), (40.0, 0.0), 0.25, "F.Cu");
    near(ohms(&(track((0.0, 0.0), (50.0, 0.0), 0.25, "F.Cu") + &twice)), bar(49.0, 0.25), 0.02);
}

#[test]
fn vias_between_layers() {
    let one = |y: f64| {
        [
            track((0.0, 0.0), (10.0, y), 1.0, "F.Cu"),
            via(10.0, y),
            track((10.0, y), (40.0, y), 1.0, "B.Cu"),
            via(40.0, y),
            track((40.0, y), (50.0, 0.0), 1.0, "F.Cu"),
        ]
        .concat()
    };
    // The wall of a hole, 1.6 mm deep, and the way from there into a wide track.
    let wall = RESISTIVITY * 1.565 / (std::f64::consts::PI * 0.28 * 0.02);
    let tracks = bar(9.35 + 29.7 + 9.35, 1.0);
    let into = 4.0 * RESISTIVITY / THICK * 0.38;
    near(ohms(&one(0.0)), tracks + 2.0 * wall + into, 0.03);
}

#[test]
fn an_area_and_what_flows_in_it() {
    let copper = [
        track((0.0, 0.0), (6.0, 0.0), 1.0, "F.Cu"),
        area(&[(5.0, -10.0), (45.0, -10.0), (45.0, 10.0), (5.0, 10.0)], "F.Cu"),
        track((44.0, 0.0), (50.0, 0.0), 1.0, "F.Cu"),
    ]
    .concat();
    let board = board(&copper);
    let net = net(&board);
    let flow = net.flow(&[(PADS[1], 2.0)], PADS[0], None);
    let sheet = &net.sheets[0];
    let currents = sheet.currents(&flow);
    // All of it crosses each line through the area and through the tracks.
    for (x, high) in [(2.5, 0.5), (15.0, 10.0), (25.0, 10.0), (40.0, 10.0), (47.0, 0.5)] {
        near(sheet.across(mm(x, high), mm(x, -high), &currents), 2.0, 0.03);
        near(sheet.across(mm(x, -high), mm(x, high), &currents), -2.0, 0.03);
    }
    // In the middle it has spread out evenly.
    let middle = currents[sheet.mesh.at(mm(25.0, 0.0)).unwrap() as usize];
    near(middle[0], 0.1, 0.05);
    assert!(middle[1].abs() < 0.002);
    assert!(net.at(mm(25.0, 5.0), Layer::F_CU, &flow).is_some());
    assert!(net.at(mm(25.0, 15.0), Layer::F_CU, &flow).is_none());
}

#[test]
fn pads_without_a_way_are_named() {
    let net = net(&board(&track((0.0, 0.0), (20.0, 0.0), 0.25, "F.Cu")));
    let flow = net.flow(&[(PADS[1], 1.0)], PADS[0], None);
    assert_eq!(flow.apart, [PADS[1]]);
    assert!(flow.volts.iter().all(|v| v.abs() < 1e-12));
}

#[test]
fn warmth_is_where_the_current_is() {
    // One millimetre wide on the front, then through two vias and back on the other side.
    let copper = track((0.0, 0.0), (20.0, 0.0), 1.0, "F.Cu")
        + &via(20.0, 0.0)
        + &track((20.0, 0.0), (20.0, 10.0), 0.5, "B.Cu")
        + &via(20.0, 10.0)
        + &track((20.0, 10.0), (50.0, 10.0), 1.0, "F.Cu")
        + &track((50.0, 10.0), (50.0, 0.0), 1.0, "F.Cu");
    let net = net(&board(&copper));
    let takes = [(PADS[1], 2.0)];
    let flow = net.flow(&takes, PADS[0], None);
    let warms = net.warms(&flow);
    let all: f64 = warms.iter().map(|w| w.2).sum();
    assert!((all / net.watts(&takes, &flow) - 1.0).abs() < 0.03, "{all}");
    let back: f64 = warms.iter().filter(|w| w.0 == Layer::B_CU).map(|w| w.2).sum();
    // 10 mm of 0.5 mm, and half of two vias.
    let track = RESISTIVITY * 10.0 / 0.5 / THICK;
    let via = RESISTIVITY * 1.565 / (std::f64::consts::PI * 0.28 * 0.02);
    assert!((back / 4.0 / (track + via) - 1.0).abs() < 0.04, "{back} {track} {via}");
}
