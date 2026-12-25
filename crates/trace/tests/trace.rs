//! Follows signals through a small page made here.

use ecad_neat::{FaultKind, faults};
use ecad_schematic::{Design, Net, Nets, Page};
use ecad_trace::{Trace, trace};
use std::collections::BTreeSet;
use std::path::Path;

const F: &str = "(effects (font (size 1.27 1.27)))";

/// Places in mm. Labels join what is far apart.
fn page() -> String {
    let pin = |kind: &str, x: &str, y: &str, angle: u32, name: &str, number: u32| {
        format!(
            "(pin {kind} line (at {x} {y} {angle}) (length 2.54) (name \"{name}\" {F}) (number \"{number}\" {F}))"
        )
    };
    let mut out = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "10000000-0000-0000-0000-000000000000") (paper "A4")
 (lib_symbols
  (symbol "T:R" (symbol "R_1_1" {} {}))
  (symbol "T:GND" (power) (symbol "GND_1_1" {}))
  (symbol "T:OUT" (symbol "OUT_1_1" {} {}))
  (symbol "T:IN" (symbol "IN_1_1" {} {})))
"#,
        pin("passive", "0", "5.08", 270, "~", 1),
        pin("passive", "0", "-5.08", 90, "~", 2),
        pin("power_in", "0", "0", 270, "~", 1),
        pin("output", "0", "0", 0, "TX_P", 1),
        pin("output", "0", "-5.08", 0, "TX_N", 2),
        pin("input", "0", "0", 0, "RX_P", 1),
        pin("input", "0", "-5.08", 0, "RX_N", 2),
    );
    let mut part = |lib: &str, name: &str, x: f64, y: f64, dnp: &str| {
        out += &format!(
            r#"(symbol (lib_id "T:{lib}") (at {x} {y} 0) (unit 1) (in_bom yes) (on_board yes) (dnp {dnp}) (uuid "30000000-0000-0000-0000-0000000000{x}")
 (property "Reference" "{name}" (at {x} {y} 0) {F}) (property "Value" "{lib}" (at {x} {y} 0) {F})
 (instances (project "" (path "/10000000-0000-0000-0000-000000000000" (reference "{name}") (unit 1)))))
"#
        );
    };
    part("OUT", "U1", 20.0, 50.8, "no");
    part("IN", "U2", 30.0, 50.8, "no");
    part("R", "R1", 40.0, 50.8, "no");
    part("R", "R2", 50.0, 50.8, "no");
    part("R", "R3", 60.0, 50.8, "no");
    part("R", "R4", 70.0, 50.8, "yes");
    part("GND", "#PWR1", 80.0, 50.8, "no");
    part("IN", "U3", 90.0, 50.8, "no");
    // R1 is in the way of the first line, R2 pulls the second one down, and R3 and R4 lead on.
    let labels = [
        ("D_P", 20.0, 50.8),
        ("D_N", 20.0, 55.88),
        ("D_P", 40.0, 45.72),
        ("FAR_P", 40.0, 55.88),
        ("FAR_P", 30.0, 50.8),
        ("D_N", 30.0, 55.88),
        ("D_N", 50.0, 45.72),
        ("GND", 50.0, 55.88),
        ("GND", 80.0, 50.8),
        ("FAR_P", 60.0, 45.72),
        ("STUB", 60.0, 55.88),
        ("STUB", 90.0, 50.8),
        ("FAR_P", 70.0, 45.72),
        ("NOT_FITTED", 70.0, 55.88),
        ("NOT_FITTED", 90.0, 55.88),
    ];
    for (name, x, y) in labels {
        out += &format!("(label \"{name}\" (at {x} {y} 0) {F})\n");
    }
    out + ")"
}

fn pins(n: &Net) -> BTreeSet<String> {
    n.nodes.iter().map(|n| format!("{}.{}", n.reference, n.pin)).collect()
}

fn traced(name: &str) -> Option<Trace> {
    let d = Design::new(Path::new("t.kicad_sch"), Page::parse(page()).unwrap());
    let nets = Nets::new(&d);
    let net =
        nets.all.iter().position(|n| n.name == name).unwrap_or_else(|| panic!("no net {name}"));
    let t = trace(&d, &nets, net)?;
    // What is drawn is what is there, and it is easy to read.
    let drawn: Vec<_> = Nets::new(&t.design).all.iter().map(pins).collect();
    for n in t.signals.iter().flat_map(|s| &s.nets) {
        assert!(
            drawn.contains(&pins(&nets.all[n.net])),
            "{} is drawn wrong: {drawn:?}",
            nets.all[n.net].name
        );
    }
    let page = t.design.page(0);
    for (symbol, part) in page.symbols.iter().zip(&t.parts) {
        assert_eq!(symbol.field("Reference"), Some(d.parts[*part].reference.as_str()));
    }
    assert_eq!(page.symbols.len(), t.parts.len());
    assert_eq!(faults(&t.design, 0).count(FaultKind::Crossing), 0);
    Some(t)
}

#[test]
fn a_signal_goes_from_its_source_to_all_ends() {
    // It is the same from wherever one starts.
    for name in ["/D_P", "/FAR_P", "/STUB"] {
        let t = traced(name).unwrap();
        let s = &t.signals[0];
        assert_eq!(s.source.as_ref().unwrap().reference, "U1", "{name}");
        assert_eq!(s.nets.len(), 3);
        let ends: BTreeSet<&str> =
            s.nets.iter().flat_map(|n| &n.ends).map(|e| e.reference.as_str()).collect();
        assert_eq!(ends, BTreeSet::from(["U2", "U3"]));
    }
}

#[test]
fn a_part_that_is_not_fitted_ends_it() {
    let t = traced("/D_P").unwrap();
    let gaps: usize = t.signals[0].nets.iter().map(|n| n.gaps.len()).sum();
    assert_eq!(gaps, 1);
}

#[test]
fn a_pair_is_drawn_together() {
    let t = traced("/D_P").unwrap();
    assert_eq!(t.signals.len(), 2);
    assert_eq!(t.signals[1].nets[0].shunts.len(), 1, "the resistor to ground");
}

#[test]
fn supplies_are_no_signals() {
    assert!(traced("GND").is_none());
}
