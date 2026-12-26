//! Motors on boards that run, against what follows from their figures.

mod common;
#[path = "common/table.rs"]
mod table;

use common::{part, two};
use ecad_bench::{Drive, Sort, Told, Touch, Turning};
use table::{Table, close, period, plug, resistor};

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

fn header(name: &str, value: &str, nets: &[&str]) -> String {
    let numbers: Vec<String> = (1..=nets.len()).map(|k| k.to_string()).collect();
    let pads: Vec<_> = numbers.iter().zip(nets).map(|(k, n)| (k.as_str(), *n, "", "passive")).collect();
    part("Connector_PinHeader_2.54mm:PinHeader", name, value, &pads)
}

/// A knob between 5 V and ground.
fn knob(name: &str, net: &str) -> String {
    let pads = [("1", "GND", "1", "passive"), ("2", net, "2", "passive"), ("3", "+5V", "3", "passive")];
    part("Potentiometer_THT:Potentiometer", name, "1k", &pads)
}

fn logic_plug() -> String {
    two("Connector_BarrelJack:BarrelJack", "J2", "5V", "+5V", "GND")
}

impl Table {
    fn turn(&mut self, to: &[u8], seconds: f64) {
        let is_knob = |h: &ecad_bench::Hand| h.touch == Touch::Knob;
        let all: Vec<usize> = (0..).zip(self.live.hands()).filter(|h| is_knob(&h.1)).map(|h| h.0).collect();
        assert_eq!(all.len(), to.len());
        for (hand, to) in all.into_iter().zip(to) {
            self.live.set(hand, f64::from(*to));
        }
        self.run(seconds);
    }

    fn motor(&self) -> Turning {
        let all = self.live.motors();
        assert_eq!(all.len(), 1, "{all:?}");
        all[0].clone()
    }

    fn feel(&mut self, name: &str, value: f64) {
        let at = self.live.feels().iter().position(|f| f.1.name == name).unwrap();
        self.live.feel(at, value);
    }
}

const DRV8833: &str = "1 ~{SLEEP}=+5V,2 AOUT1=/A,3 AISEN=GND,4 AOUT2=/B,5 BOUT2=/D,6 BISEN=GND,7 BOUT1=/C,\
    9 BIN1=/Z,10 BIN2=/W,13 GND=GND,12 VM=+12V,16 AIN1=/X,15 AIN2=/Y";

fn close_by(is: f64, wanted: f64, by: f64) {
    assert!((is - wanted).abs() <= by, "{is} instead of {wanted}");
}

/// A usual motor for 12 V: 1.8 A when it stands, so 6.67 Ω, and 200 turns a minute without a load.
#[test]
fn a_plain_motor_comes_to_speed_and_slows_down_with_a_load() {
    let mut t = Table::new(&[
        plug("12V"), logic_plug(), chip("U1", "DRV8833PW", DRV8833), header("J3", "Conn_01x02", &["/A", "/B"]),
        knob("RV1", "/X"), knob("RV2", "/Y"),
    ]);
    t.turn(&[0, 0], 0.01);
    assert_eq!((t.motor().sort, t.motor().speed), (Sort::Plain, 0.0));
    let (ohms, bridge) = (12.0 / 1.8, 0.36);
    // 30 ms by its own figures, and the bridge resists as well.
    let speed_at = |volts: f64, amps: f64| 200.0 * (volts - amps * (ohms + bridge)) / (12.0 - 0.08 * 12.0);
    let free = speed_at(12.0, 0.08 * 1.8);
    let slow = 0.03 * (ohms + bridge) / ohms;
    t.turn(&[1, 0], slow - 5e-4);
    t.run(1e-3);
    close(t.motor().speed, free * (1.0 - (-1.0_f64).exp()), 0.03);
    t.run(0.3);
    t.run(0.02);
    close(t.motor().speed, free, 0.01);
    close(t.motor().amps, 0.08 * 1.8, 0.02);
    // Half of the most that it can move.
    t.feel("load", 50.0);
    t.run(0.3);
    t.run(0.02);
    close(t.motor().speed, speed_at(t.volts("+12V"), 0.58 * 1.8), 0.01);
    close(t.motor().amps, 0.58 * 1.8, 0.01);
    // More than it can move.
    t.feel("load", 120.0);
    t.run(0.3);
    t.run(0.02);
    assert!(t.motor().is_stuck && t.motor().speed == 0.0, "{:?}", t.motor());
    close(t.motor().amps, t.volts("+12V") / (ohms + bridge), 0.02);
    // The other way, with what somebody read off its label.
    t.feel("load", 0.0);
    t.feel("made for", 6.0);
    t.feel("top speed", 3000.0);
    t.turn(&[0, 1], 0.3);
    t.run(0.02);
    close(t.motor().speed, -3000.0 * 12.0 / 6.0, 0.06);
    // Pulled out.
    let hands = t.live.hands();
    let own = hands.iter().rposition(|h| h.touch == Touch::Plug && h.part == Some(t.motor().part)).unwrap();
    t.live.set(own, 0.0);
    t.run(1.0);
    t.run(0.02);
    assert!(t.motor().speed == 0.0 && t.motor().amps < 1e-3, "{:?}", t.motor());
}

/// Four steps bring the field once around, and the rotor of one with 200 steps a 50th of a turn on.
#[test]
fn a_stepper_goes_step_by_step_and_loses_some_with_too_much_load() {
    let mut t = Table::new(&[
        plug("12V"), logic_plug(), chip("U1", "DRV8833PW", DRV8833),
        header("J3", "Conn_01x04", &["/A", "/B", "/C", "/D"]),
        knob("RV1", "/X"), knob("RV2", "/Y"), knob("RV3", "/Z"), knob("RV4", "/W"),
    ]);
    const STEPS: [[u8; 4]; 4] = [[1, 0, 1, 0], [0, 1, 1, 0], [0, 1, 0, 1], [1, 0, 0, 1]];
    t.turn(&STEPS[0], 0.1);
    assert_eq!(t.motor().sort, Sort::Stepper);
    let start = t.motor().turns;
    let walk = |t: &mut Table, count: usize| {
        for k in 1..=count {
            t.turn(&STEPS[k % 4], 0.01);
        }
        t.run(0.05);
    };
    walk(&mut t, 40);
    let gone = (t.motor().turns - start) * 200.0;
    close_by(gone.abs(), 40.0, 0.1);
    assert_eq!(t.motor().lost, 0);
    // Both coils carry what 30 Ω and the bridge let through.
    close(t.motor().amps, 12.0 / 30.36, 0.02);
    // Beyond what it can move, the field goes on alone.
    t.feel("load", 110.0);
    let before = t.motor().turns;
    walk(&mut t, 40);
    close_by((t.motor().turns - before) * 200.0, 0.0, 2.0);
    close_by(f64::from(t.motor().lost), 40.0, 4.0);
}

/// The little one with gears, whose coils a ULN2003 pulls down one after the other.
#[test]
fn a_stepper_with_five_wires_turns_as_well() {
    let mut t = Table::new(&[
        logic_plug(),
        chip("U1", "ULN2003A", "1 I1=/X,2 I2=/Y,3 I3=/Z,4 I4=/W,8 GND=GND,9 COM=+5V,13 O4=/D,14 O3=/C,15 O2=/B,16 O1=/A"),
        header("J3", "28BYJ-48", &["/A", "/B", "/C", "/D", "+5V"]),
        knob("RV1", "/X"), knob("RV2", "/Y"), knob("RV3", "/Z"), knob("RV4", "/W"),
    ]);
    let step = |k: usize| [0, 1, 2, 3].map(|n| u8::from(n == k % 4));
    t.turn(&step(0), 0.1);
    let start = t.motor().turns;
    for k in 1..=40 {
        t.turn(&step(k), 0.01);
    }
    t.run(0.05);
    close_by((t.motor().turns - start) * 2048.0, 40.0, 0.2);
    // 50 Ω, and 0.9 V stay at the transistor.
    close(t.motor().amps, 4.1 / 50.0, 0.05);
}

/// Three half bridges that take turns pull the rotor along.
#[test]
fn a_motor_with_three_phases_follows_its_field() {
    let half = |name: &str, input: &str, out: &str| {
        chip(name, "BTN8982TA", &format!("1 GND=GND,2 IN={input},3 INH=+5V,4 OUT={out},7 VS=+12V"))
    };
    let mut t = Table::new(&[
        plug("12V"), logic_plug(), half("U1", "/X", "/A"), half("U2", "/Y", "/B"), half("U3", "/Z", "/C"),
        header("J3", "Conn_01x03", &["/A", "/B", "/C"]),
        knob("RV1", "/X"), knob("RV2", "/Y"), knob("RV3", "/Z"),
    ]);
    const FIELD: [[u8; 3]; 6] = [[1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 1, 1], [0, 0, 1], [1, 0, 1]];
    t.turn(&FIELD[0], 0.2);
    assert_eq!(t.motor().sort, Sort::Phases);
    let start = t.motor().turns;
    for k in 1..=42 {
        t.turn(&FIELD[k % 6], 0.02);
    }
    t.run(0.1);
    // Seven pairs of poles, so seven times around for one turn.
    close_by((t.motor().turns - start).abs(), 1.0, 0.02);
}

/// It tells its turns with two pulses each, and slows down when it is told to.
#[test]
fn a_fan_tells_how_fast_it_runs() {
    let fan = part("Connector:FanPinHeader_1x04", "M1", "Fan_4pin", &[
        ("1", "GND", "-", "passive"), ("2", "+12V", "+", "passive"), ("3", "/T", "Tacho", "passive"),
        ("4", "/P", "PWM", "input"),
    ]);
    let mut t = Table::new(&[
        plug("12V"), logic_plug(), fan, resistor("R1", "10k", "/T", "+5V"), knob("RV1", "/P"),
    ]);
    t.turn(&[1], 3.0);
    assert_eq!(t.motor().sort, Sort::Fan);
    let [rises, _] = t.edges("/T", 2.5, 0.2);
    close(t.motor().speed, 2500.0, 0.03);
    close(1.0 / period(&rises), 2.0 * t.motor().speed / 60.0, 0.01);
    close(t.motor().amps, 0.15, 0.05);
    t.turn(&[0], 6.0);
    t.run(0.1);
    assert!(t.motor().speed < 300.0, "{:?}", t.motor());
}

/// Pulses of 1.5 ms are a bit more than the middle, and those of 2.4 ms the end.
#[test]
fn a_plug_becomes_a_servo_once_it_gets_its_pulses() {
    let mut t = Table::new(&[
        logic_plug(),
        chip("U1", "PIC16F18446", "1 VDD=+5V,20 VSS=GND,2 RA5=/S"),
        header("J3", "Conn_01x03", &["/S", "+5V", "GND"]),
    ]);
    t.run(0.1);
    assert!(t.live.motors().is_empty());
    let own = |t: &Table| t.live.marks().iter().filter(|m| m.says.contains("0.544")).count();
    assert_eq!(own(&t), 0);
    let blinks = |high: f64| Told::Blinks { hertz: 50.0, high };
    t.live.tell(0, blinks(0.075));
    t.run(0.3);
    close_by(t.motor().turns * 360.0, 180.0 * (1.5 - 0.544) / 1.856, 0.5);
    assert_eq!((t.motor().sort, own(&t)), (Sort::Servo, 1));
    t.live.tell(0, blinks(0.12));
    t.run(0.4);
    close_by(t.motor().turns * 360.0, 180.0, 0.5);
    t.live.tell(0, Told::Is(Drive::Low));
    t.run(0.3);
    close_by(t.motor().turns * 360.0, 180.0, 0.5);
}

/// The kick of a coil has to go somewhere, and an L298 has nothing for it.
#[test]
fn a_bridge_without_diodes_is_told_of() {
    let l298 = "1 SENSE_A=GND,2 OUT1=/A,3 OUT2=/B,4 Vs=+12V,5 IN1=/X,6 EnA=+5V,7 IN2=/Y,8 GND=GND,9 Vss=+5V,15 SENSE_B=GND";
    let diode = |name: &str, k: &str, a: &str| two("Diode_SMD:D_SMA", name, "SS34", k, a);
    let bare = [
        plug("12V"), logic_plug(), chip("U1", "L298N", l298), header("J3", "Conn_01x02", &["/A", "/B"]),
        knob("RV1", "/X"), knob("RV2", "/Y"),
    ];
    let caught = [
        diode("D1", "+12V", "/A"), diode("D2", "+12V", "/B"), diode("D3", "/A", "GND"), diode("D4", "/B", "GND"),
    ];
    assert_eq!(Table::new(&bare).live.warnings().len(), 1);
    let mut t = Table::new(&[&bare[..], &caught[..]].concat());
    assert!(t.live.warnings().is_empty(), "{:?}", t.live.warnings());
    t.turn(&[1, 0], 0.3);
    t.turn(&[0, 0], 1e-3);
    assert!((-1.0..13.0).contains(&t.volts("/A")), "{}", t.volts("/A"));
}

/// 0.8 V at its reference and 0.1 Ω at its senses make 1 A, with 0.8 V / (8 x 0.1 Ω).
const A4988: &str = "3 DIR=+5V,4 OUT2A=/C,5 OUT1A=/A,7 VREF=/R,9 MS1=MODE,10 MS2=MODE,11 MS3=MODE,12 ~{RESET}=+5V,\
    14 ~{SLEEP}=+5V,15 VDD=+5V,16 STEP=/S,18 GND=GND,2 ~{ENABLE}=GND,21 OUT1B=/B,22 VBB1=+12V,23 SENSE1=/P,\
    24 OUT2B=/D,27 SENSE2=/Q,28 VBB2=+12V";

fn stepper(mode: &str) -> Table {
    Table::new(&[
        plug("12V"), logic_plug(), chip("U1", "A4988", &A4988.replace("MODE", mode)),
        chip("U2", "PIC16F18446", "1 VDD=+5V,20 VSS=GND,2 RA5=/S"),
        header("J3", "Conn_01x04", &["/A", "/B", "/C", "/D"]),
        resistor("R1", "0.1", "/P", "GND"), resistor("R2", "0.1", "/Q", "GND"),
        resistor("R3", "4.2k", "/R", "+5V"), resistor("R4", "800", "/R", "GND"),
    ])
}

/// The current in its coils follows the reference, and the motor its pulses, up to where it can't.
#[test]
fn a_driver_steps_with_its_pulses_and_holds_the_current() {
    let mut t = stepper("GND");
    t.run(0.1);
    assert_eq!((t.motor().sort, t.motor().lost), (Sort::Stepper, 0));
    // Between two coils, each has 71 % of it.
    close(t.motor().amps, std::f64::consts::FRAC_1_SQRT_2, 0.02);
    t.live.tell(0, Told::Blinks { hertz: 400.0, high: 0.5 });
    t.run(0.5);
    t.run(0.1);
    close(t.motor().speed.abs(), 120.0, 0.01);
    assert_eq!(t.motor().lost, 0);
    // As fast with sixteenths of a step.
    let mut t = stepper("+5V");
    t.run(0.05);
    t.live.tell(0, Told::Blinks { hertz: 6400.0, high: 0.5 });
    t.run(0.5);
    t.run(0.1);
    close(t.motor().speed.abs(), 120.0, 0.01);
    assert_eq!(t.motor().lost, 0);
    // None starts at 100 turns a second.
    let mut t = stepper("GND");
    t.run(0.05);
    t.live.tell(0, Told::Blinks { hertz: 20_000.0, high: 0.5 });
    t.run(0.3);
    t.run(0.05);
    assert!(t.motor().speed.abs() < 300.0, "{:?}", t.motor());
}
