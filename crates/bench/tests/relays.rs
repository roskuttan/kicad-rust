//! Relays whose pins have only numbers, those that stay, and the current through a sensor's own path.

mod common;
#[path = "common/table.rs"]
mod table;

use common::{part, two};
use table::{Table, close, plug, resistor};

/// A relay by its nets, in the order of its pins, as `2 +12V`.
fn relay(value: &str, footprint: &str, pins: &str) -> String {
    let pads: Vec<_> = pins
        .split(',')
        .map(|p| p.trim().split_once(' ').unwrap())
        .map(|(number, net)| (number, net, "", "passive"))
        .collect();
    part(footprint, "K1", value, &pads)
}

fn button(name: &str, a: &str, b: &str) -> String {
    two("Button_Switch_SMD:SW_Push_4x4mm", name, "Push", a, b)
}

impl Table {
    /// Presses the nth button for a while, and tells which contact has power then and afterwards.
    fn press(&mut self, nth: usize) -> [(bool, bool); 2] {
        let hands = self.live.hands();
        let own =
            (0..hands.len()).filter(|k| hands[*k].part.is_some_and(|_| hands[*k].value == 0.0));
        let hand = own.collect::<Vec<_>>()[nth];
        self.live.set(hand, 1.0);
        self.run(0.02);
        let on = self.contacts();
        self.live.set(hand, 0.0);
        self.run(0.02);
        [on, self.contacts()]
    }

    fn contacts(&self) -> (bool, bool) {
        (self.volts("/REST") > 6.0, self.volts("/WORK") > 6.0)
    }
}

const REST: (bool, bool) = (true, false);
const WORK: (bool, bool) = (false, true);

fn with(relay: String, others: &[String]) -> Table {
    let mut all = vec![
        plug("12V"),
        relay,
        resistor("R1", "1k", "/REST", "GND"),
        resistor("R2", "1k", "/WORK", "GND"),
    ];
    all.extend_from_slice(others);
    let mut table = Table::new(&all);
    table.run(0.02);
    assert_eq!(table.contacts(), REST);
    table
}

#[test]
fn a_relay_with_five_numbers_falls_back() {
    let own = relay(
        "SRD-12VDC-SL-C",
        "Relay_THT:Relay_SPDT_SANYOU_SRD_Series_Form_C",
        "1 +12V, 2 /COIL, 3 /WORK, 4 /REST, 5 GND",
    );
    let mut t = with(own, &[button("SW1", "+12V", "/COIL")]);
    assert_eq!(t.press(0), [WORK, REST]);
}

#[test]
fn a_relay_of_one_coil_stays_until_its_current_turns() {
    let own = relay(
        "G6SU-2 DC12",
        "Relay_THT:Relay_DPDT_Omron_G6S-2",
        "1 /A, 12 /B, 4 +12V, 3 /REST, 5 /WORK, 9 GND, 10 /N1, 8 /N2",
    );
    let others = [
        button("SW1", "+12V", "/A"),
        button("SW2", "+12V", "/B"),
        resistor("R3", "100", "/A", "GND"),
        resistor("R4", "100", "/B", "GND"),
    ];
    let mut t = with(own, &others);
    assert_eq!(t.press(0), [WORK, WORK]);
    assert_eq!(t.press(0), [WORK, WORK]);
    assert_eq!(t.press(1), [REST, REST]);
}

#[test]
fn a_relay_of_two_coils_stays_until_the_other_one() {
    let own = relay(
        "EC2-12TNU",
        "Relay_THT:Relay_DPDT_Kemet_EC2_NU_DoubleCoil",
        "1 /A, 12 GND, 6 /B, 7 GND, 4 +12V, 3 /REST, 5 /WORK, 9 GND, 10 /N1, 8 /N2",
    );
    let mut t = with(own, &[button("SW1", "+12V", "/A"), button("SW2", "+12V", "/B")]);
    assert_eq!(t.press(0), [WORK, WORK]);
    assert_eq!(t.press(1), [REST, REST]);
}

/// The supply behind a current sensor is the same one, and not another that somebody plugs in.
#[test]
fn power_goes_through_a_current_sensor() {
    let sensor = [
        ("1", "+12V", "IP+", "passive"),
        ("2", "+12V", "IP+", "passive"),
        ("3", "/VMOT", "IP-", "passive"),
        ("4", "/VMOT", "IP-", "passive"),
        ("5", "GND", "GND", "power_in"),
        ("6", "/F", "FILTER", "passive"),
        ("7", "/OUT", "VIOUT", "output"),
        ("8", "+5V", "VCC", "power_in"),
    ];
    let regulator = [
        ("1", "GND", "GND", "power_in"),
        ("2", "+5V", "VO", "power_out"),
        ("3", "+12V", "VI", "power_in"),
    ];
    let mut t = Table::new(&[
        plug("12V"),
        part("Package_TO_SOT_SMD:SOT-223-3", "U2", "AMS1117-5.0", &regulator),
        part("Package_SO:SOIC-8", "U1", "ACS712xLCTR-05B", &sensor),
        two("Connector_JST:JST_XH", "J2", "Heater", "/VMOT", "GND"),
        resistor("R1", "12", "/VMOT", "GND"),
        resistor("R2", "10k", "/OUT", "GND"),
    ]);
    t.run(0.02);
    close(t.volts("/VMOT"), 12.0, 0.01);
    close(t.volts("/OUT"), 2.5 + 0.185 * t.volts("/VMOT") / 12.0, 0.005);
}
