//! Footprints on the board against the same ones in their library.

use common::{at, findings, messages};
use ecad_drc::{Finding, Kind};
use std::fs;
use std::path::Path;

mod common;

const BODY: &str = r#"(attr smd)
    (fp_line (start -2 -1) (end 2 -1) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
    (fp_line (start -2 1) (end 2 1) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
    (fp_arc (start -2 -1) (mid -3 0) (end -2 1) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
    (pad "1" smd rect (at -1.5 0) (size 1 0.8) (layers "F.Cu" "F.Mask"))
    (pad "2" smd trapezoid (at 1.5 0) (size 1 0.8) (rect_delta 0.2 0) (layers "F.Cu" "F.Mask"))"#;

/// The same on the back of a board, turned by 90 degrees and with the lines the other way round.
const ON_THE_BACK: &str = r#"(attr smd)
    (pad "2" smd trapezoid (at 1.5 0 90) (size 1 0.8) (rect_delta 0.2 0) (layers "B.Cu" "B.Mask"))
    (fp_line (start 2 -1) (end -2 -1) (stroke (width 0.12) (type solid)) (layer "B.SilkS"))
    (fp_arc (start -2 1) (mid -3 0) (end -2 -1) (stroke (width 0.12) (type solid)) (layer "B.SilkS"))
    (fp_line (start -2 1) (end 2 1) (stroke (width 0.2) (type solid)) (layer "B.SilkS"))
    (pad "1" smd rect (at -1.5 0 270) (size 1 0.8) (layers "B.Cu" "B.Mask"))"#;

/// Checks a board whose project has a library `Own` with the part `Part`, and three broken ones.
fn check(name: &str, items: &str) -> Vec<Finding<Kind>> {
    let name = format!("library-{name}");
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(&name);
    fs::create_dir_all(folder.join("own.pretty")).unwrap();
    let part = format!(r#"(footprint "Part" (version 20241229) (generator "test") (layer "F.Cu") {BODY})"#);
    fs::write(folder.join("own.pretty/Part.kicad_mod"), part).unwrap();
    fs::write(folder.join("own.pretty/Broken.kicad_mod"), "(footprint").unwrap();
    let row = |name: &str, uri: &str, more: &str| {
        format!(r#"(lib (name "{name}") (type "KiCad") (uri "{uri}") (options "") (descr ""){more})"#)
    };
    let own = "${KIPRJMOD}/own.pretty";
    let rows = row("Own", own, "") + &row("Off", own, " (disabled)") + &row("Gone", "${KIPRJMOD}/gone.pretty", "");
    fs::write(folder.join("fp-lib-table"), format!("(fp_lib_table (version 7) {rows})")).unwrap();
    findings(&format!("{name}/board"), "", items, &[Kind::LibFootprintIssues, Kind::LibFootprintMismatch])
}

fn part(id: &str, place: &str, body: &str) -> String {
    let name = r#"(property "Reference" "R1" (at 0 5 0) (layer "F.SilkS"))"#;
    format!(r#"(footprint "{id}" {place} (uuid "part") {name} {body})"#)
}

const FRONT: &str = r#"(layer "F.Cu") (at 10 20)"#;

/// What differs if this is changed in the part on the board.
fn changed(name: &str, from: &str, to: &str) -> Vec<String> {
    assert!(BODY.contains(from), "{from}");
    let found = check(name, &part("Own:Part", FRONT, &BODY.replace(from, to)));
    assert!(found.len() < 2);
    found.into_iter().next().map_or(Vec::new(), |f| f.details)
}

#[test]
fn the_same_footprint_is_fine_wherever_it_lies() {
    assert!(check("front", &part("Own:Part", FRONT, BODY)).is_empty());
    let turned = BODY.replace("(at -1.5 0)", "(at -1.5 0 30)").replace("(at 1.5 0)", "(at 1.5 0 30)");
    assert!(check("turned", &part("Own:Part", r#"(layer "F.Cu") (at 10 20 30)"#, &turned)).is_empty());
    let back = part("Own:Part", r#"(layer "B.Cu") (at 10 20 90)"#, ON_THE_BACK);
    assert_eq!(check("back", &back.replace("0.2)", "0.12)")).len(), 0);
}

#[test]
fn what_differs_is_listed() {
    let found = check("back-wide", &part("Own:Part", r#"(layer "B.Cu") (at 10 20 90)"#, ON_THE_BACK));
    assert!(found.is_empty(), "the width of printed lines does not matter: {found:?}");
    let body = BODY.replace("(at 1.5 0)", "(at 1.6 0)").replace("(size 1 0.8)", "(size 1 0.9)");
    let found = check("two-pads", &part("Own:Part", FRONT, &body));
    assert_eq!(messages(&found), ["Footprint 'Part' does not match copy in library 'Own'"]);
    assert_eq!(found[0].kind, Kind::LibFootprintMismatch);
    let wanted = [
        "Pad 1 size differs on layer F.Cu.",
        "Pad 2 position differs.",
        "Pad 2 size differs on layer F.Cu.",
    ];
    assert_eq!(found[0].details, wanted);
}

#[test]
fn each_kind_of_change_has_its_words() {
    assert_eq!(changed("mounting", "(attr smd)", "(attr through_hole)"), ["Footprint types differ."]);
    assert_eq!(changed("arc", "(mid -3 0)", "(mid -2.9 0)"), ["Arc of R1 on F.Silkscreen differs."]);
    let line = BODY.lines().nth(1).unwrap();
    let counted = ["Graphic item count differs: 2 on the board, 3 in the library."];
    assert_eq!(changed("less", line, ""), counted);
    let numbers = ["Pad 7 is not in the library.", "Pad 1 of the library is missing."];
    assert_eq!(changed("number", r#"(pad "1""#, r#"(pad "7""#), numbers);
    let layers = r#"0.8) (layers "F.Cu" "F.Mask")"#;
    let lines = "Segment of R1 on F.Silkscreen differs (2 times).";
    assert_eq!(changed("lines", "(end 2 ", "(end 2.1 "), [lines]);
    assert_eq!(changed("layers", layers, r#"0.8) (layers "F.Cu")"#), ["Pad 1 layers differ."]);
    let skew = ["Pad 2 trapezoid delta differs on layer F.Cu."];
    assert_eq!(changed("skew", "(rect_delta 0.2 0)", "(rect_delta 0 0.2)"), skew);
}

#[test]
fn half_a_turn_only_matters_for_pads_that_look_different_then() {
    assert!(changed("half-rect", "(at -1.5 0)", "(at -1.5 0 180)").is_empty());
    assert_eq!(changed("half-skew", "(at 1.5 0)", "(at 1.5 0 180)"), ["Pad 2 orientation differs."]);
    assert_eq!(changed("quarter", "(at -1.5 0)", "(at -1.5 0 90)"), ["Pad 1 orientation differs."]);
}

#[test]
fn what_belongs_to_the_design_may_differ() {
    let own = r#"(attr smd dnp) (clearance 0.3) (property "Value" "10k" (at 0 5 0) (layer "F.Fab")
        (effects (font (size 1 1) (thickness 0.15))))"#;
    assert!(changed("design", "(attr smd)", own).is_empty());
}

#[test]
fn missing_libraries_and_footprints_are_told() {
    let ids = ["None:Part", "Off:Part", "Own:Other", "Own:Broken", "Gone:Part"];
    let all: String = ids.map(|id| part(id, FRONT, BODY)).concat();
    let found = check("missing", &all);
    assert!(found.iter().all(|f| f.kind == Kind::LibFootprintIssues && f.details.is_empty()));
    let words = messages(&found);
    assert_eq!(words.len(), 5);
    let has = |start: &str| assert!(words.iter().any(|w| w.starts_with(start)), "{start}: {words:?}");
    has("The current configuration does not include the footprint library 'None'");
    has("The footprint library 'Off' is not enabled in the current configuration");
    has("Footprint 'Other' not found in library 'Own'");
    has("Footprint 'Broken' of library 'Own' cannot be read: ");
    has("The footprint library 'Gone' was not found at '");
    // In the middle of the part, not at its origin.
    let (x, y) = at(&found[0]);
    assert!((x - 9_500_000).abs() < 10 && y == 20_000_000, "{x} {y}");
}

#[test]
fn footprints_made_on_the_board_have_no_library() {
    assert!(check("own", &part("Part", FRONT, BODY)).is_empty());
}

#[test]
fn libraries_of_the_program_count_too() {
    let found = check("built-in", &part("Resistor_SMD:R_0603_1608Metric", FRONT, BODY));
    assert_eq!(found[0].kind, Kind::LibFootprintMismatch);
    assert!(found[0].details.iter().any(|d| d.starts_with("Graphic item count differs: 3 on the board")));
}

#[test]
fn a_keyword_made_net_ties_in_old_files() {
    let pads = r#"(pad "1" smd rect (at -1.5 0) (size 1 0.8) (layers "F.Cu"))
        (pad "2" smd rect (at 1.5 0) (size 1 0.8) (layers "F.Cu"))"#;
    let tie = format!(r#"(tags "net tie") (attr smd) {pads}"#);
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("library-ties/own.pretty");
    fs::create_dir_all(&folder).unwrap();
    for (name, version) in [("Old", 20211014), ("New", 20241229)] {
        let file = format!(r#"(footprint "{name}" (version {version}) (generator "test") (layer "F.Cu") {tie})"#);
        fs::write(folder.join(name).with_extension("kicad_mod"), file).unwrap();
    }
    let on_board = |groups: &str| {
        let found = check("ties", &["Own:Old", "Own:New"].map(|id| part(id, FRONT, &(groups.to_owned() + &tie))).concat());
        found.iter().map(|f| (f.message.clone(), f.details.clone())).collect::<Vec<_>>()
    };
    let differs = |name: &str| {
        let message = format!("Footprint '{name}' does not match copy in library 'Own'");
        (message, vec!["Net tie pad groups differ.".to_owned()])
    };
    assert_eq!(on_board(r#"(net_tie_pad_groups "1, 2")"#), [differs("New")]);
    assert_eq!(on_board(""), [differs("Old")]);
}
