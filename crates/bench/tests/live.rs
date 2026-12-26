//! Boards that run, against formulas and figures of data sheets.

mod common;

use common::{board, part, two};
use ecad_bench::{Bench, Drive, Live, Settings, Told, Touch, Work};
use ecad_board::{Board, NetId};
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_rules::{NoShapes, Rules};

/// A board that is plugged in, and the way to its nets.
struct Table {
    live: Live,
    nets: Vec<String>,
}

impl Table {
    fn new(parts: &[String]) -> Table {
        let board: Board = board(parts);
        let roles = Roles::of(&board);
        let intent = Intent::of(&board, &roles, &Rules::load(&board, &NoShapes));
        let bench = Bench::new(&board, &roles, &intent, &Settings::default());
        let (rest, most) = (bench.run(Work::Normal).unwrap(), bench.run(Work::Most).unwrap());
        let story = bench.story(&rest, &most).ok();
        let live = bench.live(&rest, &most, story.as_ref());
        let live = live.unwrap_or_else(|e| {
            panic!("{e}\n{}", bench.live_as_spice(&rest, &most, story.as_ref()))
        });
        Table { live, nets: board.nets.iter().map(|n| n.to_string()).collect() }
    }

    fn net(&self, name: &str) -> NetId {
        NetId(self.nets.iter().position(|n| n == name).unwrap() as u32)
    }

    fn volts(&self, name: &str) -> f64 {
        self.live.volts(self.net(name)).unwrap()
    }

    fn run(&mut self, seconds: f64) {
        self.live.run(seconds).unwrap();
    }

    /// When a net rises through and falls through a voltage, from now on.
    fn edges(&mut self, name: &str, level: f64, seconds: f64) -> [Vec<f64>; 2] {
        self.live.watch(&[self.net(name)]);
        self.run(seconds);
        let seen = self.live.seen();
        let volts = &seen.volts[0];
        let mut out = [Vec::new(), Vec::new()];
        for i in 1..volts.len() {
            let (a, b) = (volts[i - 1], volts[i]);
            if (a < level) != (b < level) {
                let at =
                    seen.times[i - 1] + (seen.times[i] - seen.times[i - 1]) * (level - a) / (b - a);
                out[usize::from(b < a)].push(at);
            }
        }
        out
    }

    fn hand(&self, touch: Touch) -> usize {
        self.live.hands().iter().position(|h| h.touch == touch).unwrap()
    }
}

/// The time from the first to the last of them, for each one.
fn period(edges: &[f64]) -> f64 {
    assert!(edges.len() > 2, "{edges:?}");
    (edges[edges.len() - 1] - edges[0]) / (edges.len() - 1) as f64
}

fn plug(volts: &str) -> String {
    two("Connector_BarrelJack:BarrelJack", "J1", volts, &format!("+{volts}"), "GND")
}

fn resistor(name: &str, value: &str, a: &str, b: &str) -> String {
    two("Resistor_SMD:R_0603", name, value, a, b)
}

fn capacitor(name: &str, value: &str, a: &str) -> String {
    two("Capacitor_SMD:C_0603", name, value, a, "GND")
}

/// A chip whose pins are on these nets, from pin 1 on. Those on supplies bring power.
fn chip(name: &str, value: &str, lib: &str, nets: &[&str]) -> String {
    let pads: Vec<(String, &str)> =
        (1..).map(|n: u32| n.to_string()).zip(nets.iter().copied()).collect();
    let pads: Vec<(&str, &str, &str, &str)> = pads
        .iter()
        .map(|(n, net)| match *net {
            "GND" if *n == (nets.len() / 2).to_string() => (&**n, *net, "GND", "power_in"),
            net if net.starts_with('+') && *n == nets.len().to_string() => {
                (&**n, net, "VCC", "power_in")
            }
            net => (&**n, net, "", "passive"),
        })
        .collect();
    part(lib, name, value, &pads)
}

fn close(is: f64, wanted: f64, part: f64) {
    assert!((is / wanted - 1.0).abs() < part, "{is} instead of {wanted}");
}

/// NE555: high for 0.693 (RA + RB) C, low for 0.693 RB C. Its data sheet says 1.44 / ((RA + 2 RB) C).
#[test]
fn a_555_swings_as_in_its_data_sheet() {
    let so8 = "Package_SO:SOIC-8";
    let of = |value: &str| {
        Table::new(&[
            plug("5V"),
            chip("U1", value, so8, &["GND", "/T", "/OUT", "+5V", "/CV", "/T", "/D", "+5V"]),
            resistor("R1", "10k", "+5V", "/D"),
            resistor("R2", "47k", "/D", "/T"),
            capacitor("C1", "100nF NP0", "/T"),
            capacitor("C2", "10nF", "/CV"),
            capacitor("C3", "100nF", "+5V"),
        ])
    };
    for value in ["NE555", "TLC555"] {
        let mut t = of(value);
        t.run(0.05);
        let [up, down] = t.edges("/OUT", 1.5, 0.1);
        let ln2 = std::f64::consts::LN_2;
        close(period(&up), ln2 * (10e3 + 2.0 * 47e3) * 100e-9, 0.01);
        let high = down.iter().find(|d| **d > up[0]).unwrap() - up[0];
        close(high, ln2 * 57e3 * 100e-9, 0.01);
    }
    // A bipolar one stays below its supply, one with field transistors gets there.
    let high = |value| {
        let mut t = of(value);
        // Its cable swings as it is plugged in.
        t.run(0.005);
        t.live.watch(&[t.net("/OUT")]);
        t.run(0.02);
        t.live.seen().volts[0].iter().copied().fold(0.0, f64::max)
    };
    assert!((3.0..4.5).contains(&high("NE555")), "{}", high("NE555"));
    assert!(high("TLC555") > 4.9);
}

/// An inverter with hysteresis, a resistor and a capacitor.
#[test]
fn an_inverter_swings() {
    let mut t = Table::new(&[
        plug("5V"),
        chip(
            "U1",
            "74HC14",
            "Package_SO:SOIC-14",
            &[
                "/A", "/Y", "GND", "/2", "GND", "/3", "GND", "/4", "GND", "/5", "GND", "/6", "GND",
                "+5V",
            ],
        ),
        resistor("R1", "100k", "/Y", "/A"),
        capacitor("C1", "10nF NP0", "/A"),
    ]);
    t.run(0.02);
    let [up, _] = t.edges("/Y", 2.5, 0.05);
    let (high, low) = (0.555_f64, 0.355_f64);
    let wanted = 1e-3 * (high / low * (1.0 - low) / (1.0 - high)).ln();
    close(period(&up), wanted, 0.005);
}

/// A button lights an LED, and its contacts bounce.
#[test]
fn a_button_lights_an_led() {
    let mut t = Table::new(&[
        plug("5V"),
        two("Button_Switch_SMD:SW_Push", "SW1", "SW_Push", "+5V", "/A"),
        resistor("R1", "330", "/A", "/L"),
        part(
            "LED_SMD:LED_0603",
            "D1",
            "GREEN",
            &[("1", "GND", "K", "passive"), ("2", "/L", "A", "passive")],
        ),
    ]);
    t.run(0.1);
    assert!(t.live.lights()[0].amps < 1e-6);
    let button = t.hand(Touch::Button);
    t.live.set(button, 1.0);
    let [up, down] = t.edges("/A", 2.0, 0.01);
    assert!(up.len() == 3 && down.len() == 3, "{up:?} {down:?}");
    t.run(0.1);
    // 2.4 V at 10 mA.
    let light = t.live.lights()[0];
    close(light.amps, (5.0 - 2.37) / 330.0, 0.02);
    assert_eq!(light.colour, [60, 255, 90]);
    t.live.set(button, 0.0);
    t.run(0.01);
    t.run(0.1);
    assert!(t.live.lights()[0].amps < 1e-6);
    // Without its cable it is dark, too.
    t.live.set(button, 1.0);
    t.run(0.1);
    let cable = t.hand(Touch::Plug);
    t.live.set(cable, 0.0);
    t.run(0.1);
    t.run(0.1);
    assert!(t.live.lights()[0].amps < 1e-6 && t.volts("+5V") < 2.5);
}

/// A counter with ten outputs gives one after the other, driven by a pin that blinks.
#[test]
fn lights_run_around() {
    let q = ["/Q5", "/Q1", "/Q0", "/Q2", "/Q6", "/Q7", "/Q3", "GND", "/Q8", "/Q4", "/Q9", "/CO"];
    let mut nets = q.to_vec();
    nets.extend(["GND", "/CLK", "GND", "+5V"]);
    let processor = [
        ("1", "GND", "GND", "power_in"),
        ("2", "+5V", "VCC", "power_in"),
        ("3", "/CLK", "PB0", "bidirectional"),
    ];
    let mut t = Table::new(&[
        plug("5V"),
        chip("U1", "CD4017", "Package_SO:SOIC-16", &nets),
        part("Package_QFP:TQFP-32", "U2", "ATmega328P-AU", &processor),
    ]);
    t.run(0.05);
    assert_eq!(t.live.pins().len(), 1);
    assert!(t.volts("/Q0") > 4.5);
    t.live.tell(0, Told::Blinks { hertz: 100.0, high: 0.5 });
    // Its first pulse comes at once.
    for n in 1..=12 {
        t.run(if n == 1 { 0.002 } else { 0.01 });
        for k in 0..10 {
            let is_on = t.volts(&format!("/Q{k}")) > 2.5;
            assert_eq!(is_on, k == n % 10, "{k} after {n}");
        }
    }
    t.live.tell(0, Told::Is(Drive::Low));
    t.run(0.1);
    assert!(t.volts("/Q2") > 4.5);
}

/// An amplifier of 11 with an LM358 behind a pin that switches: it needs a while, by its bandwidth
/// for small steps and by its slew rate for large ones.
#[test]
fn an_amplifier_takes_its_time() {
    let of = |upper: &str| {
        let processor = [
            ("1", "GND", "GND", "power_in"),
            ("2", "+12V", "VCC", "power_in"),
            ("3", "/PIN", "PB0", "bidirectional"),
        ];
        let mut t = Table::new(&[
            plug("12V"),
            part("Package_QFP:TQFP-32", "U2", "ATmega328P-AU", &processor),
            resistor("R1", upper, "/PIN", "/IN"),
            resistor("R2", "1k", "/IN", "GND"),
            chip(
                "U1",
                "LM358",
                "Package_SO:SOIC-8",
                &["/OUT", "/FB", "/IN", "GND", "GND", "/X", "/X", "+12V"],
            ),
            resistor("R3", "10k", "/OUT", "/FB"),
            resistor("R4", "1k", "/FB", "GND"),
        ]);
        t.run(0.05);
        t.live.tell(0, Told::Is(Drive::High));
        t
    };
    // 12 mV at its input, 132 mV at its output. It gets to a part of it as a resistor with a
    // capacitor does, with 700 kHz / 11.
    let mut t = of("1M");
    let start = t.live.time();
    let [up, _] = t.edges("/OUT", 0.132 * 0.5, 1e-4);
    let time = 11.0 / (std::f64::consts::TAU * 7e5);
    // It starts at the 10 mV that it stays above ground.
    close(up[0] - start, time * ((0.132_f64 - 0.01) / 0.066).ln(), 0.02);
    close(t.volts("/OUT"), 0.132, 0.01);
    // 0.86 V make 9.4 V, at 0.3 V a µs.
    let mut t = of("13k");
    let start = t.live.time();
    let [up, _] = t.edges("/OUT", 6.0, 1e-3);
    close(up[0] - start, 6.0 / 0.3e6, 0.05);
    close(t.volts("/OUT"), 12.0 / 14.0 * 11.0, 0.01);
    // More than it can give.
    let mut t = of("1k");
    t.run(1e-3);
    close(t.volts("/OUT"), 12.0 - 1.4, 0.01);
}

/// A knob sets the voltage at which a comparator switches a relay.
#[test]
fn a_comparator_with_a_knob_moves_a_relay() {
    let knob =
        [("1", "GND", "1", "passive"), ("2", "/SET", "2", "passive"), ("3", "+5V", "3", "passive")];
    let relay = [
        ("A1", "+5V", "", "passive"),
        ("A2", "/COIL", "", "passive"),
        ("11", "+5V", "", "passive"),
        ("12", "/REST", "", "passive"),
        ("14", "/WORK", "", "passive"),
    ];
    let transistor = [
        ("1", "/GATE", "G", "input"),
        ("2", "GND", "S", "passive"),
        ("3", "/COIL", "D", "passive"),
    ];
    let mut t = Table::new(&[
        plug("5V"),
        part("Potentiometer_THT:Potentiometer", "RV1", "10k", &knob),
        resistor("R1", "10k", "+5V", "/REF"),
        resistor("R2", "10k", "/REF", "GND"),
        chip(
            "U1",
            "LM393",
            "Package_SO:SOIC-8",
            &["/GATE", "/REF", "/SET", "GND", "GND", "GND", "/N", "+5V"],
        ),
        resistor("R3", "10k", "+5V", "/GATE"),
        part("Package_TO_SOT_SMD:SOT-23", "Q1", "AO3400", &transistor),
        part("Relay_THT:Relay_SPDT", "K1", "5V", &relay),
        resistor("R4", "1k", "/REST", "GND"),
        resistor("R5", "1k", "/WORK", "GND"),
    ]);
    let knob = t.hand(Touch::Knob);
    t.live.set(knob, 0.3);
    t.run(0.1);
    close(t.volts("/SET"), 1.5, 0.01);
    assert!(t.volts("/REST") > 4.9 && t.volts("/WORK") < 0.1);
    t.live.set(knob, 0.8);
    t.run(0.004);
    assert!(t.volts("/COIL") < 0.2 && t.volts("/WORK") < 0.1, "it needs 5 ms");
    t.run(0.1);
    assert!(t.volts("/REST") < 0.1 && t.volts("/WORK") > 4.9);
}

/// Names of makers say nothing about a switch, but what it is joined to does.
#[test]
fn a_switch_that_a_chip_looks_at_is_a_button() {
    let switch = |a: &str, b: &str| {
        let part = two("Button_Switch_SMD:4X", "SW1", "1825", a, b);
        let table = Table::new(&[
            plug("5V"),
            part,
            resistor("R1", "10k", "/IN", "GND"),
            two("Connector_JST:JST_XH", "J2", "Fan", "/OUT", "GND"),
            chip("U1", "ATtiny85", "Package_SO:SOIC-8", &["/IN", "", "", "GND", "", "", "", "+5V"]),
        ]);
        let hands = table.live.hands();
        let hand = hands.iter().find(|h| h.part == Some(1)).unwrap();
        (hand.touch, hand.value)
    };
    assert_eq!(switch("+5V", "/IN"), (Touch::Button, 0.0));
    // Power goes through this one.
    assert_eq!(switch("+5V", "/OUT"), (Touch::Switch, 1.0));
}
