//! A small board on which nothing is set up: USB, a regulator, a processor and a light.

mod common;

use common::{board, part, two};
use ecad_bench::{Bench, Does, Grade, Settings, Work};
use ecad_board::{Board, NetId};
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_rules::{NoShapes, Rules};

/// `regulator` stands between `+5V` and `+3V3`.
fn usual(regulator: String, more: &[String]) -> Board {
    let mut parts = vec![
        part(
            "Connector_USB:USB_C",
            "J1",
            "USB_C",
            &[
                ("A4", "+5V", "VBUS", "passive"),
                ("A6", "/D+", "D+", "bidirectional"),
                ("A1", "GND", "GND", "passive"),
            ],
        ),
        regulator,
        part(
            "RF_Module:ESP32-WROOM-32",
            "U1",
            "ESP32-WROOM-32",
            &[
                ("1", "GND", "GND", "power_in"),
                ("2", "+3V3", "VDD", "power_in"),
                ("3", "/EN", "EN", "input"),
                ("4", "/LED", "IO2", "bidirectional"),
                ("5", "/D+", "IO3", "bidirectional"),
                ("6", "/SDA", "IO4", "bidirectional"),
            ],
        ),
        two("Resistor_SMD:R_0603_1608Metric", "R1", "1k", "+3V3", "Net-(D1-A)"),
        two("LED_SMD:LED_0603_1608Metric", "D1", "Red", "GND", "Net-(D1-A)"),
        two("Capacitor_SMD:C_0603_1608Metric", "C1", "10uF", "+3V3", "GND"),
        two("Capacitor_SMD:C_0603_1608Metric", "C2", "10uF", "+5V", "GND"),
    ];
    parts.extend_from_slice(more);
    board(&parts)
}

fn fixed(value: &str, enable: &str) -> String {
    part(
        "Package_TO_SOT_SMD:SOT-223-3",
        "U2",
        value,
        &[
            ("1", "GND", "GND", "power_in"),
            ("2", "+3V3", "VO", "power_out"),
            ("3", "+5V", "VI", "power_in"),
            ("4", enable, "EN", "input"),
        ],
    )
}

struct Found {
    volts: Box<dyn Fn(&str) -> f64>,
    watts: Box<dyn Fn(&str) -> f64>,
    grades: Box<dyn Fn(&str) -> Grade>,
    notes: Vec<String>,
    inputs: Vec<(String, f64, bool)>,
    /// What flows in at the first input.
    amps: f64,
}

fn power_up(board: &Board, change: impl Fn(&mut Settings, &dyn Fn(&str) -> NetId)) -> Found {
    let roles = Roles::of(board);
    let intent = Intent::of(board, &roles, &Rules::load(board, &NoShapes));
    let names = board.nets.clone();
    let net = move |name: &str| names.iter().position(|n| n == name).unwrap();
    let mut settings = Settings::default();
    change(&mut settings, &|name| NetId(net(name) as u32));
    let bench = Bench::new(board, &roles, &intent, &settings);
    let normal = bench.run(Work::Normal).unwrap();
    let most = bench.run(Work::Most).unwrap();
    let notes = bench
        .notes(&normal, &most, bench.charging().unwrap().as_ref())
        .into_iter()
        .map(|n| n.text)
        .collect();
    let references: Vec<String> = roles.parts.iter().map(|p| p.reference.clone()).collect();
    let place = move |name: &str| references.iter().position(|r| r == name).unwrap();
    let (place, parts) = (std::rc::Rc::new(place), bench.parts.clone());
    let other = place.clone();
    let inputs =
        bench.inputs.iter().map(|i| (board.nets[i.net.0 as usize].clone(), i.volts, i.is_guess));
    Found {
        inputs: inputs.collect(),
        amps: -normal.amps[bench.inputs[0].element][0],
        volts: Box::new(move |name| normal.volts[net(name)]),
        watts: Box::new(move |name| most.watts[place(name)]),
        grades: Box::new(move |name| parts[other(name)].grade),
        notes,
    }
}

fn near(a: f64, b: f64, part: f64) {
    assert!((a - b).abs() <= part * b.abs(), "{a} is not near {b}");
}

#[test]
fn powers_up() {
    let board = usual(fixed("AMS1117-3.3", "+5V"), &[]);
    let found = power_up(&board, |_, _| {});
    assert_eq!(found.inputs, [("+5V".to_owned(), 5.0, false)]);
    near((found.volts)("+3V3"), 3.3, 0.01);
    // The processor takes 80 mA, the light what its resistor lets through.
    let light = (3.3 - (found.volts)("Net-(D1-A)")) / 1000.0;
    assert!((1.7..2.0).contains(&(found.volts)("Net-(D1-A)")));
    near(found.amps, 0.08 + light, 0.01);
    // At most it is 0.5 A, and the regulator burns the rest of the voltage.
    near((found.watts)("U2"), 0.5 * 1.7, 0.03);
    near((found.watts)("U1"), 0.5 * 3.3, 0.03);
    assert_eq!((found.grades)("R1"), Grade::Value);
    assert_eq!((found.grades)("U1"), Grade::Known);
    assert_eq!((found.grades)("D1"), Grade::Known);
    assert!(found.notes.is_empty(), "{:?}", found.notes);
}

#[test]
fn believes_the_person() {
    let board = usual(fixed("AMS1117-3.3", "+5V"), &[]);
    let found = power_up(&board, |s, net| {
        s.volts.push((net("+5V"), 9.0));
        s.loads.push((net("+3V3"), 1.0));
        s.around = 40.0;
    });
    near((found.volts)("+5V"), 9.0, 0.01);
    near(found.amps, 1.08, 0.01);
    near((found.watts)("U2"), 1.5 * 5.7, 0.03);
    // Too much for the regulator, and it gets far too hot.
    assert!(found.notes.iter().any(|n| n.starts_with("U2 (AMS1117-3.3) ")), "{:?}", found.notes);
}

#[test]
fn takes_heed_of_the_drop() {
    // 1.1 V are missing at 4 V already.
    let board = usual(fixed("AMS1117-3.3", "+5V"), &[]);
    let found = power_up(&board, |s, net| s.volts.push((net("+5V"), 4.0)));
    near((found.volts)("+3V3"), 2.9, 0.01);
    assert!(
        found.notes.iter().any(|n| n.contains("+3V3 has only 2.9 V instead of 3.3 V")),
        "{:?}",
        found.notes
    );
}

#[test]
fn sees_that_it_is_off() {
    let board = usual(fixed("AP2112K-3.3", "GND"), &[]);
    let found = power_up(&board, |_, _| {});
    assert!((found.volts)("+3V3").abs() < 0.1);
    let note =
        "U2 (AP2112K-3.3) is off, as its enable pin is at ground. +3V3 has no power from it.";
    assert_eq!(found.notes, [note]);
}

/// A switching regulator with its coil, and resistors that set its voltage.
fn buck(upper: &str) -> Vec<String> {
    vec![
        part(
            "Package_SO:SOIC-8",
            "U2",
            "MP2307",
            &[
                ("2", "+5V", "IN", "power_in"),
                ("3", "Net-(U2-SW)", "SW", "output"),
                ("4", "GND", "GND", "power_in"),
                ("5", "Net-(U2-FB)", "FB", "input"),
            ],
        ),
        two("Inductor_SMD:L_0630", "L1", "10uH", "Net-(U2-SW)", "+3V3"),
        two("Resistor_SMD:R_0402_1005Metric", "R2", upper, "+3V3", "Net-(U2-FB)"),
        two("Resistor_SMD:R_0402_1005Metric", "R3", "10k", "Net-(U2-FB)", "GND"),
    ]
}

#[test]
fn follows_the_feedback() {
    let parts = buck("26k1");
    let board = usual(parts[0].clone(), &parts[1..]);
    let found = power_up(&board, |s, net| s.volts.push((net("+5V"), 12.0)));
    near((found.volts)("+3V3"), 0.925 * (1.0 + 2.61), 0.01);
    // It takes less current than it gives.
    assert!(found.amps < 0.04, "{}", found.amps);
}

#[test]
fn finds_wrong_resistors() {
    let parts = buck("44k2");
    let board = usual(parts[0].clone(), &parts[1..]);
    let found = power_up(&board, |s, net| s.volts.push((net("+5V"), 12.0)));
    let note = "U2 (MP2307) feeds +3V3, but its resistors set 5.01 V. Taken as 3.3 V here.";
    assert_eq!(found.notes[0], note);
}

#[test]
fn finds_resistors_that_burn() {
    let more = two("Resistor_SMD:R_0402_1005Metric", "R9", "47", "+3V3", "GND");
    let board = usual(fixed("AMS1117-3.3", "+5V"), &[more]);
    let found = power_up(&board, |_, _| {});
    assert!(
        found.notes.iter().any(|n| n.starts_with("R9 (47) turns 232 mW into heat")),
        "{:?}",
        found.notes
    );
}

#[test]
fn guesses_an_input() {
    // The name says nothing, and 5 V need some more in front of a 7805.
    let parts = [
        part(
            "TerminalBlock:TerminalBlock_1x02",
            "J1",
            "Power",
            &[("1", "Net-(D1-A)", "1", "passive"), ("2", "GND", "2", "passive")],
        ),
        part(
            "Diode_SMD:D_SMA",
            "D1",
            "1N4007",
            &[("1", "Net-(D1-K)", "K", "passive"), ("2", "Net-(D1-A)", "A", "passive")],
        ),
        part(
            "Package_TO_SOT_THT:TO-220-3",
            "U1",
            "L7805",
            &[
                ("1", "Net-(D1-K)", "VI", "power_in"),
                ("2", "GND", "GND", "power_in"),
                ("3", "VCC", "VO", "power_out"),
            ],
        ),
        part(
            "Package_DIP:DIP-8",
            "U2",
            "ATtiny85",
            &[
                ("8", "VCC", "VCC", "power_in"),
                ("4", "GND", "GND", "power_in"),
                ("5", "/A", "PB0", "bidirectional"),
            ],
        ),
    ];
    let found = power_up(&board(&parts), |_, _| {});
    assert_eq!(found.inputs, [("Net-(D1-A)".to_owned(), 9.0, true)]);
    near((found.volts)("VCC"), 5.0, 0.01);
    assert!((8.0..8.7).contains(&(found.volts)("Net-(D1-K)")));
}

#[test]
fn amplifiers_amplify() {
    let r = |name, value, a, b| two("Resistor_SMD:R_0603_1608Metric", name, value, a, b);
    let parts = [
        two("TerminalBlock:TerminalBlock_1x02", "J1", "Power", "+12V", "GND"),
        part(
            "Package_SO:SOIC-8",
            "U1",
            "LM358",
            &[
                ("1", "/OUT", "", "output"),
                ("2", "Net-(U1A--)", "-", "input"),
                ("3", "/IN", "+", "input"),
                ("4", "GND", "V-", "power_in"),
                ("5", "unconnected-(U1B-+-Pad5)", "+", "input"),
                ("6", "unconnected-(U1B---Pad6)", "-", "input"),
                ("7", "unconnected-(U1-Pad7)", "", "output"),
                ("8", "+12V", "V+", "power_in"),
            ],
        ),
        r("R1", "11k", "+12V", "/IN"),
        r("R2", "1k", "/IN", "GND"),
        r("R3", "4k", "/OUT", "Net-(U1A--)"),
        r("R4", "1k", "Net-(U1A--)", "GND"),
    ];
    let found = power_up(&board(&parts), |_, _| {});
    near((found.volts)("/OUT"), 5.0, 0.01);
}

#[test]
fn writes_a_netlist() {
    let board = usual(fixed("AMS1117-3.3", "+5V"), &[]);
    let roles = Roles::of(&board);
    let intent = Intent::of(&board, &roles, &Rules::load(&board, &NoShapes));
    let bench = Bench::new(&board, &roles, &intent, &Settings::default());
    let text = bench.to_spice(Work::Normal);
    assert!(text.contains("* n1 is +5V") && text.ends_with(".end\n"), "{text}");
    assert!(
        bench.elements.iter().any(|e| matches!(e.does, Does::Linear { volts, .. } if volts == 3.3))
    );
}

#[test]
fn a_lamp_at_a_connector_has_power() {
    // Nothing here is a chip, so nothing says that it takes a supply.
    let lamp = |name: &str, lib: &str, value: &str| {
        let b = board(&[
            two(lib, "J1", value, name, "GND"),
            two("Resistor_SMD:R_0603_1608Metric", "R1", "150", name, "Net-(D1-A)"),
            two("LED_SMD:LED_0603_1608Metric", "D1", "Red", "GND", "Net-(D1-A)"),
        ]);
        let roles = Roles::of(&b);
        let intent = Intent::of(&b, &roles, &Rules::load(&b, &NoShapes));
        let bench = Bench::new(&b, &roles, &intent, &Settings::default());
        let state = bench.run(Work::Most).unwrap();
        bench.inputs.first().map(|i| (i.volts, i.is_guess, state.amps[i.element][0].abs()))
    };
    let header = "Connector_JST:JST_XH_1x02";
    let (volts, is_guess, amps) = lamp("+5V", header, "Conn_01x02").unwrap();
    assert!(volts == 5.0 && !is_guess && (0.018..0.024).contains(&amps), "{amps}");
    let (volts, is_guess, _) = lamp("Net-(J1-Pin_1)", header, "Power").unwrap();
    assert!(volts == 5.0 && is_guess);
    let (volts, _, amps) = lamp("Net-(BT1-+)", "Battery:BatteryHolder_1xAA", "AA").unwrap();
    assert!(volts == 1.5 && amps < 0.001, "{volts} {amps}");
    let (volts, ..) = lamp("Net-(BT1-+)", "Battery:BatteryHolder_2xAA", "AA").unwrap();
    assert_eq!(volts, 3.0);
    // A connector for anything is no supply.
    assert_eq!(lamp("/A", header, "Conn_01x02"), None);
}
