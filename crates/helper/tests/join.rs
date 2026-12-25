//! Two chips that are joined over a whole interface.

use ecad_helper::join::{Bus, Link, Slip, connect, links, slips};
use ecad_schematic::{Design, Nets, Page};
use std::path::Path;

const F: &str = "(effects (font (size 1.27 1.27)))";

/// A chip with these pins on its right side, or on its left.
fn symbol(name: &str, right: bool, pins: &[(&str, &str)]) -> String {
    let pins: String = pins
        .iter()
        .enumerate()
        .map(|(i, (kind, name))| {
            let (x, angle) = if right { (12.7, 180) } else { (-12.7, 0) };
            let y = -2.54 * i as f64;
            let n = i + 1;
            format!(
                r#"(pin {kind} line (at {x} {y} {angle}) (length 2.54) (name "{name}" {F}) (number "{n}" {F}))"#
            )
        })
        .collect();
    format!(
        r#"(symbol "T:{name}" (in_bom yes) (on_board yes) (property "Reference" "U" (at 0 5 0) {F}) (property "Value" "{name}" (at 0 7 0) {F}) (symbol "{name}_1_1" (rectangle (start -10.16 2.54) (end 10.16 -30)) {pins}))"#
    )
}

fn design(a: &[(&str, &str)], b: &[(&str, &str)], extra: &str) -> Design {
    let place = |name: &str, r: &str, x: f64| {
        format!(
            r#"(symbol (lib_id "T:{name}") (at {x} 63.5 0) (unit 1) (in_bom yes) (on_board yes) (dnp no) (uuid "30000000-0000-0000-0000-00000000000{}")
  (property "Reference" "{r}" (at {x} 50 0) {F}) (property "Value" "{name}" (at {x} 52 0) {F})
  (instances (project "" (path "/10000000-0000-0000-0000-000000000000" (reference "{r}") (unit 1)))))"#,
            &r[1..]
        )
    };
    let text = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "10000000-0000-0000-0000-000000000000") (paper "A3")
 (lib_symbols {} {}) {} {} {extra})"#,
        symbol("AAA", true, a),
        symbol("BBB", false, b),
        place("AAA", "U1", 76.2),
        place("BBB", "U2", 139.7),
    );
    Design::new(Path::new("t.kicad_sch"), Page::parse(text).unwrap())
}

fn best(d: &Design, bus: Bus) -> Option<Link> {
    links(d, &Nets::new(d), 0, 1).into_iter().find(|l| l.bus == bus)
}

fn joined(d: &Design, a: &str, b: &str) -> bool {
    Nets::new(d).all.iter().any(|n| {
        let has = |p: &str| n.nodes.iter().any(|n| format!("{}.{}", n.reference, n.pin) == p);
        has(a) && has(b)
    })
}

#[test]
fn a_serial_line_crosses_and_that_of_a_driver_does_not() {
    let own = [("output", "TXD"), ("input", "RXD"), ("bidirectional", "X")];
    let mut d = design(&own, &[("output", "TX"), ("input", "RX"), ("passive", "Y")], "");
    let link = best(&d, Bus::Uart).unwrap();
    connect(&mut d, &link).unwrap();
    assert!(joined(&d, "U1.1", "U2.2") && joined(&d, "U1.2", "U2.1"));
    assert!(!joined(&d, "U1.1", "U2.1"));
    assert!(best(&d, Bus::Uart).unwrap().is_there());
    assert_eq!(d.undo().map(|u| u.1).as_deref(), Some("Connect UART"));

    // A driver calls the pin that takes what the controller sends TXD.
    let driver = [("input", "TXD"), ("output", "RXD"), ("bidirectional", "LIN")];
    let mut d = design(&own, &driver, "");
    let link = best(&d, Bus::Uart).unwrap();
    connect(&mut d, &link).unwrap();
    assert!(joined(&d, "U1.1", "U2.1") && joined(&d, "U1.2", "U2.2"));
}

#[test]
fn data_goes_from_the_controller_to_the_input() {
    let own = [
        ("output", "SCK"),
        ("output", "MOSI"),
        ("input", "MISO"),
        ("bidirectional", "PA1"),
        ("bidirectional", "PA2"),
        ("bidirectional", "PA3"),
        ("bidirectional", "PA4"),
    ];
    let flash = [("input", "~{CS}"), ("input", "CLK"), ("input", "DI"), ("output", "DO")];
    let mut d = design(&own, &flash, "");
    let link = best(&d, Bus::Spi).unwrap();
    connect(&mut d, &link).unwrap();
    assert!(joined(&d, "U1.1", "U2.2"), "{link:?}");
    assert!(joined(&d, "U1.2", "U2.3") && joined(&d, "U1.3", "U2.4"));
    // Some free pin selects the flash.
    assert!((4..8).any(|n| joined(&d, &format!("U1.{n}"), "U2.1")));
    assert!(!link.notes.is_empty());
}

#[test]
fn what_is_in_use_stays_alone() {
    // SDA of the first chip is on ground.
    let ground = r#"(label "GND" (at 88.9 63.5 0) (effects (font (size 1.27 1.27))))"#;
    let own = [("bidirectional", "SDA"), ("output", "SCL"), ("bidirectional", "X")];
    let sensor = [("bidirectional", "SDA"), ("input", "SCL"), ("passive", "Y")];
    assert!(best(&design(&own, &sensor, ""), Bus::I2c).is_some());
    assert_eq!(best(&design(&own, &sensor, ground), Bus::I2c), None);
}

fn found(d: &Design) -> Vec<Slip> {
    let mut all: Vec<Slip> = slips(d, &Nets::new(d)).iter().map(|f| f.kind).collect();
    all.dedup();
    all
}

/// Straight wires from the first pins of one chip to those of the other.
fn straight(pins: usize) -> String {
    (0..pins)
        .map(|i| {
            let y = 63.5 + 2.54 * i as f64;
            format!(
                r#"(wire (pts (xy 88.9 {y}) (xy 127 {y})) (stroke (width 0) (type default)) (uuid "40000000-0000-0000-0000-00000000000{i}"))"#
            )
        })
        .collect()
}

#[test]
fn sees_swapped_lines() {
    let own = [("output", "TXD"), ("input", "RXD"), ("bidirectional", "X")];
    assert_eq!(found(&design(&own, &own, &straight(2))), [Slip::Swapped]);
    let other = [("input", "RXD"), ("output", "TXD"), ("bidirectional", "X")];
    assert_eq!(found(&design(&own, &other, &straight(2))), []);
}

#[test]
fn sees_a_bus_without_pull_ups() {
    let own = [("bidirectional", "SDA"), ("output", "SCL"), ("bidirectional", "X")];
    assert_eq!(found(&design(&own, &own, &straight(2))), [Slip::NoPullUp]);
    assert_eq!(found(&design(&own, &own, "")), []);
}
