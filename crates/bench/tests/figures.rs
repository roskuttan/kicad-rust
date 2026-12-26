//! Regulators that work by the figures of a data sheet, here written into their own field.

mod common;
#[path = "common/table.rs"]
mod table;

use common::{part, two};
use ecad_bench::{Likeness, Touch};
use table::{Table, capacitor, close, plug, resistor};

fn with(figures: &str, part: String) -> String {
    let field = format!(r#"(property "Figures" "{figures}" (at 0 0) (layer "F.Fab")) (pad "#);
    part.replacen("(pad ", &field, 1)
}

/// From `+5V` or whatever `input` is to `+3V3`, with a pin that turns it on.
fn linear(figures: &str, input: &str, enable: &str) -> String {
    let pads = [
        ("1", input, "IN", "power_in"),
        ("2", "GND", "GND", "power_in"),
        ("3", enable, "EN", "input"),
        ("5", "+3V3", "OUT", "power_out"),
    ];
    with(figures, part("Package_TO_SOT_SMD:SOT-23-5", "U1", "ACME7733-3.3", &pads))
}

const SMALL: &str = "sheet=Acme_1 way=linear vin=2.5~-~6 drop=-~0.1~-@0.1;-~0.5~-@0.5 iout=-~-~0.3 \
                     ilim=-~0.6~- iq=-~2e-3~- en_up=-~1.5~- en_down=-~1~- start=-~2e-3~-";

fn board(regulator: String, supply: &str, ohms: &str, more: &[String]) -> Table {
    let mut all = vec![
        plug(supply),
        regulator,
        resistor("R1", ohms, "+3V3", "GND"),
        capacitor("C1", "10uF", "+3V3"),
    ];
    all.extend_from_slice(more);
    Table::new(&all)
}

#[test]
fn a_linear_one_starts_limits_and_loses_as_its_sheet_says() {
    let mut t = board(linear(SMALL, "+5V", "+5V"), "5V", "33", &[]);
    t.run(0.05);
    close(t.volts("+3V3"), 3.3, 0.005);
    assert_eq!(t.live.marks()[0].like, Likeness::Sheet);
    assert_eq!(t.live.marks()[0].sheet.as_deref(), Some("Acme 1"));
    // At 3.3 V it can only lose 1 ohm: 3.3 V times 10 in 11.
    let mut t = board(linear(SMALL, "+3.3V", "+3.3V"), "3.3V", "10", &[]);
    t.run(0.05);
    close(t.volts("+3V3"), 3.0, 0.02);
    // 0.6 A into 2 ohms.
    let mut t = board(linear(SMALL, "+5V", "+5V"), "5V", "2", &[]);
    t.run(0.05);
    close(t.volts("+3V3"), 1.2, 0.02);
}

/// A divider at the enable pin: on from 1.5 V, off below 1 V.
#[test]
fn an_enable_pin_has_two_thresholds() {
    let knob = [
        ("1", "GND", "1", "passive"),
        ("2", "/EN", "2", "passive"),
        ("3", "+5V", "3", "passive"),
    ];
    let knob = part("Potentiometer_THT:Potentiometer", "RV1", "10k", &knob);
    let mut t = board(linear(SMALL, "+5V", "/EN"), "5V", "330", &[knob]);
    let hand = t.hand(Touch::Knob);
    for (at, is_on) in [(0.1, false), (0.26, false), (0.34, true), (0.24, true), (0.16, false)] {
        t.live.set(hand, at);
        t.run(0.1);
        assert_eq!(t.volts("+3V3") > 3.0, is_on, "{at}: {} V", t.volts("+3V3"));
    }
}

/// 12 V to 5 V at 2.5 A. What goes in tells the losses.
#[test]
fn one_with_a_coil_loses_in_its_switches() {
    let figures = "sheet=Acme_2 way=buck vfb=0.8 ron_high=0.1 ron_low=0.05 fsw=5e5 iq=1e-3 \
                   ilim=4 uvlo_up=4.2 uvlo_down=3.8 start=1e-3";
    let pads = [
        ("1", "/IN", "VIN", "power_in"),
        ("2", "GND", "GND", "power_in"),
        ("3", "/SW", "SW", "output"),
        ("4", "/FB", "FB", "input"),
    ];
    let mut t = Table::new(&[
        plug("12V"),
        resistor("R9", "0.01", "+12V", "/IN"),
        with(figures, part("Package_SO:SOIC-8", "U1", "ACME8055", &pads)),
        two("Inductor_SMD:L_0630", "L1", "10uH", "/SW", "+5V"),
        resistor("R1", "52.5k", "+5V", "/FB"),
        resistor("R2", "10k", "/FB", "GND"),
        resistor("R3", "2", "+5V", "GND"),
        capacitor("C1", "47uF", "+5V"),
        capacitor("C2", "47uF", "/IN"),
    ]);
    t.run(0.1);
    close(t.volts("+5V"), 5.0, 0.01);
    let takes = (t.volts("+12V") - t.volts("/IN")) / 0.01 * t.volts("/IN");
    let gives = t.volts("+5V").powi(2) / 2.0;
    // 6.25 A² through 0.071 Ω, 12 V times 2.5 A for 10 ms in each second, and 12 mW.
    close(takes - gives, 0.443 + 0.3 + 0.012, 0.1);
}

#[test]
fn what_a_sheet_does_not_say_is_told() {
    let few = "sheet=Acme_3 way=linear drop=0.2@0.2";
    let mut t = board(linear(few, "+5V", "+5V"), "5V", "33", &[]);
    t.run(0.05);
    let marks = t.live.marks();
    assert_eq!(marks[0].like, Likeness::Typical);
    assert!(marks[0].says.contains("how fast it starts"), "{}", marks[0].says);
}
