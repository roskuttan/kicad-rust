//! Symbols of transistors and diodes.

use ecad_package::{Inside, Kind, Pin, Symbol};
use ecad_sexpr::Doc;

fn pins(list: &str) -> Vec<Pin> {
    let pair = |p: &str| {
        let (number, name) = p.split_once('=').unwrap();
        Pin::with_kind(number, name, None)
    };
    list.split(' ').map(pair).collect()
}

/// Number, place and kind of each pin, by the unit it is in.
fn placed(inside: Inside, list: &str) -> Vec<(String, String, String, String)> {
    let symbol = Symbol {
        name: "Try".to_owned(),
        pins: pins(list),
        inside: Some(inside),
        ..Symbol::default()
    };
    let doc = Doc::parse(symbol.make().unwrap().text).unwrap();
    let symbol = doc.find(doc.root(), "symbol").unwrap();
    let text = |id, i: usize| doc.text(doc.arg(id, i).unwrap()).into_owned();
    let mut out = Vec::new();
    for unit in doc.find_all(symbol, "symbol") {
        for pin in doc.find_all(unit, "pin") {
            let at = doc.find(pin, "at").unwrap();
            let at = format!("{} {}", text(at, 0), text(at, 1));
            let number = text(doc.find(pin, "number").unwrap(), 0);
            out.push((text(unit, 0), number, at, text(pin, 0)));
        }
    }
    out
}

fn short(all: &[(String, String, String, String)]) -> Vec<String> {
    all.iter().map(|(u, n, at, kind)| format!("{u} {n} {at} {kind}")).collect()
}

#[test]
fn a_mosfet_with_several_drains() {
    let all = placed(Inside::Mosfet { is_p: false }, "1=S 2=S 3=S 4=G 5=D 6=D 7=D 8=D");
    assert_eq!(all.len(), 8);
    let at = |n: &str| all.iter().find(|p| p.1 == n).unwrap().2.clone();
    assert_eq!(
        (at("4"), at("5"), at("1")),
        ("-5.08 0".to_owned(), "2.54 5.08".to_owned(), "2.54 -5.08".to_owned())
    );
    // One wire reaches all of them.
    assert!(["6", "7", "8"].iter().all(|n| at(n) == at("5")));
}

#[test]
fn two_in_one_package() {
    let inside = Inside::Mosfet { is_p: false };
    let two = placed(inside, "1=S1 2=G1 3=S2 4=G2 5=D2 6=D2 7=D1 8=D1");
    let of = |unit: &str| two.iter().filter(|p| p.0 == unit).count();
    assert_eq!((of("Try_1_1"), of("Try_2_1")), (4, 4));
    let shared = placed(inside, "1=G1 2=S 3=G2 4=D2 5=D1");
    assert_eq!(
        short(&shared),
        [
            "Try_0_1 2 2.54 -5.08 passive",
            "Try_1_1 1 -5.08 0 input",
            "Try_1_1 5 2.54 5.08 passive",
            "Try_2_1 3 -5.08 0 input",
            "Try_2_1 4 2.54 5.08 passive",
        ]
    );
    let diodes = placed(Inside::Schottky, "1=A1 2=A2 3=K");
    assert!(diodes.iter().all(|p| p.0 == "Try_1_1"));
}

#[test]
fn other_pins_stay_in_a_box() {
    let fits = |i: Inside, p: &str| i.fits(&pins(p));
    assert!(fits(Inside::Bipolar { is_pnp: false }, "1=C 2=E 3=B 4=E"));
    // A transistor with two gates, and one with a pin for its temperature.
    assert!(!fits(Inside::Mosfet { is_p: false }, "1=S 2=G1 3=G2 4=D"));
    assert!(!fits(Inside::Mosfet { is_p: false }, "1=G 2=D 3=S 4=TEMP"));
    assert!(!fits(Inside::Diode, "1=A"));
    let mut free = pins("1=K 2=NC 3=A");
    free[1].kind = Kind::NoConnect;
    assert!(Inside::Diode.fits(&free));
}

#[test]
fn words_that_say_what_it_is() {
    let of = Inside::of_words;
    assert_eq!(of("N-channel MOSFET, 60 V"), Some(Inside::Mosfet { is_p: false }));
    assert_eq!(of("Silicon P Channel MOS FET"), Some(Inside::Mosfet { is_p: true }));
    assert_eq!(of("PNP switching transistor"), Some(Inside::Bipolar { is_pnp: true }));
    assert_eq!(of("600 V IGBT with diode"), Some(Inside::Igbt { has_diode: true }));
    assert_eq!(of("Schottky barrier diode"), Some(Inside::Schottky));
    assert_eq!(of("Triac, 25 A"), Some(Inside::Triac));
    for is_p in [false, true] {
        assert_eq!(of(Inside::Mosfet { is_p }.about()), Some(Inside::Mosfet { is_p }));
        assert_eq!(
            of(Inside::Igbt { has_diode: is_p }.about()),
            Some(Inside::Igbt { has_diode: is_p })
        );
    }
    // One symbol cannot show these.
    for other in [
        "N and P-channel MOSFET",
        "N/P-channel MOSFET pair",
        "NPN Darlington",
        "Photodiode",
        "A step-down converter",
    ] {
        assert_eq!(of(other), None, "{other}");
    }
}
