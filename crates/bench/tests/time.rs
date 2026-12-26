//! Boards that are plugged in, against measured ones and against what can be worked out.

mod common;

use common::{board, part, two};
use ecad_bench::{Bench, Note, Settings, Story, Work};
use ecad_board::Board;
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_rules::{NoShapes, Rules};

fn plugged_in(board: &Board) -> (Story, Vec<Note>) {
    let roles = Roles::of(board);
    let intent = Intent::of(board, &roles, &Rules::load(board, &NoShapes));
    let bench = Bench::new(board, &roles, &intent, &Settings::default());
    let story = bench.story(&bench.run(Work::Normal).unwrap(), &bench.run(Work::Most).unwrap());
    let story = story.unwrap();
    let notes = bench.story_notes(&story);
    (story, notes)
}

fn course<'a>(board: &Board, story: &'a Story, net: &str) -> &'a ecad_bench::Course {
    let is_it = |c: &&ecad_bench::Course| board.nets[c.net.0 as usize] == net;
    story.courses.iter().find(is_it).expect("a supply with this name")
}

fn regulator(name: &str, value: &str, nets: [&str; 4]) -> String {
    let [input, output, enable, good] = nets;
    part(
        "Package_TO_SOT_SMD:SOT-23-6",
        name,
        value,
        &[
            ("1", input, "VIN", "power_in"),
            ("2", "GND", "GND", "power_in"),
            ("3", output, "VOUT", "power_out"),
            ("4", enable, "EN", "input"),
            ("5", good, "PG", "open_collector"),
        ],
    )
}

fn processor(net: &str) -> String {
    let pads = [("1", "GND", "GND", "power_in"), ("2", net, "VDD", "power_in")];
    part("RF_Module:ESP32-WROOM-32", "U9", "ESP32-WROOM-32", &pads)
}

fn capacitor(name: &str, value: &str, lib: &str, net: &str) -> String {
    two(&format!("Capacitor:{lib}"), name, value, net, "GND")
}

/// 24 V from a wall adapter on 22 µF, as measured by Linear Technology (application note 88). There a
/// ceramic one of a kind that hardly loses anything gave 40.8 V.
#[test]
fn a_live_cable_makes_a_jump_as_measured() {
    let peak = |capacitors: &[(&str, &str)]| {
        let mut parts = vec![
            two("Connector_BarrelJack:BarrelJack", "J1", "24V", "+24V", "GND"),
            regulator("U1", "AP63203WU", ["+24V", "+3V3", "+24V", "/PG"]),
            capacitor("C9", "47uF NP0", "C_1210", "+3V3"),
            processor("+3V3"),
        ];
        for (i, (value, lib)) in capacitors.iter().enumerate() {
            parts.push(capacitor(&format!("C{i}"), value, lib, "+24V"));
        }
        let board = board(&parts);
        let (story, notes) = plugged_in(&board);
        (course(&board, &story, "+24V").peak, notes)
    };
    let ceramic = ("22uF NP0", "C_1210");
    let with_guard = |guard: &str, (value, lib): (&str, &str)| {
        let board = board(&[
            two("Connector_BarrelJack:BarrelJack", "J1", "24V", "+24V", "GND"),
            regulator("U1", "AP63203WU", ["+24V", "+3V3", "+24V", "/PG"]),
            capacitor("C9", "47uF NP0", "C_1210", "+3V3"),
            processor("+3V3"),
            capacitor("C1", value, lib, "+24V"),
            two("Diode_SMD:D_SMA", "D1", guard, "+24V", "GND"),
        ]);
        let (story, _) = plugged_in(&board);
        course(&board, &story, "+24V").peak
    };
    let (alone, notes) = peak(&[ceramic]);
    assert!((alone - 40.8).abs() < 1.0, "{alone}");
    let text = &notes[0].text;
    assert!(notes[0].is_bad && text.contains("U1") && text.contains("made for 32 V"), "{text}");
    // The measured ones: 33, 35 and 25 V.
    let (tantalum, notes) = peak(&[ceramic, ("22uF tantalum", "CP_EIA-7343")]);
    assert!((tantalum - 33.0).abs() < 1.0 && notes.is_empty(), "{tantalum} {notes:?}");
    let (polymer, _) = peak(&[("22uF OS-CON", "CP_Radial_D6.3mm")]);
    assert!((polymer - 35.0).abs() < 3.0, "{polymer}");
    let (can, _) = peak(&[ceramic, ("47uF", "CP_Elec_6.3x5.8")]);
    assert!((25.0..32.0).contains(&can), "{can}");
    // 32 to 35 V were measured with a diode that starts at 30 V. Data sheets tell the most that one
    // lets through, so this comes out higher.
    let clamped = with_guard("P6KE30A", ceramic);
    assert!((32.0..38.0).contains(&clamped), "{clamped}");
}

/// 5 V from a live USB cable (0.15 Ω, 0.6 µH) on a few microfarads swings to more than 7 V, and an
/// ATmega328P bears 6.0 V by its data sheet. The parts of the ready USB block take that away, whatever
/// hangs behind them.
#[test]
fn a_usb_plug_harms_no_chip_behind_the_ready_block() {
    let plug = |resistor: Option<&str>, chip: &str, behind: &str| {
        let pads = [("1", "GND", "GND", "power_in"), ("2", "+5V", "VCC", "power_in")];
        let mut parts = vec![
            part("Package_QFP:TQFP-32", "U1", chip, &pads),
            capacitor("C1", "4.7uF 16V X5R", "C_0805", "+5V"),
            capacitor("C2", behind, "C_0805", "+5V"),
        ];
        let input = resistor.map_or("+5V", |_| "VBUS");
        parts.push(two("Connector_USB:USB_C", "J1", "USB_C", input, "GND"));
        parts.extend(resistor.map(|r| two("Resistor_SMD:R_1206", "R1", r, input, "+5V")));
        let board = board(&parts);
        let (story, notes) = plugged_in(&board);
        (course(&board, &story, "+5V").peak, notes)
    };
    let (peak, notes) = plug(None, "ATmega328P-A", "100nF");
    assert!((7.0..8.5).contains(&peak), "{peak}");
    assert!(notes[0].is_bad && notes[0].text.contains("U1"), "{notes:?}");
    // Nobody knows what this one bears, so it is a hint to look.
    let (_, notes) = plug(None, "XYZ1234", "100nF");
    assert!(!notes[0].is_bad && notes[0].text.contains("data sheet of U1"), "{notes:?}");
    for behind in ["100nF", "4.7uF", "22uF"] {
        let (peak, notes) = plug(Some("0.47"), "ATmega328P-A", behind);
        assert!(peak < 5.5 && notes.iter().all(|n| !n.is_bad), "{behind}: {peak} {notes:?}");
    }
}

/// The dip of a regulator that is a quarter as fast at making up for all of an error as it is at
/// making up for a part of it is 0.74 times the current through its speed and capacitor. In TI's
/// SLUA847 this comes to 0.1 V for 2 A at 47 µF and 50 kHz.
#[test]
fn a_sudden_load_makes_a_dip() {
    let dip = |value: &str| {
        let board = board(&[
            two("Connector_JST:JST_XH", "J1", "Power", "+5V", "GND"),
            regulator("U1", "AP2112K-3.3", ["+5V", "+3V3", "+5V", "/PG"]),
            capacitor("C1", "100uF", "CP_Elec_6.3x5.8", "+5V"),
            capacitor("C2", value, "C_1206", "+3V3"),
            processor("+3V3"),
        ]);
        let (story, _) = plugged_in(&board);
        let c = course(&board, &story, "+3V3");
        c.rest - c.dip
    };
    // From 80 to 500 mA, with 100 kHz.
    let worked_out = |farads: f64| 0.738 * 0.42 / (std::f64::consts::TAU * 1e5 * farads);
    for (value, farads) in [("10uF NP0", 1e-5), ("47uF NP0", 4.7e-5)] {
        let (found, wanted) = (dip(value), worked_out(farads));
        assert!((found / wanted - 1.0).abs() < 0.08, "{found} {wanted}");
    }
    // The usual ones have less under voltage.
    assert!(dip("10uF") > 1.05 * dip("10uF NP0"));
}

#[test]
fn supplies_come_up_one_after_another() {
    let parts = |good: &str| {
        vec![
            two("Connector_JST:JST_XH", "J1", "Power", "+5V", "GND"),
            regulator("U1", "AP62200-3.3", ["+5V", "+3V3", "+5V", "/GOOD"]),
            regulator("U2", "AP2112K-1.8", ["+5V", "+1V8", good, "/NC"]),
            two("Resistor_SMD:R_0603", "R1", "10k", "+3V3", "/GOOD"),
            capacitor("C1", "10uF", "C_0805", "+3V3"),
            capacitor("C2", "10uF", "C_0805", "+1V8"),
            capacitor("C3", "10uF", "C_0805", "+5V"),
            processor("+3V3"),
            part(
                "Package_DFN_QFN:QFN-32",
                "U3",
                "RP2040",
                &[("1", "GND", "GND", "power_in"), ("2", "+1V8", "VDD", "power_in")],
            ),
        ]
    };
    let order = |good: &str| {
        let board = board(&parts(good));
        let (story, _) = plugged_in(&board);
        [("+5V"), ("+3V3"), ("+1V8")].map(|net| course(&board, &story, net).up.unwrap())
    };
    // By itself the linear one is faster. Its pin makes it wait for the other.
    let [first, second, third] = order("+5V");
    assert!(first < third && third < second, "{first} {second} {third}");
    let [first, second, third] = order("/GOOD");
    assert!(first < second && second < third, "{first} {second} {third}");
    assert!((3e-3..5e-3).contains(&second), "{second}");
}
