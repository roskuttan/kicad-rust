//! Amplifiers, sensors and chips for a reset on boards that run, against their data sheets.

mod common;
#[path = "common/table.rs"]
mod table;

use common::part;
use table::{Table, capacitor, close, plug, resistor};

/// A chip by its pins, as `1 VM=+12V`. One without a name is an output.
fn chip(value: &str, pins: &str) -> String {
    let pads: Vec<_> = pins
        .split(',')
        .map(|p| {
            let (number, rest) = p.trim().split_once(' ').unwrap();
            let (pin, net) = rest.split_once('=').unwrap();
            let kind = match (pin, net) {
                ("" | "OUT", _) => "output",
                (_, net) if net.starts_with('+') || net == "GND" => "power_in",
                _ => "input",
            };
            (number, net, pin, kind)
        })
        .collect();
    part("Package_SO:SOIC", "U1", value, &pads)
}

fn near(is: f64, wanted: f64, by: f64) {
    assert!((is - wanted).abs() < by, "{is} instead of {wanted}");
}

impl Table {
    fn feel(&mut self, value: f64, seconds: f64) {
        assert_eq!(self.live.feels().len(), 1);
        self.live.feel(0, value);
        assert_eq!(self.live.feels()[0].1.value, value);
        self.run(seconds);
    }

    /// What the running board says of the only chip.
    fn says(&self) -> String {
        let marks = self.live.marks();
        format!("{:?}: {}", marks[0].like, marks[0].says)
    }
}

/// Half an ampere through 50 mΩ, and the gain that the name tells.
#[test]
fn shunts_are_amplified_as_their_names_tell() {
    for (value, gain) in
        [("INA180A1", 20.0), ("INA180A2IDBVR", 50.0), ("INA180A3", 100.0), ("INA180", 20.0)]
    {
        let mut t = Table::new(&[
            plug("5V"),
            capacitor("C1", "10uF", "+5V"),
            resistor("R1", "0.05", "+5V", "/LOAD"),
            resistor("R2", "12", "/LOAD", "GND"),
            chip(value, "1 =/OUT,2 GND=GND,3 +=+5V,4 -=/LOAD,5 V+=+5V"),
            resistor("R3", "10k", "/OUT", "GND"),
        ]);
        t.run(5e-3);
        near(t.volts("/OUT"), gain * 0.05 * 5.0 / 12.05, 0.02);
        assert_eq!(value == "INA180", t.says().contains("is a guess"), "{}", t.says());
    }
}

/// These give a current that a resistor turns into a voltage.
#[test]
fn shunts_become_currents() {
    let board = |chip: String, more: &[String]| {
        let mut all = vec![
            plug("12V"),
            capacitor("C1", "10uF", "+12V"),
            resistor("R1", "0.1", "+12V", "/LOAD"),
            resistor("R2", "12", "/LOAD", "GND"),
            chip,
        ];
        all.extend_from_slice(more);
        let mut t = Table::new(&all);
        t.run(5e-3);
        t.volts("/OUT")
    };
    let shunt = 1.2 / 12.1;
    let ina = chip("INA139", "1 =/OUT,2 GND=GND,3 +=+12V,4 -=/LOAD,5 V+=+12V");
    close(board(ina, &[resistor("R3", "10k", "/OUT", "GND")]), shunt * 0.001 * 1e4, 0.01);
    // Its gain is that of its two resistors.
    let lt = chip("LT6106", "1 =/OUT,2 V-=GND,3 -=/IN,4 +=/LOAD,5 V+=+12V");
    let both = [resistor("R3", "100", "+12V", "/IN"), resistor("R4", "2k", "/OUT", "GND")];
    close(board(lt, &both), shunt * 20.0, 0.01);
    let zx = chip("ZXCT1009F", "1 VS-=/LOAD,2 VS+=+12V,3 IOUT=/OUT");
    close(board(zx, &[resistor("R3", "1k", "/OUT", "GND")]), shunt * 0.01 * 1e3, 0.01);
}

/// A bridge out of balance by a percent, and a gain of 1 + 49.4 kΩ / 499 Ω.
#[test]
fn a_resistor_sets_the_gain_of_an_instrumentation_amplifier() {
    let mut t = Table::new(&[
        plug("5V"),
        capacitor("C1", "10uF", "+5V"),
        resistor("R1", "1k", "+5V", "/A"),
        resistor("R2", "1k", "/A", "GND"),
        resistor("R3", "1k", "+5V", "/B"),
        resistor("R4", "1010", "/B", "GND"),
        resistor("R5", "499", "/G1", "/G2"),
        resistor("R6", "300", "+5V", "/REF"),
        resistor("R7", "100", "/REF", "GND"),
        chip("AD8221", "1 -=/A,2 RG=/G1,3 RG=/G2,4 +=/B,5 -VS=GND,6 REF=/REF,7 =/OUT,8 +VS=+5V"),
        resistor("R8", "10k", "/OUT", "GND"),
    ]);
    t.run(5e-3);
    let into = t.volts("/B") - t.volts("/A");
    near(into, 0.01244, 1e-4);
    near(t.volts("/OUT"), 1.25 + into * (1.0 + 49400.0 / 499.0), 0.01);
}

#[test]
fn four_resistors_take_a_difference() {
    let mut t = Table::new(&[
        plug("12V"),
        capacitor("C1", "10uF", "+12V"),
        resistor("R1", "100", "+12V", "/A"),
        resistor("R2", "200", "/A", "GND"),
        resistor("R3", "200", "+12V", "/B"),
        resistor("R4", "100", "/B", "GND"),
        chip("INA105KU", "1 REF=GND,2 -=/B,3 +=/A,4 V-=GND,5 SENSE=/OUT,6 =/OUT,7 V+=+12V"),
        resistor("R5", "10k", "/OUT", "GND"),
    ]);
    t.run(1e-2);
    near(t.volts("/OUT"), t.volts("/A") - t.volts("/B"), 0.02);
}

/// One ampere through a sensor of 185 mV/A, whose zero is in the middle.
#[test]
fn a_hall_sensor_measures_a_current() {
    let mut t = Table::new(&[
        plug("5V"),
        capacitor("C1", "10uF", "+5V"),
        chip(
            "ACS712ELCTR-05B-T",
            "1 IP+=+5V,2 IP+=+5V,3 IP-=/LOAD,4 IP-=/LOAD,5 GND=GND,6 FILTER=/F,7 VIOUT=/OUT,8 VCC=+5V",
        ),
        resistor("R1", "5", "/LOAD", "GND"),
        capacitor("C2", "1nF", "/F"),
        resistor("R2", "10k", "/OUT", "GND"),
    ]);
    t.run(5e-3);
    let amps = t.volts("/LOAD") / 5.0;
    near(t.volts("/OUT"), t.volts("+5V") * (0.5 + 0.185 / 5.0 * amps), 0.005);
}

#[test]
fn thermometers_follow_the_slider() {
    let board = |value: &str| {
        Table::new(&[
            plug("5V"),
            capacitor("C1", "10uF", "+5V"),
            chip(value, "1 VS=+5V,2 VOUT=/OUT,3 GND=GND"),
            resistor("R1", "100k", "/OUT", "GND"),
        ])
    };
    let mut t = board("LM35DZ");
    t.run(5e-3);
    near(t.volts("/OUT"), 0.25, 0.002);
    t.feel(80.0, 1e-3);
    near(t.volts("/OUT"), 0.8, 0.003);
    let mut t = board("TMP36GRT");
    t.feel(-20.0, 5e-3);
    near(t.volts("/OUT"), 0.3, 0.002);
}

#[test]
fn a_magnet_switches() {
    let mut t = Table::new(&[
        plug("5V"),
        capacitor("C1", "10uF", "+5V"),
        chip("A3144", "1 VCC=+5V,2 GND=GND,3 VOUT=/OUT"),
        resistor("R1", "10k", "+5V", "/OUT"),
    ]);
    t.run(5e-3);
    near(t.volts("/OUT"), 5.0, 0.1);
    t.feel(20.0, 1e-3);
    near(t.volts("/OUT"), 0.0, 0.1);
    // It lets go later than it took hold.
    t.feel(10.0, 1e-3);
    near(t.volts("/OUT"), 0.0, 0.1);
    t.feel(-20.0, 1e-3);
    near(t.volts("/OUT"), 5.0, 0.1);
}

/// It waits for 200 ms, and pulls at once if the supply is too low for it.
#[test]
fn a_reset_ends_late() {
    let board = |value: &str| {
        Table::new(&[
            plug("5V"),
            capacitor("C1", "10uF", "+5V"),
            chip(value, "1 GND=GND,2 ~{RESET}=/RST,3 VCC=+5V"),
            resistor("R1", "100k", "/RST", "GND"),
        ])
    };
    let mut t = board("MAX809LEUR");
    let [up, _] = t.edges("/RST", 2.5, 0.3);
    assert_eq!(up.len(), 1);
    near(up[0], 0.2, 0.01);
    // This one is for other supplies.
    let mut t = board("APX809-60SAG");
    t.run(0.3);
    near(t.volts("/RST"), 0.0, 0.05);
}

/// Four resistors of 1 kΩ set a gain of one. The outputs go around half the supply.
#[test]
fn two_outputs_go_opposite_ways() {
    let mut t = Table::new(&[
        plug("5V"),
        capacitor("C1", "10uF", "+5V"),
        resistor("R1", "10", "+5V", "/IN"),
        resistor("R2", "15", "/IN", "GND"),
        resistor("R3", "1k", "/IN", "/P"),
        resistor("R4", "1k", "/P", "/ON"),
        resistor("R5", "1k", "/MID", "/N"),
        resistor("R6", "1k", "/N", "/OP"),
        resistor("R7", "10", "+5V", "/MID"),
        resistor("R8", "10", "/MID", "GND"),
        chip("THS4521ID", "1 -=/N,2 VOCM=/CM,3 VS+=+5V,4 =/OP,5 =/ON,6 VS-=GND,8 +=/P"),
    ]);
    t.run(5e-3);
    let into = t.volts("/IN") - t.volts("/MID");
    near(into, 0.5, 0.01);
    near(t.volts("/OP") - t.volts("/ON"), into, 0.01);
    near((t.volts("/OP") + t.volts("/ON")) / 2.0, 2.5, 0.02);
}

/// The pins tell enough of an amplifier that no table knows.
#[test]
fn unknown_amplifiers_work_by_their_pins() {
    let mut t = Table::new(&[
        plug("5V"),
        capacitor("C1", "10uF", "+5V"),
        resistor("R1", "10k", "+5V", "/IN"),
        resistor("R2", "10k", "/IN", "GND"),
        resistor("R3", "10k", "/OUT", "/N"),
        resistor("R4", "20k", "/N", "GND"),
        chip("XYZ1234", "1 =/OUT,2 V-=GND,3 +=/IN,4 -=/N,5 V+=+5V"),
    ]);
    t.run(5e-3);
    near(t.volts("/OUT"), 3.75, 0.02);
    assert!(t.says().contains("guessed"), "{}", t.says());
}

/// Most comparators only pull down. This one also pulls up.
#[test]
fn a_comparator_that_drives_both_ways_needs_no_resistor() {
    for (value, is_high) in [("LMV7219M5", true), ("LMV7219M5", false)] {
        let (up, down) = if is_high { ("10k", "20k") } else { ("20k", "10k") };
        let mut t = Table::new(&[
            plug("5V"),
            capacitor("C1", "10uF", "+5V"),
            resistor("R1", up, "+5V", "/IN"),
            resistor("R2", down, "/IN", "GND"),
            resistor("R3", "10k", "+5V", "/HALF"),
            resistor("R4", "10k", "/HALF", "GND"),
            chip(value, "1 =/OUT,2 V-=GND,3 +=/IN,4 -=/HALF,5 V+=+5V"),
            resistor("R5", "10k", "/OUT", "GND"),
        ]);
        t.run(5e-3);
        near(t.volts("/OUT"), if is_high { 5.0 } else { 0.0 }, 0.15);
    }
}

/// References in series and between two wires, and one that two resistors set.
#[test]
fn references_hold_their_voltage() {
    let mut t = Table::new(&[
        plug("5V"),
        capacitor("C1", "10uF", "+5V"),
        chip("MCP1525", "1 VSS=GND,2 VOUT=/VREF,3 VIN=+5V"),
        resistor("R1", "10k", "/VREF", "GND"),
        capacitor("C2", "1uF", "/VREF"),
    ]);
    t.run(2e-2);
    near(t.volts("/VREF"), 2.5, 0.01);
    let mut t = Table::new(&[
        plug("5V"),
        capacitor("C1", "10uF", "+5V"),
        resistor("R1", "1k", "+5V", "/VREF"),
        chip("LM4040DBZ-2.0", "1 K=/VREF,2 A=GND"),
    ]);
    t.run(5e-3);
    near(t.volts("/VREF"), 2.048, 0.01);
    let mut t = Table::new(&[
        plug("12V"),
        capacitor("C1", "10uF", "+12V"),
        resistor("R1", "470", "+12V", "/OUT"),
        resistor("R2", "10k", "/OUT", "/FB"),
        resistor("R3", "10k", "/FB", "GND"),
        chip("TL431DBZ", "1 K=/OUT,2 REF=/FB,3 A=GND"),
    ]);
    t.run(5e-3);
    near(t.volts("/OUT"), 4.99, 0.02);
    assert!(t.says().starts_with("Typical"), "{}", t.says());
}
