use ecad_schematic::{Audience, Component, Design, Nets};
use std::sync::atomic::{AtomicU32, Ordering};

/// `Q` has two units of two pins each. Only the second one has a note and a footprint, and only
/// the first stands in the area.
const PAGE: &str = r#"(kicad_sch (version 20250610) (generator "test") (uuid "top") (paper "A4")
  (lib_symbols
    (symbol "T:Q" (property "Reference" "U") (property "ki_fp_filters" "SO*8* DIP*")
      (symbol "Q_1_1"
        (pin input line (at -5.08 0 0) (length 2.54) (name "IN") (number "2"))
        (pin output line (at 5.08 0 180) (length 2.54) (name "OUT") (number "1")))
      (symbol "Q_2_1"
        (pin input line (at -5.08 0 0) (length 2.54) (name "IN") (number "3"))
        (pin output line (at 5.08 0 180) (length 2.54) (name "OUT") (number "[4,5]")))))
  (rule_area (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp yes)
    (polyline (pts (xy 40 40) (xy 60 40) (xy 60 60) (xy 40 60)) (uuid "area")))
  (symbol (lib_id "T:Q") (at 50.8 50.8 0) (unit 1) (uuid "b")
    (property "Reference" "U1") (property "Value" "TWIN") (property "Footprint" "")
    (property "Note" "") (property private "Mine" "x"))
  (symbol (lib_id "T:Q") (at 101.6 50.8 0) (unit 2) (uuid "c")
    (property "Reference" "U1") (property "Value" "TWIN") (property "Footprint" "SO:SO-8")
    (property "Note" "${REFERENCE} is faster than ${U2:FOOTPRINT_NAME}, ${U2:EXCLUDE_FROM_BOM}"))
  (symbol (lib_id "T:Q") (at 101.6 101.6 0) (unit 1) (in_bom no) (uuid "d")
    (property "Reference" "U2") (property "Value" "TWIN") (property "Footprint" "SO:SO-8")))"#;

fn components(audience: Audience) -> Vec<Component> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let name = format!("ecad-parts-{}-{count}.kicad_sch", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, PAGE).unwrap();
    let design = Design::load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    design.components(&Nets::new(&design), audience)
}

#[test]
fn the_units_of_a_package_are_one_component() {
    let all = components(Audience::Board);
    assert_eq!(all.iter().map(|c| c.reference.as_str()).collect::<Vec<_>>(), ["U1", "U2"]);
    let c = &all[0];
    assert_eq!(c.footprint, "SO:SO-8");
    assert_eq!(c.fields[0], ("Note".to_owned(), "U1B is faster than SO-8, Excluded from BOM".to_owned()));
    assert!(!c.fields.iter().any(|(name, _)| name == "Mine"));
    assert_eq!(c.ids, ["c", "b"]);
    assert_eq!(c.filters, ["SO*8*", "DIP*"]);
    let pins = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    assert_eq!(
        c.units,
        [("A".to_owned(), pins(&["2", "1"])), ("B".to_owned(), pins(&["3", "4", "5"]))]
    );
    let mut numbers: Vec<_> = c.terminals.iter().map(|t| t.number.as_str()).collect();
    numbers.sort();
    assert_eq!(numbers, ["1", "2", "3", "4", "5"]);
    assert_eq!((c.sheet_path.as_str(), c.sheet_name.as_str()), ("/", "/"));
}

#[test]
fn areas_and_symbols_decide_what_is_left_out() {
    let all = components(Audience::Board);
    assert!(all[0].dnp && !all[1].dnp);
    assert!(all[0].in_bom && !all[1].in_bom);
    assert_eq!(components(Audience::PartsList).len(), 1);
}
