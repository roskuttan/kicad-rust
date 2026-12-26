//! Boards that run, against formulas and figures of data sheets.

mod common;

use common::{part, two};
use ecad_bench::{Doing, Drive, Likeness, Told, Touch, read_firmware};

#[path = "common/table.rs"]
mod table;
use table::{Table, capacitor, close, period, plug, resistor};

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

/// A program for an ATmega328P, as an assembler writes it. A lamp at PB5 shines while PD2 is low. PB1
/// changes every 1 ms, and PD6 is high for 100 of 256 ticks of a 64th of the clock. For each byte at
/// its serial port it answers with the upper eight bits of the voltage at PC0.
const PROGRAM: &str = include_str!("data/avr.hex");

/// An ATmega328P in a DIP, as many people solder it.
fn arduino(more: &[String]) -> Table {
    let mut nets = vec![""; 28];
    nets[0] = "/RESET";
    nets[1] = "/RX";
    nets[2] = "/TX";
    nets[3] = "/BUTTON";
    (nets[6], nets[7], nets[19], nets[21]) = ("+5V", "GND", "+5V", "GND");
    (nets[8], nets[9], nets[11]) = ("/X1", "/X2", "/DIM");
    (nets[14], nets[18], nets[22]) = ("/WAVE", "/LAMP", "/TURN");
    (nets[26], nets[27]) = ("/SDA", "/SCL");
    let names = [
        "PC6/~{RESET}", "PD0", "PD1", "PD2", "PD3", "PD4", "VCC", "GND", "PB6/XTAL1", "PB7/XTAL2",
        "PD5", "PD6", "PD7", "PB0", "PB1", "PB2", "PB3", "PB4", "PB5", "AVCC", "AREF", "GND", "PC0",
        "PC1", "PC2", "PC3", "PC4", "PC5",
    ];
    let numbers: Vec<String> = (1..=28).map(|n| n.to_string()).collect();
    let kind = |net: &str| if matches!(net, "+5V" | "GND") { "power_in" } else { "bidirectional" };
    let pads: Vec<_> = (0..28).map(|i| (&*numbers[i], nets[i], names[i], kind(nets[i]))).collect();
    let dip = "Package_DIP:DIP-28_W7.62mm";
    let mut parts = vec![
        plug("5V"),
        part(dip, "U1", "ATmega328P-PU", &pads),
        two("Crystal:Crystal_HC49-4H_Vertical", "Y1", "16MHz", "/X1", "/X2"),
        capacitor("C1", "100nF", "+5V"),
        resistor("R1", "10k", "+5V", "/RESET"),
        two("Button_Switch_THT:SW_PUSH_6mm", "SW1", "Reset", "/RESET", "GND"),
        two("Button_Switch_THT:SW_PUSH_6mm", "SW2", "Button", "/BUTTON", "GND"),
        resistor("R2", "220", "/LAMP", "/A"),
        two("LED_SMD:LED_0805", "D1", "red", "GND", "/A"),
        resistor("R3", "10k", "/WAVE", "GND"),
        resistor("R4", "10k", "/DIM", "GND"),
        part(
            "Potentiometer_THT:Potentiometer_Bourns_3386P_Vertical",
            "RV1",
            "10k",
            &[
                ("1", "GND", "1", "passive"),
                ("2", "/TURN", "2", "passive"),
                ("3", "+5V", "3", "passive"),
            ],
        ),
    ];
    parts.extend(more.iter().cloned());
    Table::new(&parts)
}

impl Table {
    /// Gives the only processor its program, and waits until it has begun.
    fn load(&mut self) -> u32 {
        let processors = self.live.processors();
        let [p] = &processors[..] else { panic!("{processors:?}") };
        assert_eq!((p.name, p.hertz, p.does.clone()), ("ATmega328P", 16e6, Doing::Nothing));
        let part = p.part;
        self.live.load(part, &read_firmware(PROGRAM.as_bytes()).unwrap()).unwrap();
        part
    }

    fn does(&self) -> Doing {
        self.live.processors()[0].does.clone()
    }
}

#[test]
fn a_processor_runs_its_program() {
    let mut t = arduino(&[]);
    t.load();
    // It waits 65 ms and until its quartz is steady.
    t.run(0.06);
    assert_eq!(t.does(), Doing::Held);
    t.run(0.04);
    assert_eq!(t.does(), Doing::Runs);
    let [up, _] = t.edges("/WAVE", 2.5, 0.05);
    close(period(&up), 2e-3, 1e-6);
    let [up, down] = t.edges("/DIM", 2.5, 0.02);
    close(period(&up), 256.0 * 64.0 / 16e6, 1e-6);
    let high = down.iter().find(|d| **d > up[0]).unwrap() - up[0];
    close(high, 100.0 * 64.0 / 16e6, 1e-5);
}

#[test]
fn a_processor_sees_buttons_and_lights_lamps() {
    let mut t = arduino(&[]);
    t.load();
    t.run(0.1);
    // Its own weak resistor pulls the button up.
    assert!(t.volts("/BUTTON") > 4.9, "{}", t.volts("/BUTTON"));
    assert!(t.live.lights()[0].amps < 1e-6);
    let hands = t.live.hands();
    let buttons: Vec<usize> =
        (0..hands.len()).filter(|&i| hands[i].touch == Touch::Button).collect();
    t.live.set(buttons[1], 1.0);
    t.run(0.01);
    t.run(0.01);
    // 5 V less 1.9 V of a red light over 220 Ω and what the pin resists.
    close(t.live.lights()[0].amps, 3.1 / 244.0, 0.05);
    t.live.set(buttons[1], 0.0);
    t.run(0.01);
    t.run(0.01);
    assert!(t.live.lights()[0].amps < 1e-6);
    // Held in reset, its pins are free.
    t.live.set(buttons[0], 1.0);
    t.run(0.01);
    assert_eq!(t.does(), Doing::Held);
    t.run(0.1);
    assert!(t.volts("/BUTTON") < 1.0, "{}", t.volts("/BUTTON"));
    t.live.set(buttons[0], 0.0);
    t.run(0.1);
    assert_eq!(t.does(), Doing::Runs);
    // Without a supply nothing runs.
    let plug = t.hand(Touch::Plug);
    t.live.set(plug, 0.0);
    t.run(0.5);
    assert_eq!(t.does(), Doing::Held);
}

#[test]
fn a_processor_measures_and_talks() {
    let mut t = arduino(&[]);
    let part = t.load();
    t.run(0.1);
    let knob = t.hand(Touch::Knob);
    for turned in [0.1, 0.5, 0.9] {
        t.live.set(knob, turned);
        t.run(0.001);
        t.live.say(part, b"?");
        t.run(0.002);
        let part_of = t.volts("/TURN") / t.volts("+5V");
        assert_eq!(t.live.said(part), vec![(part_of * 256.0) as u8]);
    }
}

#[test]
fn a_program_for_something_else_is_refused() {
    let mut t = arduino(&[]);
    let part = t.live.processors()[0].part;
    let mut load = |bytes: &[u8]| t.live.load(part, &read_firmware(bytes).unwrap()).unwrap_err();
    assert_eq!(load(b"Hello, this is a letter."), "This file is no program.");
    // An STM32 has its program at 0x0800_0000.
    let other = b":020000040800F2\n:0400000001020304F2\n:00000001FF\n";
    assert!(load(other).contains("another kind"));
    let too_long = [[0x0C, 0x94].repeat(20_000)].concat();
    assert_eq!(load(&too_long), "The program has 40000 bytes, and ATmega328P only holds 32768.");
}

/// A program for an STM32F103: what it does is told in `crates/mcu/tests/stm32.rs`.
const OTHER_PROGRAM: &str = include_str!("../../mcu/tests/stm32.hex");

/// An STM32F103C8 in an LQFP-48, with its pins only known by their numbers.
fn pill(boot: &str, quartz: &str) -> Table {
    let mut nets = [""; 48];
    for (n, net) in [
        (1, "+3.3V"), (2, "/TICK"), (5, "/X1"), (6, "/X2"), (7, "/RESET"), (8, "GND"), (9, "+3.3V"),
        (10, "/DIM"), (14, "/TURN"), (18, "/LAMP"), (23, "GND"), (24, "+3.3V"), (35, "GND"),
        (36, "+3.3V"), (41, "/BUTTON"), (44, "/BOOT"), (47, "GND"), (48, "+3.3V"),
    ] {
        nets[n - 1] = net;
    }
    let numbers: Vec<String> = (1..=48).map(|n| n.to_string()).collect();
    let pads: Vec<_> = (0..48)
        .map(|i| match nets[i] {
            "GND" => (&*numbers[i], "GND", "VSS", "power_in"),
            "+3.3V" => (&*numbers[i], "+3.3V", "VDD", "power_in"),
            net => (&*numbers[i], net, "", "passive"),
        })
        .collect();
    let (left, right) = if quartz.is_empty() { ("", "") } else { ("/X1", "/X2") };
    Table::new(&[
        plug("3.3V"),
        part("Package_QFP:LQFP-48_7x7mm_P0.5mm", "U1", "STM32F103C8T6", &pads),
        two("Crystal:Crystal_HC49-4H_Vertical", "Y1", quartz, left, right),
        capacitor("C1", "100nF", "+3.3V"),
        resistor("R1", "10k", "/BOOT", boot),
        two("Button_Switch_THT:SW_PUSH_6mm", "SW2", "Button", "/BUTTON", "GND"),
        resistor("R2", "220", "/LAMP", "/A"),
        two("LED_SMD:LED_0805", "D1", "red", "GND", "/A"),
        resistor("R3", "10k", "/TICK", "GND"),
        resistor("R4", "10k", "/DIM", "GND"),
        part(
            "Potentiometer_THT:Potentiometer_Bourns_3386P_Vertical",
            "RV1",
            "10k",
            &[
                ("1", "GND", "1", "passive"),
                ("2", "/TURN", "2", "passive"),
                ("3", "+3.3V", "3", "passive"),
            ],
        ),
    ])
}

fn load_other(t: &mut Table) -> u32 {
    let part = t.live.processors()[0].part;
    t.live.load(part, &read_firmware(OTHER_PROGRAM.as_bytes()).unwrap()).unwrap();
    part
}

#[test]
fn an_stm32_runs_its_program() {
    let mut t = pill("GND", "8MHz");
    let part = load_other(&mut t);
    t.run(0.02);
    assert_eq!(t.does(), Doing::Sleeps, "between two interrupts");
    assert_eq!(t.live.processors()[0].hertz, 72e6);
    let [up, down] = t.edges("/DIM", 1.6, 0.02);
    close(period(&up), 1e-3, 1e-6);
    close(down.iter().find(|d| **d > up[0]).unwrap() - up[0], 250e-6, 1e-4);
    let [up, _] = t.edges("/TICK", 1.6, 0.02);
    close(period(&up), 2e-3, 1e-6);

    let knob = t.hand(Touch::Knob);
    for turned in [0.2, 0.8] {
        t.live.set(knob, turned);
        t.run(0.001);
        t.live.say(part, b"?");
        t.run(0.003);
        let part_of = t.volts("/TURN") / t.volts("+3.3V");
        assert_eq!(t.live.said(part), vec![(part_of * 256.0) as u8]);
    }
    assert!(t.live.lights()[0].amps < 1e-6);
    let button = t.hand(Touch::Button);
    t.live.set(button, 1.0);
    t.run(0.02);
    t.run(0.01);
    // 3.3 V less 1.8 V of a red light over 220 Ω and what the pin resists.
    close(t.live.lights()[0].amps, 1.5 / 245.0, 0.1);

    // A write to nowhere ends it.
    t.live.say(part, b"x");
    t.run(0.003);
    let Doing::Lost(why) = t.does() else { panic!("{:?}", t.does()) };
    assert!(why.contains("0x60000000"), "{why}");
}

#[test]
fn an_stm32_without_a_quartz_or_with_a_wrong_jumper() {
    let mut t = pill("GND", "");
    load_other(&mut t);
    t.run(0.03);
    assert_eq!(t.live.processors()[0].hertz, 8e6);
    let mut t = pill("+3.3V", "8MHz");
    load_other(&mut t);
    t.run(0.03);
    assert_eq!(t.does(), Doing::Other);
    let like = |t: &Table| t.live.marks()[0].like;
    assert_eq!(like(&t), Likeness::Not);
    let mut t = pill("GND", "8MHz");
    assert_eq!(like(&t), Likeness::Not, "no program yet");
    load_other(&mut t);
    assert_eq!(like(&t), Likeness::Program);
}

#[path = "../../mcu/tests/flash/mod.rs"]
mod flash;

/// An ESP32-C6 module with its pins only known by their numbers, a lamp at GPIO8 and a button at GPIO9.
fn module() -> Table {
    let numbers: Vec<String> = (1..=29).map(|n| n.to_string()).collect();
    let pads: Vec<_> = (1..=29)
        .zip(&numbers)
        .map(|(n, name)| match n {
            1 | 28 | 29 => (&**name, "GND", "GND", "power_in"),
            2 => (&**name, "+3.3V", "3V3", "power_in"),
            3 => (&**name, "/RESET", "", "passive"),
            10 => (&**name, "/LAMP", "", "passive"),
            15 => (&**name, "/BUTTON", "", "passive"),
            _ => (&**name, "", "", "passive"),
        })
        .collect();
    Table::new(&[
        plug("3.3V"),
        part("RF_Module:ESP32-C6-WROOM-1", "U1", "ESP32-C6-WROOM-1-N8", &pads),
        capacitor("C1", "10uF", "+3.3V"),
        resistor("R1", "10k", "/RESET", "+3.3V"),
        capacitor("C2", "1uF", "/RESET"),
        two("Button_Switch_THT:SW_PUSH_6mm", "SW2", "Button", "/BUTTON", "GND"),
        resistor("R2", "220", "/LAMP", "/A"),
        two("LED_SMD:LED_0805", "D1", "red", "GND", "/A"),
    ])
}

#[test]
fn an_esp32_sleeps_deeply_and_wakes() {
    let mut t = module();
    let part = t.live.processors()[0].part;
    let program = flash::flash_with(&flash::SLEEPER);
    t.live.load(part, &read_firmware(&program).unwrap()).unwrap();
    t.run(0.09);
    assert_eq!(t.does(), Doing::Sleeps);
    t.run(0.09);
    let said = String::from_utf8(t.live.said(part)).unwrap();
    assert!(t.does() == Doing::Runs && said.contains("slept") && said.contains("woke"), "{said}");
}

#[test]
fn an_esp32_runs_its_program() {
    let mut t = module();
    let part = t.live.processors()[0].part;
    t.live.load(part, &read_firmware(&flash::flash()).unwrap()).unwrap();
    // Its reset rises to 0.75 of the supply with 10 kΩ and 1 µF, and then what it says takes its time.
    t.run(0.08);
    assert_eq!((t.does(), t.live.processors()[0].hertz), (Doing::Runs, 40e6));
    let said = String::from_utf8(t.live.said(part)).unwrap();
    assert!(said.contains("SPI_FAST_FLASH_BOOT") && said.contains("runs"), "{said}");
    let [up, down] = t.edges("/LAMP", 1.6, 0.005);
    close(down.iter().find(|d| **d > up[0]).unwrap() - up[0], 100e-6, 0.02);
    t.live.said(part);
    let button = t.hand(Touch::Button);
    t.live.set(button, 1.0);
    t.run(0.01);
    let said = String::from_utf8(t.live.said(part)).unwrap();
    assert!(said.ends_with("0 ") && said.contains("0 0 0 0"), "{said}");
    assert_eq!(t.live.marks()[0].like, Likeness::Program);
}

#[test]
fn an_esp32_with_its_button_held_waits() {
    let mut t = module();
    let button = t.hand(Touch::Button);
    t.live.set(button, 1.0);
    let part = t.live.processors()[0].part;
    t.live.load(part, &read_firmware(&flash::flash()).unwrap()).unwrap();
    t.run(0.06);
    assert_eq!(t.does(), Doing::Waits);
    assert_eq!(t.live.marks()[0].like, Likeness::Not);
}

/// It reads the temperature of an LM75, says it over its serial port, and fills a display with it.
const READER: &str = include_str!("data/devices.hex");

/// A chip on the bus of the ATmega328P.
fn on_the_bus(lib: &str, name: &str, value: &str, pads: &[(&str, &str, &str)]) -> String {
    let pads: Vec<_> = pads.iter().map(|(n, net, pin)| (*n, *net, *pin, "bidirectional")).collect();
    part(lib, name, value, &pads)
}

/// A sensor that is warmed by hand, and a display that shows it, both spoken to by a program.
#[test]
fn a_program_speaks_to_a_sensor_and_a_display() {
    let mut t = arduino(&[
        resistor("R5", "4.7k", "+5V", "/SDA"),
        resistor("R6", "4.7k", "+5V", "/SCL"),
        on_the_bus("Package_SO:SOIC-8", "U2", "LM75", &[
            ("1", "/SDA", "SDA"), ("2", "/SCL", "SCL"), ("3", "/ALARM", "OS"), ("4", "GND", "GND"),
            ("5", "GND", "A2"), ("6", "GND", "A1"), ("7", "GND", "A0"), ("8", "+5V", "+VS"),
        ]),
        on_the_bus("Connector_PinSocket_2.54mm:PinSocket_1x04", "J2", "SSD1306 OLED", &[
            ("1", "GND", "Pin_1"), ("2", "+5V", "Pin_2"), ("3", "/SCL", "Pin_3"), ("4", "/SDA", "Pin_4"),
        ]),
    ]);
    let processor = t.live.processors()[0].part;
    t.live.load(processor, &read_firmware(READER.as_bytes()).unwrap()).unwrap();
    let feels = t.live.feels();
    let [(_, feel)] = &feels[..] else { panic!("{feels:?}") };
    assert_eq!((feel.name, feel.unit), ("Temperature", "°C"));
    assert!(t.live.clashes().is_empty());
    for warm in [25u8, 37] {
        t.live.feel(0, f64::from(warm) + 0.25);
        t.run(0.4);
        assert_eq!(t.live.said(processor).last(), Some(&warm));
        let screens = t.live.screens();
        let [(_, screen)] = &screens[..] else { panic!("one display, not {}", screens.len()) };
        assert_eq!((screen.width, screen.height), (128, 64));
        for (i, dot) in screen.dots.iter().enumerate() {
            let is_lit = warm >> (i / 128 % 8) & 1 == 1;
            assert_eq!(*dot != [0; 3], is_lit, "dot {} in row {}", i % 128, i / 128);
        }
    }
}

/// It measures the voltage of the knob with an ADS1115, gives the same one with an MCP4725, and tells
/// two lamps on a wire: the first is red, the second as green as the knob is high.
const MEASURER: &str = include_str!("data/chips.hex");

/// Voltages of the circuit go through chips and a program and come out in the circuit again.
#[test]
fn chips_measure_and_set_voltages() {
    let lamp = |name: &str, from: &str, to: &str| {
        let pads = [("1", "+5V", "VDD"), ("2", to, "DOUT"), ("3", "GND", "VSS"), ("4", from, "DIN")];
        on_the_bus("LED_SMD:LED_WS2812B_PLCC4_5.0x5.0mm_P3.2mm", name, "WS2812B", &pads)
    };
    let mut t = arduino(&[
        resistor("R5", "4.7k", "+5V", "/SDA"),
        resistor("R6", "4.7k", "+5V", "/SCL"),
        on_the_bus("Package_SO:MSOP-10", "U2", "ADS1115", &[
            ("1", "GND", "ADDR"), ("2", "", "ALERT/RDY"), ("3", "GND", "GND"), ("4", "/TURN", "AIN0"), ("5", "GND", "AIN1"),
            ("6", "GND", "AIN2"), ("7", "GND", "AIN3"), ("8", "+5V", "VDD"), ("9", "/SDA", "SDA"), ("10", "/SCL", "SCL"),
        ]),
        on_the_bus("Package_TO_SOT_SMD:SOT-23-6", "U3", "MCP4725", &[
            ("1", "/OUT", "VOUT"), ("2", "GND", "VSS"), ("3", "+5V", "VDD"), ("4", "/SDA", "SDA"), ("5", "/SCL", "SCL"), ("6", "GND", "A0"),
        ]),
        resistor("R7", "10k", "/OUT", "GND"),
        lamp("D2", "/WAVE", "/NEXT"),
        lamp("D3", "/NEXT", ""),
    ]);
    let processor = t.live.processors()[0].part;
    t.live.load(processor, &read_firmware(MEASURER.as_bytes()).unwrap()).unwrap();
    let knob = t.hand(Touch::Knob);
    for turn in [0.2, 0.8] {
        t.live.set(knob, turn);
        t.run(0.12);
        let volts = t.volts("/TURN");
        assert!((volts - 5.0 * turn).abs() < 0.1, "{volts} V at {turn}");
        // A step of the MCP4725 is 1.2 mV.
        assert!((t.volts("/OUT") - volts).abs() < 0.01, "{} from {volts} V", t.volts("/OUT"));
        let high = (volts / 187.5e-6) as u32 >> 8;
        assert!(t.live.said(processor).last().unwrap().abs_diff(high as u8) <= 1);
        // Both lamps heard their own bits.
        let lights: Vec<_> = t.live.lights().iter().filter(|l| l.part > 12).collect();
        let [red, green] = lights[..] else { panic!("{lights:?}") };
        assert!(red.colour[0] > 0 && red.colour[1] == 0 && green.colour[0] == 0 && green.colour[1] > 0, "{lights:?}");
    }
    assert!(t.live.warnings().is_empty(), "{:?}", t.live.warnings());
}

/// Every chip tells how near to the real one it is.
#[test]
fn chips_say_how_real_they_are() {
    let mut t = Table::new(&[
        plug("5V"),
        part("Package_SO:SOIC-14", "U1", "74HC14", &[
            ("1", "+5V", "1", "passive"), ("2", "Y", "2", "passive"), ("3", "GND", "3", "passive"), ("5", "GND", "5", "passive"),
            ("4", "", "4", "passive"), ("6", "", "6", "passive"), ("8", "", "8", "passive"), ("9", "GND", "9", "passive"), ("10", "", "10", "passive"),
            ("11", "GND", "11", "passive"), ("12", "", "12", "passive"), ("13", "GND", "13", "passive"), ("7", "GND", "GND", "power_in"),
            ("14", "+5V", "VCC", "power_in"),
        ]),
        part("Package_SO:SOIC-8", "U2", "ACME123", &[
            ("1", "GND", "GND", "power_in"), ("8", "+5V", "VCC", "power_in"),
            ("2", "Y", "IO", "bidirectional"),
        ]),
        resistor("R1", "10k", "Y", "GND"),
    ]);
    t.run(0.01);
    let marks: Vec<_> = t.live.marks().iter().map(|m| (m.part, m.like)).collect();
    assert_eq!(marks, [(1, Likeness::Typical), (2, Likeness::Not)]);
}
