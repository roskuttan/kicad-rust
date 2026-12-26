//! Noise on supplies, against a board that was measured and against formulas.

mod common;

use common::{board, part};
use ecad_bench::{Bench, Noise, Settings, Work};
use ecad_board::{Board, NetId};
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_rules::{NoShapes, Rules};

fn at(text: String, x: f64, y: f64) -> String {
    text.replace("(at 10 10)", &format!("(at {x} {y})"))
}

fn via(net: &str, x: f64, y: f64) -> String {
    format!(r#"(via (at {x} {y}) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "{net}"))"#)
}

fn area(net: &str, layer: &str, from: (f64, f64), to: (f64, f64)) -> String {
    let (a, b) = (from, to);
    let points = format!(
        "(xy {} {}) (xy {} {}) (xy {} {}) (xy {} {})",
        a.0, a.1, b.0, a.1, b.0, b.1, a.0, b.1
    );
    format!(
        r#"(zone (net "{net}") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
        (fill yes (thermal_gap 0.2) (thermal_bridge_width 0.3))
        (polygon (pts {points})) (filled_polygon (layer "{layer}") (pts {points})))"#
    )
}

/// A capacitor whose first pad is at a place, and whose second is on ground and `length` below.
fn capacitor(
    size: &str,
    name: &str,
    value: &str,
    net: &str,
    x: f64,
    y: f64,
    length: f64,
) -> String {
    let pad = |number: &str, y: f64, net: &str| {
        format!(
            r#"(pad "{number}" smd rect (at 0 {y}) (size {} 1) (layers "F.Cu") (net "{net}") (pinfunction "{number}") (pintype "passive"))"#,
            0.5 * length
        )
    };
    let text = format!(
        r#"(footprint "Capacitor_SMD:C_{size}" (layer "F.Cu") (at {x} {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {} {})"#,
        pad("1", 0.0, net),
        pad("2", length, "GND")
    );
    text + &via("GND", x - 0.4, y + length + 0.9) + &via("GND", x + 0.4, y + length + 0.9)
}

fn noise(board: &Board, settings: impl Fn(&Roles) -> Settings) -> Noise {
    let roles = Roles::of(board);
    let intent = Intent::of(board, &roles, &Rules::load(board, &NoShapes));
    let bench = Bench::new(board, &roles, &intent, &settings(&roles));
    let most = bench.run(Work::Most).unwrap();
    bench.noise(&most)
}

fn net(board: &Board, name: &str) -> NetId {
    NetId(board.nets.iter().position(|n| n == name).unwrap() as u32)
}

/// A board of TI for one of its regulators, with a load of its own.
struct Measured {
    chip: &'static str,
    takes: f64,
    gives: f64,
    amps: f64,
    coil: &'static str,
    /// Size, value and what it is made of, at the input and at the output.
    inputs: &'static [(&'static str, &'static str)],
    outputs: &'static [(&'static str, &'static str)],
    /// The ripple in millivolts at the input and at the output, as measured.
    ripple: (f64, f64),
}

/// How they are laid out isn't copied: capacitors stand close to the regulator, over ground below.
fn regulator(m: &Measured) -> (f64, f64) {
    let input = format!("+{}V", m.takes);
    let output = format!("+{}V", m.gives);
    let chip = part(
        "Package_SO:SOIC-8",
        "U1",
        m.chip,
        &[
            ("2", &input, "VIN", "power_in"),
            ("7", "GND", "GND", "power_in"),
            ("8", "/PH", "PH", "power_out"),
        ],
    );
    let plug = |name: &str, net: &str| {
        let pads = [("1", net, "1", "passive"), ("2", "GND", "2", "passive")];
        part("Connector:Conn_01x02", name, "Conn", &pads)
    };
    let pads = [("1", "/PH", "1", "passive"), ("2", &*output, "2", "passive")];
    let coil = part("Inductor_SMD:L_10x10", "L1", m.coil, &pads);
    let mut parts = vec![
        at(chip, 0.0, 0.0),
        at(plug("J1", &input), -20.0, 0.0),
        at(plug("J2", &output), 30.0, 0.0),
        at(coil, 8.0, 0.0),
        area(&input, "F.Cu", (-22.0, -3.0), (0.4, 1.6)),
        area(&output, "F.Cu", (8.7, -3.0), (31.0, 1.6)),
        area("GND", "F.Cu", (-22.0, 3.0), (31.0, 9.0)),
        area("GND", "B.Cu", (-22.0, -12.0), (31.0, 12.0)),
        via("GND", 1.0, 0.8),
    ];
    let length = |size: &str| if size == "0603" { 1.6 } else { 3.0 };
    for (i, (size, value)) in m.inputs.iter().enumerate() {
        let x = -1.5 - 3.0 * i as f64;
        parts.push(capacitor(size, &format!("C{i}"), value, &input, x, 1.0, length(size)));
    }
    for (i, (size, value)) in m.outputs.iter().enumerate() {
        let x = 13.0 + 4.0 * i as f64;
        parts.push(capacitor(size, &format!("C1{i}"), value, &output, x, 1.0, length(size)));
    }
    let board = board(&parts);
    let noise = noise(&board, |_| Settings {
        volts: vec![(net(&board, &input), m.takes), (net(&board, &output), m.gives)],
        loads: vec![(net(&board, &output), m.amps)],
        ..Settings::default()
    });
    let of = |name: &str| {
        let supply = noise.supplies.iter().find(|s| s.net == net(&board, name)).unwrap();
        assert!(!supply.ripples[0].is_guess);
        supply.ripples[0].volts * 1000.0
    };
    (of(&input), of(&output))
}

/// The tables of these boards round up to 10 mV and more, and don't tell how it was measured. What
/// comes out here is 0.5 to 1 times that at the input, and 0.2 to 0.4 times at the output, where a
/// formula with the capacitors alone gives no more:
/// <https://www.ti.com/lit/pdf/slvu247>, <https://www.ti.com/lit/pdf/slvuah4>,
/// <https://www.ti.com/lit/pdf/slvu276>, <https://www.ti.com/lit/pdf/slvu157>.
#[test]
fn ripple_of_measured_regulators() {
    let boards = [
        Measured {
            chip: "TPS54331",
            takes: 15.0,
            gives: 3.3,
            amps: 3.0,
            coil: "6.8uH",
            inputs: &[("1210", "4.7uF"), ("1210", "4.7uF"), ("0603", "10nF")],
            outputs: &[("1206", "47uF"), ("1206", "47uF")],
            ripple: (200.0, 10.0),
        },
        Measured {
            chip: "TPS54334",
            takes: 24.0,
            gives: 3.3,
            amps: 3.0,
            coil: "6.8uH",
            inputs: &[("1210", "10uF"), ("0603", "100nF")],
            outputs: &[("1210", "22uF"), ("1210", "22uF")],
            ripple: (400.0, 30.0),
        },
        Measured {
            chip: "TPS54332",
            takes: 12.0,
            gives: 2.5,
            amps: 3.5,
            coil: "2.5uH",
            inputs: &[("1206", "10uF")],
            outputs: &[("1210", "47uF"), ("1210", "47uF")],
            ripple: (110.0, 10.0),
        },
        Measured {
            chip: "TPS5430",
            takes: 15.0,
            gives: 5.0,
            amps: 3.0,
            coil: "22uH",
            inputs: &[("1812", "4.7uF"), ("1812", "4.7uF")],
            outputs: &[("7343-31_Polymer", "220uF POSCAP")],
            ripple: (255.0, 20.0),
        },
    ];
    for m in &boards {
        let (input, output) = regulator(m);
        let told = format!("{}: {input:.0} and {output:.1} mV, measured {:?}", m.chip, m.ripple);
        assert!((0.45..1.1).contains(&(input / m.ripple.0)), "{told}");
        assert!((0.1..1.0).contains(&(output / m.ripple.1)), "{told}");
    }
}

/// A chip in a small area over ground, and a capacitor beside it. `far` is the distance between them.
fn chip_and_capacitor(value: &str, far: f64) -> Noise {
    let chip = part(
        "Package_QFP:LQFP-48",
        "U1",
        "STM32F103C8T6",
        &[("1", "+3V3", "VDD", "power_in"), ("2", "GND", "VSS", "power_in")],
    );
    let plug = part(
        "Connector:Conn_01x02",
        "J1",
        "Conn",
        &[("1", "+3V3", "1", "passive"), ("2", "GND", "2", "passive")],
    );
    let board = board(&[
        at(chip, 0.0, 0.0),
        at(plug, 300.0, 0.0),
        via("GND", 1.0, 0.8),
        capacitor("0603", "C1", value, "+3V3", -far, 0.0, 1.6),
        format!(
            r#"(segment (start 0 0) (end {} 0) (width 0.3) (layer "F.Cu") (net "+3V3"))"#,
            -far
        ),
        area("GND", "B.Cu", (-60.0, -12.0), (310.0, 12.0)),
    ]);
    noise(&board, |_| Settings::default())
}

/// A capacitor is one up to where its coil takes over, and a longer track is a larger coil.
#[test]
fn capacitors_and_coils() {
    let ohms = |noise: &Noise, hertz: f64| {
        let i = noise.hertz.iter().position(|&h| h >= 0.999 * hertz).unwrap();
        f64::from(noise.supplies[0].chips[0].ohms[i])
    };
    let (near, far) = (chip_and_capacitor("100nF", 3.0), chip_and_capacitor("100nF", 23.0));
    // 100 nF at 100 kHz.
    let one = 1.0 / (std::f64::consts::TAU * 1e5 * 1e-7);
    assert!((ohms(&near, 1e5) / one - 1.0).abs() < 0.03, "{}", ohms(&near, 1e5));
    // 20 mm more of a track of 0.3 mm that is 1.51 mm above its ground.
    let more = (ohms(&far, 1e8) - ohms(&near, 1e8)) / (std::f64::consts::TAU * 1e8) * 1e9;
    let track = 20.0 * ecad_signal::current::loop_over_plane(0.3, 1.51);
    assert!((more / track - 1.0).abs() < 0.1, "{more} nH for {track}");
    assert!(near.has_plane);
}
