//! A board that runs from a lithium cell, in a file without any names of pins: a charger, the
//! protection of the cell, a regulator, a processor, and a supply that the processor turns on.

mod common;

use common::{board, part};
use ecad_bench::{Bench, Settings, State, Work, pins};
use ecad_board::{Board, NetId};
use ecad_intent::Intent;
use ecad_roles::{Drawn, Roles};
use ecad_rules::{NoShapes, Rules};

/// Pads by their nets, without names.
fn bare(lib: &str, name: &str, value: &str, nets: &[&str]) -> String {
    let numbers: Vec<String> = (1..=nets.len()).map(|n| n.to_string()).collect();
    let pads: Vec<_> = numbers.iter().zip(nets).map(|(n, net)| (&**n, *net, "", "")).collect();
    part(lib, name, value, &pads).replace(r#" (pinfunction "") (pintype "")"#, "")
}

fn parts(prog: &str) -> Vec<String> {
    let r = |name: &str, value: &str, a: &str, b: &str| {
        bare("Resistor_SMD:R_0603_1608Metric", name, value, &[a, b])
    };
    vec![
        bare("Connector_JST:JST_PH_B2B", "J1", "18650 Li-ion", &["+BATT", "BAT-"]),
        bare("TerminalBlock:TerminalBlock_1x02", "J2", "5V", &["VBUS", "GND"]),
        bare(
            "Package_SO:SOIC-8-1EP_3.9x4.9mm",
            "U1",
            "TP4056-42-ESOP8",
            &["GND", "/PROG", "GND", "VBUS", "+BATT", "/STDBY", "/CHRG", "VBUS", "GND"],
        ),
        r("R1", prog, "/PROG", "GND"),
        bare(
            "Package_TO_SOT_SMD:SOT-23-6",
            "U2",
            "DW01A",
            &["/OD", "/CS", "/OC", "/TD", "/DW_VCC", "BAT-"],
        ),
        r("R2", "470", "+BATT", "/DW_VCC"),
        r("R3", "1k", "/CS", "GND"),
        bare(
            "Package_SO:TSSOP-8",
            "Q1",
            "FS8205A",
            &["/D", "BAT-", "BAT-", "/OD", "/OC", "GND", "GND", "/D"],
        ),
        bare(
            "Package_TO_SOT_SMD:SOT-23-5",
            "U3",
            "AP2112K-3.3",
            &["+BATT", "GND", "+BATT", "/NC", "+3V3"],
        ),
        part(
            "RF_Module:ESP32-C6-MINI-1",
            "U4",
            "ESP32-C6-MINI-1",
            &[
                ("3", "+3V3", "3V3", "power_in"),
                ("1", "GND", "GND", "power_in"),
                ("8", "/EN", "EN", "input"),
                ("5", "/~{ON}", "IO7", "bidirectional"),
            ],
        ),
        bare("Package_TO_SOT_SMD:SOT-23", "Q2", "AO3401A", &["/GATE", "+3V3", "/SENS_VCC"]),
        r("R4", "100k", "+3V3", "/GATE"),
        r("R5", "1k", "/GATE", "/~{ON}"),
        part(
            "Package_LGA:LGA-14",
            "U5",
            "LSM6DSV16X",
            &[("8", "/SENS_VCC", "VDD", "power_in"), ("6", "GND", "GND", "power_in")],
        ),
    ]
}

/// A bench with everything that it refers to.
fn with<T>(
    board: &Board,
    volts: Option<f64>,
    look: impl FnOnce(&Bench, &dyn Fn(&str) -> NetId) -> T,
) -> T {
    let roles = Roles::with_pins(board, &Drawn::default(), &pins(board, None));
    let intent = Intent::of(board, &roles, &Rules::load(board, &NoShapes));
    let net = |name: &str| NetId(board.nets.iter().position(|n| n == name).unwrap() as u32);
    let mut settings = Settings::default();
    settings.volts.extend(volts.map(|v| (net("+BATT"), v)));
    look(&Bench::new(board, &roles, &intent, &settings), &net)
}

fn at(state: &State, net: NetId) -> f64 {
    state.volts[net.0 as usize]
}

#[test]
fn runs_from_a_protected_cell() {
    with(&board(&parts("10k")), None, |bench, net| {
        // One cell, with the transistors of its protection between it and ground.
        let cells: Vec<_> = bench.inputs.iter().filter(|i| i.cells > 0).collect();
        assert_eq!(cells.len(), 1);
        assert_eq!((cells[0].net, cells[0].volts, cells[0].cells), (net("+BATT"), 3.7, 1));
        assert!(bench.inputs.iter().all(|i| i.part.is_some()), "{:?}", bench.inputs);
        let most = bench.run(Work::Most).unwrap();
        let low = at(&most, net("BAT-"));
        assert!((-0.1..-0.005).contains(&low), "{low}");
        assert!((at(&most, net("+3V3")) - 3.3).abs() < 0.01);
        assert!(at(&most, net("/DW_VCC")) - low > 3.6);
    });
}

#[test]
fn turns_supplies_on() {
    with(&board(&parts("10k")), None, |bench, net| {
        assert_eq!(bench.switched.len(), 1);
        assert_eq!(bench.switched[0].net, net("/SENS_VCC"));
        let normal = bench.run(Work::Normal).unwrap();
        assert!((at(&normal, net("/SENS_VCC")) - 3.3).abs() < 0.05);
    });
}

#[test]
fn tells_when_the_cell_is_too_low() {
    with(&board(&parts("10k")), None, |bench, net| {
        let most = bench.run(Work::Most).unwrap();
        let fades = bench.fades(&most).unwrap();
        assert_eq!(fades.len(), 1);
        assert_eq!(fades[0].net, net("+3V3"));
        // 7 % below 3.3 V, and 0.35 A through the regulator, the cell and the transistors.
        let lost = 0.35 * (0.25 / 0.6 + 0.08 + 0.08) + 0.02;
        assert!((fades[0].below - (3.3 * 0.93 + lost)).abs() < 0.05, "{:?}", fades);
    });
}

#[test]
fn drains_linearly() {
    // A linear regulator can't make more than it gets.
    with(&board(&parts("10k")), Some(3.0), |bench, net| {
        let normal = bench.run(Work::Normal).unwrap();
        assert!((2.8..2.99).contains(&at(&normal, net("+3V3"))));
    });
}

#[test]
fn charges() {
    // 1200 V through 1 kΩ are 1.2 A, from 5 V into a cell at 3 V.
    with(&board(&parts("1k")), None, |bench, net| {
        let state = bench.charging().unwrap().unwrap();
        let (vbus, cell) = (at(&state, net("VBUS")), at(&state, net("+BATT")));
        let amps = 1.2;
        let part =
            bench.parts.iter().position(|p| p.says.starts_with("charges with 1.2 A")).unwrap();
        assert!((state.watts[part] - (vbus - cell) * amps).abs() < 0.02, "{}", state.watts[part]);
        let (normal, most) = (bench.run(Work::Normal).unwrap(), bench.run(Work::Most).unwrap());
        assert_eq!(normal.watts[part], 0.0);
        let notes = bench.notes(&normal, &most, Some(&state));
        assert!(notes.iter().any(|n| n.part == Some(part as u32)), "{notes:?}");
    });
}
