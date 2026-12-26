//! Ready power modules at work. What is isolated has nets without any name of a ground.

mod common;
#[path = "common/table.rs"]
mod table;

use common::{Pads, part, two};
use table::{Table, capacitor, close, plug, resistor};

fn module(value: &str, about: &str, pads: Pads) -> String {
    let field = format!(r#"(property "Description" "{about}" (at 0 0) (layer "F.Fab")) (pad "#);
    part("Converter_DCDC:Module", "PS1", value, pads).replacen("(pad ", &field, 1)
}

/// From 5 V to 5 V, and all that hangs on it.
fn small(ohms: &str) -> Table {
    let pads = [
        ("1", "+5V", "+Vin", "power_in"),
        ("2", "GND", "-Vin", "power_in"),
        ("4", "Net-(PS1--Vout)", "-Vout", "power_out"),
        ("6", "/ISO", "+Vout", "power_out"),
    ];
    let about = "1W DC/DC converter unregulated, 4.5-5.5V input, 5V output voltage, 200mA output, 1.0kVDC isolation, SIP-7";
    let back = "Net-(PS1--Vout)";
    Table::new(&[
        plug("5V"),
        module("TMA-0505S", about, &pads),
        two("Resistor_SMD:R_0603", "R1", ohms, "/ISO", back),
        two("Capacitor_SMD:C_0603", "C1", "10uF", "/ISO", back),
    ])
}

/// Without regulation: 5 V at the 200 mA that it is made for, and a tenth more without a load.
#[test]
fn a_small_one_falls_with_its_load() {
    let mut t = small("25");
    t.run(0.05);
    close(t.volts("/ISO"), 5.0, 0.01);
    assert!(t.volts("Net-(PS1--Vout)").abs() < 0.01);
    let mut t = small("100k");
    t.run(0.05);
    close(t.volts("/ISO"), 5.5, 0.01);
}

/// Two amplifiers' supplies from 24 V, in the middle of a wide input.
#[test]
fn one_with_two_sides_makes_both() {
    let pads = [
        ("1", "GND", "-Vin", "power_in"),
        ("2", "+24V", "+Vin", "power_in"),
        ("3", "unconnected-(PS1-Remote-Pad3)", "Remote", "input"),
        ("6", "/HIGH", "+Vout", "power_out"),
        ("7", "/MIDDLE", "Com", "power_out"),
        ("8", "/LOW", "-Vout", "power_out"),
    ];
    let about = "3W DC/DC converter regulated, 9-36V input, ±12V fixed output voltage, 125mA each output, 1.6kVDC isolation, SIP-8";
    let mut t = Table::new(&[
        plug("24V"),
        module("TMR3-2422", about, &pads),
        two("Resistor_SMD:R_0603", "R1", "120", "/HIGH", "/MIDDLE"),
        two("Resistor_SMD:R_0603", "R2", "240", "/LOW", "/MIDDLE"),
    ]);
    t.run(0.1);
    let at = |name: &str| t.volts(name) - t.volts("/MIDDLE");
    close(at("/HIGH"), 12.0, 0.01);
    close(at("/LOW"), -12.0, 0.01);
}

/// The upper side at ground makes a voltage below it.
#[test]
fn one_can_be_turned_around() {
    let pads = [
        ("1", "+12V", "+Vin", "power_in"),
        ("2", "GND", "-Vin", "power_in"),
        ("4", "/BELOW", "-Vout", "power_out"),
        ("6", "GND", "+Vout", "power_out"),
    ];
    let about = "6W DC/DC converter regulated, 9-18V input, 5V fixed output voltage, 1200mA output";
    let mut t = Table::new(&[
        plug("12V"),
        module("TRN6-1211", about, &pads),
        resistor("R1", "10", "/BELOW", "GND"),
    ]);
    t.run(0.1);
    close(t.volts("/BELOW"), -5.0, 0.01);
}

/// From the mains, with a fuse in front. Nothing says more than the names of its pins.
#[test]
fn one_from_the_mains_needs_nothing_told() {
    let pads = [
        ("1", "/LIVE", "AC/L", "power_in"),
        ("2", "/N", "AC/N", "power_in"),
        ("3", "GND", "-Vout", "power_out"),
        ("4", "+5V", "+Vout", "power_out"),
    ];
    let mut t = Table::new(&[
        two("TerminalBlock:TerminalBlock_1x02", "J1", "MAINS", "/L", "/N"),
        two("Fuse:Fuse_5x20", "F1", "500mA", "/L", "/LIVE"),
        part("Converter_ACDC:Hi-Link_HLK-PM01", "PS1", "HLK-PM01", &pads),
        resistor("R1", "10", "+5V", "GND"),
        capacitor("C1", "100uF", "+5V"),
    ]);
    t.run(0.2);
    close(t.volts("/L"), 230.0, 0.01);
    close(t.volts("+5V"), 5.0, 0.01);
    assert!(t.volts("/N").abs() < 0.1);
}

/// The gap between both sides has to stay free of copper.
#[test]
fn a_module_has_two_sides() {
    let pads = [
        ("1", "/L", "AC/L", "power_in"),
        ("2", "/N", "AC/N", "power_in"),
        ("3", "GND", "-Vout", "power_out"),
        ("4", "+5V", "+Vout", "power_out"),
    ];
    let board = common::board(&[
        two("TerminalBlock:TerminalBlock_1x02", "J1", "MAINS", "/L", "/N"),
        part("Converter_ACDC:Hi-Link_HLK-PM01", "PS1", "HLK-PM01", &pads),
        resistor("R1", "10", "+5V", "GND"),
    ]);
    let roles = ecad_roles::Roles::of(&board);
    let rules = ecad_rules::Rules::load(&board, &ecad_rules::NoShapes);
    let intent = ecad_intent::Intent::of(&board, &roles, &rules);
    let sides = ecad_bench::sides(&board, &roles, &intent, 1).unwrap();
    let pads: Vec<Vec<u32>> =
        sides.pads.iter().map(|s| s.iter().map(|r| r.pad).collect()).collect();
    assert_eq!((pads, sides.mains), (vec![vec![0, 1], vec![2, 3]], Some(0)));
    assert_eq!(ecad_bench::sides(&board, &roles, &intent, 2), None);
}
