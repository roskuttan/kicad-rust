//! Drivers, lines, isolators and level converters on boards that run, against their data sheets.

mod common;
#[path = "common/table.rs"]
mod table;

use common::{part, two};
use ecad_bench::Touch;
use table::{Table, capacitor, close, plug, resistor};

/// A chip by its pins, as `1 VM=+12V`.
fn chip(name: &str, value: &str, pins: &str) -> String {
    let pads: Vec<_> = pins
        .split(',')
        .map(|p| {
            let (number, rest) = p.trim().split_once(' ').unwrap();
            let (pin, net) = rest.split_once('=').unwrap();
            let is_supply = net.starts_with('+') || net == "GND";
            (number, net, pin, if is_supply { "power_in" } else { "bidirectional" })
        })
        .collect();
    part("Package_SO:SOIC", name, value, &pads)
}

/// A knob between a supply and ground, to turn a net high and low.
fn knob(name: &str, net: &str, supply: &str) -> String {
    let pads =
        [("1", "GND", "1", "passive"), ("2", net, "2", "passive"), ("3", supply, "3", "passive")];
    part("Potentiometer_THT:Potentiometer", name, "1k", &pads)
}

fn other_plug(volts: &str) -> String {
    two("Connector_BarrelJack:BarrelJack", "J2", volts, &format!("+{volts}"), "GND")
}

impl Table {
    /// Turns knobs all the way, in the order of the parts, and waits.
    fn turn(&mut self, to: &[u8], seconds: f64) {
        let is_knob = |h: &ecad_bench::Hand| h.touch == Touch::Knob;
        let all: Vec<usize> = (0..).zip(self.live.hands()).filter(|h| is_knob(&h.1)).map(|h| h.0).collect();
        assert_eq!(all.len(), to.len());
        for (hand, to) in all.into_iter().zip(to) {
            self.live.set(hand, f64::from(*to));
        }
        self.run(seconds);
    }

    fn between(&self, a: &str, b: &str) -> f64 {
        self.volts(a) - self.volts(b)
    }
}

fn near(is: f64, wanted: f64, by: f64) {
    assert!((is - wanted).abs() < by, "{is} instead of {wanted}");
}

/// Two inputs turn a motor forwards and backwards, stop it, and let it go.
#[test]
fn bridges_turn_a_motor_both_ways() {
    let motor = resistor("R1", "12", "/A", "/B");
    let boards = [
        // What is lost of the 12 V at 1 A or so, by the data sheets.
        (0.4, chip("U1", "DRV8833PW",
            "1 ~{SLEEP}=+5V,2 AOUT1=/A,3 AISEN=GND,4 AOUT2=/B,13 GND=GND,12 VM=+12V,16 AIN1=/X,15 AIN2=/Y")),
        (2.15, chip("U1", "L298N",
            "1 SENSE_A=GND,2 OUT1=/A,3 OUT2=/B,4 Vs=+12V,5 IN1=/X,6 EnA=+5V,7 IN2=/Y,8 GND=GND,9 Vss=+5V,15 SENSE_B=GND")),
        (0.5, chip("U1", "TB6612FNG",
            "1 AO1=/A,3 PGND1=GND,5 AO2=/B,13 VM2=+12V,18 GND=GND,19 STBY=+5V,20 VCC=+5V,21 AIN1=/X,22 AIN2=/Y,23 PWMA=+5V,24 VM1=+12V")),
        (2.8, chip("U1", "L293D",
            "1 EN1,2=+5V,2 1A=/X,3 1Y=/A,4 GND=GND,6 2Y=/B,7 2A=/Y,8 VCC2=+12V,16 VCC1=+5V".replace("EN1,2", "EN1").as_str())),
    ];
    for (k, (lost, bridge)) in boards.into_iter().enumerate() {
        let mut t = Table::new(&[
            plug("12V"), other_plug("5V"), bridge, motor.clone(),
            knob("RV1", "/X", "+5V"), knob("RV2", "/Y", "+5V"),
        ]);
        for (x, y, wanted) in [(1, 0, 1.0), (0, 1, -1.0), (1, 1, 0.0), (1, 0, 1.0), (0, 0, 0.0)] {
            t.turn(&[x, y], 2e-3);
            near(t.between("/A", "/B"), wanted * (12.0 - lost), if wanted == 0.0 { 0.05 } else { 0.25 });
            assert!(t.live.warnings().is_empty(), "{k}: {:?}", t.live.warnings());
        }
    }
}

/// A ULN2003A pulls 100 mA with 0.9 V left, and does nothing without its input.
#[test]
fn a_row_of_transistors_pulls_down() {
    let mut t = Table::new(&[
        plug("12V"), other_plug("5V"),
        chip("U1", "ULN2003A", "1 I1=/X,2 I2=/Y,8 GND=GND,9 COM=+12V,15 O2=/Q,16 O1=/P"),
        resistor("R1", "110", "+12V", "/P"), resistor("R2", "10k", "+12V", "/Q"),
        knob("RV1", "/X", "+5V"), knob("RV2", "/Y", "+5V"),
    ]);
    t.turn(&[1, 0], 1e-3);
    near(t.volts("/P"), 0.9, 0.08);
    near(t.volts("/Q"), 12.0, 0.1);
    t.turn(&[0, 1], 1e-3);
    near(t.volts("/P"), 12.0, 0.1);
    assert!(t.volts("/Q") < 0.8);
}

/// Two chips at the ends of a pair of wires talk both ways.
#[test]
fn rs485_goes_both_ways() {
    let mut t = Table::new(&[
        plug("5V"),
        chip("U1", "MAX485", "1 RO=/R1,2 ~{RE}=/E,3 DE=/E,4 DI=/X,5 GND=GND,6 A=/A,7 B=/B,8 VCC=+5V"),
        chip("U2", "SN65HVD72", "1 R=/R2,2 ~{RE}=/F,3 DE=/F,4 D=/Y,5 GND=GND,6 A=/A,7 B=/B,8 VCC=+5V"),
        resistor("R1", "120", "/A", "/B"), resistor("R2", "120", "/A", "/B"),
        resistor("R3", "10k", "/R1", "+5V"), resistor("R4", "10k", "/R2", "+5V"),
        knob("RV1", "/E", "+5V"), knob("RV2", "/X", "+5V"), knob("RV3", "/F", "+5V"), knob("RV4", "/Y", "+5V"),
    ]);
    for x in [1, 0, 1] {
        let high = f64::from(x);
        t.turn(&[1, x, 0, 0], 1e-4);
        near(t.volts("/R2"), 5.0 * high, 0.4);
        // Its data sheet promises 1.5 V at least with 54 Ω.
        assert!((1.5..3.5).contains(&t.between("/A", "/B").abs()));
        t.turn(&[0, 1 - x, 1, x], 1e-4);
        near(t.volts("/R1"), 5.0 * high, 0.4);
    }
}

/// One that pulls wins over one that rests: 2 V between the wires, else both at 2.5 V.
#[test]
fn can_nodes_hear_each_other() {
    let node = |name: &str, n: u8| {
        let pins = format!("1 TXD=/T{n},2 GND=GND,3 VCC=+5V,4 RXD=/R{n},6 CANL=/L,7 CANH=/H,8 S=GND");
        chip(name, "TJA1051T", &pins)
    };
    let mut t = Table::new(&[
        plug("5V"), node("U1", 1), node("U2", 2),
        resistor("R1", "120", "/H", "/L"), resistor("R2", "120", "/H", "/L"),
        resistor("R3", "100k", "/R1", "GND"), resistor("R4", "100k", "/R2", "GND"),
        knob("RV1", "/T1", "+5V"), knob("RV2", "/T2", "+5V"),
    ]);
    for (a, b) in [(1, 1), (0, 1), (1, 1), (1, 0), (0, 0), (1, 1)] {
        t.turn(&[a, b], 5e-5);
        let is_rest = a == 1 && b == 1;
        for heard in ["/R1", "/R2"] {
            near(t.volts(heard), if is_rest { 5.0 } else { 0.0 }, 0.4);
        }
        near((t.volts("/H") + t.volts("/L")) / 2.0, 2.5, 0.2);
        let pull = t.between("/H", "/L");
        match (a, b) {
            (1, 1) => near(pull, 0.0, 0.05),
            (0, 0) => assert!((2.0..3.2).contains(&pull)),
            _ => near(pull, 2.0, 0.2),
        }
    }
}

/// A MAX232 makes 8 V to both sides out of 5 V, and turns everything around.
#[test]
fn rs232_has_its_own_voltages() {
    let mut t = Table::new(&[
        plug("5V"),
        chip("U1", "MAX232", "1 C1+=/C1P,2 VS+=/VP,3 C1-=/C1M,4 C2+=/C2P,5 C2-=/C2M,6 VS-=/VM,11 T1IN=/X,12 R1OUT=/R,13 R1IN=/L,14 T1OUT=/L,15 GND=GND,16 VCC=+5V"),
        capacitor("C1", "1uF", "/VP"), capacitor("C2", "1uF", "/VM"),
        two("Capacitor_SMD:C_0603", "C3", "1uF", "/C1P", "/C1M"),
        two("Capacitor_SMD:C_0603", "C4", "1uF", "/C2P", "/C2M"),
        resistor("R1", "100k", "/R", "GND"),
        knob("RV1", "/X", "+5V"),
    ]);
    t.turn(&[1], 5e-3);
    near(t.volts("/L"), -8.0, 0.5);
    near(t.volts("/R"), 5.0, 0.3);
    t.turn(&[0], 5e-3);
    near(t.volts("/L"), 8.0, 0.5);
    near(t.volts("/R"), 0.0, 0.3);
}

/// The transistor of a PC817 lets through about 1.3 times what its light gets at 5 mA, and is a
/// switch when less is asked of it.
#[test]
fn light_goes_through_an_optocoupler() {
    let of = |load: &str| {
        let mut t = Table::new(&[
            plug("5V"), other_plug("12V"),
            resistor("R1", "760", "+5V", "/A"),
            chip("U1", "PC817", "1 =/A,2 =/K,3 =/E,4 =+12V"),
            resistor("R2", load, "/E", "GND"),
            knob("RV1", "/K", "+5V"),
        ]);
        t.turn(&[1], 1e-3);
        near(t.volts("/E"), 0.0, 0.05);
        t.turn(&[0], 1e-3);
        near(t.between("/A", "/K"), 1.18, 0.06);
        t.volts("/E")
    };
    close(of("100") / 100.0, 1.3 * 0.005, 0.15);
    near(of("4.7k"), 11.8, 0.2);
}

/// 6N137: light pulls its output low, and the other side may have a ground of its own.
#[test]
fn fast_optocouplers_and_gate_drivers_follow_their_light() {
    let mut t = Table::new(&[
        plug("5V"), other_plug("15V"),
        resistor("R1", "330", "+5V", "/A"),
        chip("U1", "6N137", "1 NC=,2 A=/A,3 C=/K,5 GND=GND,6 VO=/O,7 EN=,8 VCC=+5V"),
        resistor("R2", "1k", "+5V", "/O"),
        resistor("R3", "330", "+5V", "/A2"),
        chip("U2", "TLP250", "1 NC=,2 A=/A2,3 C=/K,5 VEE=GND,6 VO=/G,7 VO=/G,8 VCC=+15V"),
        resistor("R4", "10k", "/G", "GND"),
        knob("RV1", "/K", "+5V"),
    ]);
    for (off, high, gate) in [(1, 5.0, 0.0), (0, 0.15, 15.0), (1, 5.0, 0.0)] {
        t.turn(&[off], 1e-4);
        near(t.volts("/O"), high, 0.15);
        near(t.volts("/G"), gate, 0.1);
    }
}

/// A triac that was lit goes on without light for as long as there is a current.
#[test]
fn a_triac_stays_on_until_its_current_ends() {
    let mut t = Table::new(&[
        plug("5V"), other_plug("12V"),
        resistor("R1", "270", "+5V", "/A"),
        chip("U1", "MOC3021", "1 =/A,2 =/K,3 NC=,4 =/M,5 NC=,6 =/P"),
        resistor("R2", "120", "+12V", "/P"), resistor("R3", "10", "/M", "GND"),
        two("Button_Switch_THT:SW_PUSH", "SW1", "Push", "/P", "GND"),
        knob("RV1", "/K", "+5V"),
    ]);
    t.turn(&[1], 1e-3);
    near(t.volts("/M"), 0.0, 0.01);
    t.turn(&[0], 1e-3);
    assert!(t.volts("/M") > 0.7, "{}", t.volts("/M"));
    t.turn(&[1], 1e-3);
    assert!(t.volts("/M") > 0.7, "it stays on");
    let button = t.hand(Touch::Button);
    t.live.set(button, 1.0);
    t.run(1e-2);
    t.live.set(button, 0.0);
    t.run(1e-2);
    near(t.volts("/M"), 0.0, 0.01);
}

/// A bus at 3.3 V and one at 5 V hear each other through four kinds of chips.
#[test]
fn two_buses_are_joined_at_different_voltages() {
    let chips = [
        chip("U1", "PCA9306", "1 GND=GND,2 VREF1=+3.3V,3 SCL1=/A,4 SDA1=/A2,5 SDA2=/B2,6 SCL2=/B,7 VREF2=/V,8 EN=/V"),
        chip("U1", "TXS0102DCT", "1 B2=/B2,2 GND=GND,3 VCCA=+3.3V,4 A2=/A2,5 A1=/A,6 OE=+3.3V,7 VCCB=+5V,8 B1=/B"),
        chip("U1", "PCA9517", "1 VCCA=+3.3V,2 SCLA=/A,3 SDAA=/A2,4 GND=GND,5 EN=+3.3V,6 SDAB=/B2,7 SCLB=/B,8 VCCB=+5V"),
        chip("U1", "ISO1540", "1 VCC1=+3.3V,2 SDA1=/A2,3 SCL1=/A,4 GND1=GND,5 GND2=GND,6 SCL2=/B,7 SDA2=/B2,8 VCC2=+5V"),
    ];
    let pull = |name: &str, net: &str, gate: &str| {
        part("Package_TO_SOT_SMD:SOT-23", name, "2N7002", &[
            ("1", gate, "G", "input"), ("2", "GND", "S", "passive"), ("3", net, "D", "passive"),
        ])
    };
    for (k, shifter) in chips.into_iter().enumerate() {
        let mut t = Table::new(&[
            plug("5V"), two("Connector_BarrelJack:BarrelJack", "J2", "3.3V", "+3.3V", "GND"), shifter,
            resistor("R1", "4.7k", "+3.3V", "/A"), resistor("R2", "4.7k", "+5V", "/B"),
            resistor("R3", "4.7k", "+3.3V", "/A2"), resistor("R4", "4.7k", "+5V", "/B2"),
            resistor("R5", "200k", "+5V", "/V"),
            pull("Q1", "/A", "/X"), pull("Q2", "/B", "/Y"),
            knob("RV1", "/X", "+5V"), knob("RV2", "/Y", "+5V"),
        ]);
        for (x, y) in [(0, 0), (1, 0), (0, 0), (0, 1), (0, 0), (1, 1), (0, 1), (0, 0)] {
            t.turn(&[x, y], 1e-4);
            let (a, b) = (t.volts("/A"), t.volts("/B"));
            match x + y {
                0 => assert!(a > 3.2 && b > 4.9 && a < 3.6, "{k}: {a} V and {b} V at rest"),
                _ => assert!(a < 0.9 && b < 0.9, "{k}: {a} V and {b} V with {x} {y}"),
            }
        }
    }
}

/// The gate of the upper transistor gets its voltage from a capacitor that rides on the output.
#[test]
fn a_gate_driver_lifts_itself() {
    let gate = |name: &str, gate: &str, source: &str, drain: &str| {
        part("Package_TO_SOT_THT:TO-220", name, "IRF540N", &[
            ("1", gate, "G", "input"), ("2", drain, "D", "passive"), ("3", source, "S", "passive"),
        ])
    };
    let mut t = Table::new(&[
        plug("12V"), other_plug("5V"),
        chip("U1", "IR2104", "1 VCC=+12V,2 IN=/X,3 ~{SD}=+5V,4 COM=GND,5 LO=/LO,6 VS=/SW,7 HO=/HO,8 VB=/VB"),
        two("Diode_SMD:D_SMA", "D1", "UF4007", "/VB", "+12V"),
        two("Capacitor_SMD:C_0805", "C1", "1uF", "/VB", "/SW"),
        gate("Q1", "/HO", "/SW", "+12V"), gate("Q2", "/LO", "GND", "/SW"),
        resistor("R1", "100", "/SW", "GND"),
        knob("RV1", "/X", "+5V"),
    ]);
    t.turn(&[0], 1e-3);
    near(t.volts("/SW"), 0.0, 0.05);
    near(t.volts("/LO"), 12.0, 0.2);
    t.turn(&[1], 1e-4);
    near(t.volts("/SW"), 12.0, 0.2);
    assert!(t.between("/HO", "/SW") > 10.0, "{}", t.between("/HO", "/SW"));
    near(t.volts("/LO"), 0.0, 0.05);
}
