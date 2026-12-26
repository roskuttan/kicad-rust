//! Small boards with and without the mains.

use ecad_board::{Board, NetId};
use ecad_isolation::{Carries, Kind, circuits, gaps, lacks};
use ecad_roles::Roles;
use std::fmt::Write;

/// A part whose pads are written as `number net x y`, or `number net x y name`, in millimetres.
fn part(lib: &str, name: &str, value: &str, at: (i32, i32), pads: &str) -> String {
    let mut out = format!(
        r#"(footprint "{lib}" (layer "F.Cu") (at {} {}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "{value}" (at 0 0) (layer "F.Fab"))"#,
        at.0, at.1
    );
    for pad in pads.split(',') {
        let all: Vec<&str> = pad.split_whitespace().collect();
        let [number, net, x, y] = all[..4] else { unreachable!() };
        let function = all.get(4).unwrap_or(&"");
        let _ = write!(
            out,
            r#"(pad "{number}" smd rect (at {x} {y}) (size 1 1) (layers "F.Cu") (net "{net}") (pinfunction "{function}") (pintype "passive"))"#
        );
    }
    out + ")"
}

fn board(items: &[String]) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) {})"#,
        items.concat()
    );
    Board::parse(text).unwrap()
}

fn supply(x: i32) -> Vec<String> {
    vec![
        part("TerminalBlock:TerminalBlock_1x02", "J1", "Screw", (0, 0), "1 /L 0 0, 2 /N 0 8"),
        part("Fuse:Fuse_5x20", "F1", "500mA", (10, 0), "1 /L 0 0, 2 /LIVE 20 0"),
        part("Converter_ACDC:HLK-PM01", "PS1", "HLK-PM01", (40, 0), "1 /LIVE 0 0 AC/L, 2 /N 0 8 AC/N, 3 GND 30 8 -Vout, 4 +5V 30 0 +Vout"),
        part("Resistor_SMD:R_0603", "R1", "1k", (x, 0), "1 +5V 0 0, 2 GND 3 0"),
    ]
}

fn track(net: &str, a: (f64, f64), b: (f64, f64)) -> String {
    format!(r#"(segment (start {} {}) (end {} {}) (width 1) (layer "F.Cu") (net "{net}"))"#, a.0, a.1, b.0, b.1)
}

/// What the net of this name carries.
fn carries(b: &Board, net: &str) -> Carries {
    let at = b.nets.iter().position(|n| n.as_str() == net).unwrap();
    circuits(b, &Roles::of(b)).of(NetId(at as u32)).unwrap().carries
}

const MAINS: Carries = Carries::Mains { volts: 250.0, is_sure: true };
const MAYBE: Carries = Carries::Mains { volts: 250.0, is_sure: false };

fn texts(b: &Board) -> Vec<String> {
    lacks(b, &Roles::of(b)).into_iter().map(|l| l.text).collect()
}

#[test]
fn the_mains_end_at_their_supply() {
    let b = board(&supply(90));
    for (net, wanted) in [("/L", MAINS), ("/N", MAINS), ("/LIVE", MAINS), ("GND", Carries::Low), ("+5V", Carries::Low)] {
        assert_eq!(carries(&b, net), wanted, "{net}");
    }
    let kinds: Vec<Kind> = gaps(&b, &circuits(&b, &Roles::of(&b))).gaps.iter().map(|g| g.need.kind).collect();
    assert_eq!(kinds, [Kind::Unknown, Kind::Lines, Kind::Basic, Kind::Reinforced]);
    assert_eq!(texts(&b), [""; 0]);
}

/// 5 mm for 230 V, whatever comes too close.
#[test]
fn a_track_too_close_to_the_mains_is_told() {
    let near = |y: f64| {
        let mut all = supply(90);
        all.push(track("GND", (70.0, 8.0), (70.0, y)));
        all.push(track("GND", (70.0, y), (40.0, y)));
        texts(&board(&all))
    };
    assert_eq!(near(14.1), [""; 0]);
    let [text] = &near(13.0)[..] else { panic!("{:?}", near(13.0)) };
    assert!(text.starts_with("Only 4 mm along the surface between") && text.contains("/N (mains)"), "{text}");
    assert!(text.contains("It takes 5 mm (reinforced") && text.ends_with(ecad_isolation::ASK), "{text}");
}

#[test]
fn a_joined_isolation_is_told() {
    let mut all = supply(90);
    all.push(part("Resistor_SMD:R_0603", "R2", "0", (90, 20), "1 /N 0 0, 2 GND 3 0"));
    let b = board(&all);
    assert_eq!(carries(&b, "+5V"), MAINS);
    let all = texts(&b);
    assert!(all.iter().any(|t| t.starts_with("The two sides of the power supply PS1 are joined elsewhere")), "{all:?}");
}

/// A relay with contacts that only go to a plug: what they switch, nobody says.
fn relay(contact: &str, plug: i32) -> Board {
    let contacts = format!("1 {contact} 0 0, 2 /OUT 0 5");
    board(&[
        part("Connector:PinHeader_1x02", "J1", "Power", (0, 0), "1 +5V 0 0, 2 GND 0 3"),
        part("Relay_THT:Relay_SPDT", "K1", "5V", (20, 0), &format!("1 +5V 0 0 A1, 2 GND 0 12 A2, 3 {contact} 20 0 11, 4 /OUT 20 12 14")),
        part("TerminalBlock:TerminalBlock_1x02", "J2", "Screw", (plug, 0), &contacts),
    ])
}

#[test]
fn contacts_of_a_relay_may_switch_the_mains() {
    let b = relay("/COM", 60);
    assert_eq!((carries(&b, "/COM"), carries(&b, "/OUT"), carries(&b, "+5V")), (MAYBE, MAYBE, Carries::Low));
    assert_eq!(texts(&b), [""; 0]);
    // The plug is right beside the one of the coil.
    let close = texts(&relay("/COM", 3));
    assert!(close[0].contains("(may be the mains)"), "{close:?}");
    // With a low voltage on it, it is only isolated.
    assert_eq!(carries(&relay("+24V", 60), "/OUT"), Carries::Low);
}

/// A project can say how much it is.
#[test]
fn a_told_voltage_counts() {
    let told = |key: &str, volts: &str| {
        let mut b = relay("/COM", 3);
        b.project.variables.push((key.to_owned(), volts.to_owned()));
        texts(&b)
    };
    assert!(told(ecad_isolation::MAINS_VOLTS, "24 V")[0].contains("isolated circuits"));
    assert!(told(ecad_isolation::MAINS_VOLTS, "400")[0].contains("It takes 8 mm"));
    let mut b = relay("+24V", 3);
    assert!(texts(&b)[0].contains("It takes 2.5 mm"), "{:?}", texts(&b));
    b.project.variables.push((ecad_isolation::ISOLATION_VOLTS.to_owned(), "24".to_owned()));
    assert_eq!(texts(&b), [""; 0]);
}

/// Half of a fast pair, and an amplifier with a line input.
#[test]
fn names_that_only_look_like_the_mains() {
    let b = board(&[
        part("Connector:Socket_1x04", "J1", "PCIE", (0, 0), "1 /TX_AC_P 0 0, 2 /TX_AC_N 0 2, 3 /LINE_OUT 0 4, 4 GND 0 6"),
        part("Resistor_SMD:R_0603", "R1", "1k", (5, 0), "1 /LINE_OUT 0 0, 2 GND 2 0"),
    ]);
    assert!(circuits(&b, &Roles::of(&b)).mains().is_none());
    assert_eq!(texts(&b), [""; 0]);
}
