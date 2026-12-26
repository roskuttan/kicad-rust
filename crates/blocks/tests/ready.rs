use ecad_blocks::ready::{Ready, Supply, UsbC, add, supply, usb_c};
use ecad_geom::pt;
use ecad_schematic::{Design, Nets, Page};
use std::collections::BTreeSet;
use std::path::Path;

fn empty() -> Design {
    let page = Page::parse(include_str!("empty.kicad_sch")).unwrap();
    Design::new(Path::new("/nowhere/top.kicad_sch"), page)
}

fn ask(low: f64, high: f64, output: f64, current: f64) -> Supply {
    Supply { input: (low, high), output, current, ambient: 40.0 }
}

/// The pins that are connected, each as `U1.3`.
fn nets(design: &Design) -> BTreeSet<Vec<String>> {
    let nets = Nets::new(design).all.into_iter().map(|n| {
        let mut pins: Vec<String> =
            n.nodes.iter().map(|n| format!("{}.{}", n.reference, n.pin)).collect();
        pins.sort();
        pins
    });
    nets.filter(|n| n.len() > 1).collect()
}

fn drawn(ready: &Ready) -> (Design, BTreeSet<Vec<String>>) {
    let mut design = empty();
    let (put, notes) = add(&mut design, 0, ready, None).unwrap();
    assert_eq!(put.parts.len(), notes.len());
    for n in &notes {
        let part = design.parts.iter().find(|p| p.reference == n.reference).unwrap();
        assert_eq!(part.value, n.value);
    }
    let nets = nets(&design);
    (design, nets)
}

fn expect(nets: &[&str]) -> BTreeSet<Vec<String>> {
    let sorted = |n: &&str| {
        let mut pins: Vec<String> = n.split(' ').map(str::to_owned).collect();
        pins.sort();
        pins
    };
    nets.iter().map(sorted).collect()
}

fn value<'a>(ready: &'a Ready, role: &str) -> &'a str {
    &ready.notes.iter().find(|n| n.role == role).unwrap().value
}

#[test]
fn usb_is_connected_right() {
    let (_, nets) = drawn(&usb_c(UsbC { data: true }));
    // The lines go on inside the protection, from 1 to 6 and from 3 to 4.
    let right = expect(&[
        "J1.A4 J1.A9 J1.B4 J1.B9 R1.1",
        "R1.2 C1.1 U1.5",
        "J1.A1 J1.A12 J1.B1 J1.B12 J1.SH C1.2 R2.2 R3.2 U1.2",
        "J1.B5 R2.1",
        "J1.A5 R3.1",
        "J1.A7 J1.B7 U1.1",
        "J1.A6 J1.B6 U1.3",
    ]);
    assert_eq!(nets, right);
    let (_, nets) = drawn(&usb_c(UsbC { data: false }));
    let right = expect(&[
        "J1.A9 J1.B9 R1.1",
        "R1.2 C1.1",
        "J1.A12 J1.B12 J1.SH C1.2 R2.2 R3.2",
        "J1.B5 R2.1",
        "J1.A5 R3.1",
    ]);
    assert_eq!(nets, right);
}

#[test]
fn a_cool_supply_is_linear() {
    let ready = supply(ask(5.0, 5.0, 3.3, 0.2)).unwrap();
    assert_eq!(value(&ready, "Regulator"), "AP2112K-3.3");
    let (_, nets) = drawn(&ready);
    assert_eq!(nets, expect(&["C1.1 U1.1 U1.3", "C2.1 U1.5", "C1.2 C2.2 U1.2"]));
}

#[test]
fn a_hot_one_switches() {
    // 1.75 V times 0.5 A would be 0.87 W, and 201 °C.
    let ready = supply(ask(5.0, 5.0, 3.3, 0.5)).unwrap();
    assert_eq!((value(&ready, "Regulator"), value(&ready, "Inductor")), ("AP63203WU", "3.9uH"));
    let (_, nets) = drawn(&ready);
    let right = expect(&[
        "C1.1 U1.2 U1.3",
        "C2.1 U1.6",
        "C2.2 L1.1 U1.5",
        "C3.1 C4.1 L1.2 U1.1",
        "C1.2 C3.2 C4.2 U1.4",
    ]);
    assert_eq!(nets, right);
}

#[test]
fn other_voltages_get_a_divider() {
    let ready = supply(ask(9.0, 15.0, 1.8, 1.5)).unwrap();
    assert_eq!((value(&ready, "Regulator"), value(&ready, "Inductor")), ("AP63200WU", "3.3uH"));
    let (_, nets) = drawn(&ready);
    let right = expect(&[
        "C1.1 U1.2 U1.3",
        "C2.1 U1.6",
        "C2.2 L1.1 U1.5",
        "C3.1 C4.1 C5.1 L1.2 R1.1",
        "C3.2 R1.2 R2.1 U1.1",
        "C1.2 C4.2 C5.2 R2.2 U1.4",
    ]);
    assert_eq!(nets, right);
}

#[test]
fn what_does_not_fit_is_refused_with_a_reason() {
    let why = |a| supply(a).unwrap_err();
    assert!(why(ask(3.0, 4.2, 3.3, 0.1)).contains("steps up"));
    assert!(why(ask(12.0, 40.0, 3.3, 1.0)).contains("its input must be 3.8 to 32 V"));
    assert!(why(ask(12.0, 12.0, 3.3, 3.0)).contains("2A at most"));
    assert!(why(ask(30.0, 32.0, 1.2, 1.0)).contains("ns"));
    assert!(why(ask(24.0, 24.0, 12.0, 2.0)).contains("coil"));
    assert!(why(ask(12.0, 12.0, 0.9, 1.0)).contains("values for 1.2 to 12 V"));
    assert!(why(ask(f64::NAN, 5.0, 3.3, 1.0)).contains("more than zero"));
    assert!(why(ask(12.0, 5.0, 3.3, 1.0)).contains("above"));
}

/// Two signs that ground has a source would be an error in the electrical check.
#[test]
fn ground_gets_one_source_and_all_is_one_step() {
    let mut design = empty();
    let ready = supply(ask(5.0, 5.0, 3.3, 0.2)).unwrap();
    let flags = |d: &Design| d.parts.iter().filter(|p| p.value == "PWR_FLAG").count();
    add(&mut design, 0, &ready, Some(pt(100_000_000, 100_000_000))).unwrap();
    assert_eq!(flags(&design), 1);
    let before = design.pages[0].1.doc.write(Default::default()).to_string();
    let (put, _) = add(&mut design, 0, &ready, None).unwrap();
    assert_eq!((flags(&design), design.sheets.len()), (1, 3));
    assert_eq!(put.parts, ["C3", "C4", "U2"]);
    design.undo().unwrap();
    assert_eq!(design.sheets.len(), 2);
    assert_eq!(design.pages[0].1.doc.write(Default::default()).to_string(), before);
}
