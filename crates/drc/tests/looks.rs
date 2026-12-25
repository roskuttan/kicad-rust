//! Courtyards, texts and lines.

use ecad_board::Board;
use ecad_drc::{Finding, Kind, check};
use std::path::Path;

const LAYERS: &str = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user)
    (25 "Edge.Cuts" user) (29 "B.CrtYd" user) (31 "F.CrtYd" user))"#;

/// What is found on a board that has a file with these rules next to it.
fn findings(name: &str, rules: &str, items: &str, wanted: &[Kind]) -> Vec<Finding<Kind>> {
    let mut board = Board::parse(format!("(kicad_pcb (version 20260206) {LAYERS} {items})")).unwrap();
    board.path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name).with_extension("kicad_pcb");
    std::fs::write(board.path.with_extension("kicad_dru"), format!("(version 1) {rules}")).unwrap();
    let checked = check(board, true);
    assert!(checked.rule_error.is_none());
    checked.findings.into_iter().filter(|f| wanted.contains(&f.kind)).collect()
}

fn messages(found: &[Finding<Kind>]) -> Vec<&str> {
    found.iter().map(|f| &f.message[..]).collect()
}

const COURTYARDS: &[Kind] = &[
    Kind::MissingCourtyard,
    Kind::MalformedCourtyard,
    Kind::CourtyardsOverlap,
    Kind::PthInsideCourtyard,
    Kind::NpthInsideCourtyard,
];

/// A part with a square courtyard of 4 mm around `x`, on one side.
fn part(id: &str, x: f64, layer: &str, more: &str) -> String {
    let room = format!(r#"(fp_rect (start -2 -2) (end 2 2) (stroke (width 0.05) (type solid)) (layer "{layer}"))"#);
    format!(r#"(footprint "x" (layer "F.Cu") (uuid "{id}") (at {x} 0) {room} {more})"#)
}

#[test]
fn courtyards_must_not_overlap() {
    let two = |x: f64, layer: &str| {
        let items = part("b", 0.0, "F.CrtYd", "") + &part("a", x, layer, "");
        findings("overlap", "", &items, COURTYARDS)
    };
    let found = two(3.0, "F.CrtYd");
    assert_eq!(messages(&found), ["Courtyards overlap"]);
    // In the middle of what both cover. The first is the one with the lower id.
    assert_eq!((found[0].at.x, found[0].at.y), (1_500_000, 0));
    assert!(found[0].items[0].uuid.ends_with('a') && found[0].items[1].uuid.ends_with('b'));
    assert_eq!(found[0].layer.as_deref(), Some("F.CrtYd"));
    assert!(two(4.0, "F.CrtYd").is_empty());
    assert!(two(3.0, "B.CrtYd").is_empty());
}

#[test]
fn rules_can_ask_for_more_room() {
    let rule = "(rule apart (constraint courtyard_clearance (min 1mm)))";
    let items = part("a", 0.0, "F.CrtYd", "") + &part("b", 4.5, "F.CrtYd", "");
    let found = findings("room", rule, &items, COURTYARDS);
    assert_eq!(messages(&found), ["Courtyards overlap (rule 'apart' clearance 1.0000 mm; actual 0.5100 mm)"]);
}

#[test]
fn courtyards_must_be_there_and_closed() {
    let line = |a: &str, b: &str| {
        format!(r#"(fp_line (start {a}) (end {b}) (stroke (width 0.05) (type solid)) (layer "F.CrtYd"))"#)
    };
    let of = |more: &str| {
        let part = format!(r#"(footprint "x" (layer "F.Cu") (uuid "a") (at 0 0) {more})"#);
        findings("closed", "", &part, COURTYARDS)
    };
    assert_eq!(messages(&of("")), ["Footprint has no courtyard defined"]);
    assert!(of("(attr smd allow_missing_courtyard)").is_empty());
    let open = of(&(line("0 0", "2 0") + &line("2 0", "2 2") + &line("2 2", "0 0.4")));
    assert_eq!(messages(&open), ["Footprint has malformed courtyard (not a closed shape)"]);
    assert_eq!((open[0].at.x, open[0].at.y), (0, 200_000));
    let crossed = of(&(line("0 0", "2 2") + &line("2 2", "2 0") + &line("2 0", "0 2") + &line("0 2", "0 0")));
    assert_eq!(messages(&crossed), ["Footprint has malformed courtyard (self-intersecting)"]);
}

#[test]
fn holes_in_the_room_of_others() {
    let hole = |kind: &str, more: &str| {
        let drill = r#"(size 1 1) (drill 0.8) (layers "*.Cu")"#;
        let pad = format!(r#"(pad "1" {kind} circle (at 3 0) {drill} {more})"#);
        let items = part("a", 0.0, "F.CrtYd", &pad) + &part("b", 5.0, "B.CrtYd", "");
        findings("holes", "", &items, COURTYARDS)
    };
    let found = hole("thru_hole", "");
    assert_eq!(messages(&found), ["PTH inside courtyard"]);
    assert_eq!(found[0].layer.as_deref(), Some("B.CrtYd"));
    assert_eq!(messages(&hole("np_thru_hole", "")), ["NPTH inside courtyard"]);
    assert!(hole("thru_hole", "(property pad_prop_heatsink)").is_empty());
}

const LINES: &[Kind] =
    &[Kind::LineWidth, Kind::TextHeight, Kind::MirroredTextOnFrontLayer, Kind::NonmirroredTextOnBackLayer];

const SIZES: &str = "(rule lines (constraint line_width (min 0.12mm) (max 0.5mm)))
    (rule texts (constraint text_height (min 0.8mm)))";

fn text(words: &str, layer: &str, height: f64, pen: f64, more: &str) -> String {
    let font = format!("(font (size {height} {height}) (thickness {pen}))");
    format!(r#"(gr_text "{words}" (at 5 5) (layer "{layer}") (uuid "t") (effects {font} {more}))"#)
}

#[test]
fn texts_must_be_large_enough() {
    let of = |items: &str| findings("texts", SIZES, items, LINES);
    assert!(of(&text("fine", "F.SilkS", 1.0, 0.15, "")).is_empty());
    let found = of(&text("small", "F.SilkS", 0.6, 0.1, ""));
    let expected = [
        "Text height out of range (rule 'texts' min height 0.8000 mm; actual 0.6000 mm)",
        "Line width out of range (rule 'lines' min thickness 0.1200 mm; actual 0.1000 mm)",
    ];
    assert_eq!(messages(&found), expected);
    assert!(of(&text("", "F.SilkS", 0.6, 0.1, "")).is_empty());
    // What lies next to the board is not printed.
    let edge = |x: f64| {
        let pen = "(stroke (width 0.15) (type solid))";
        format!(r#"(gr_rect (start {x} 0) (end {} 10) {pen} (layer "Edge.Cuts"))"#, x + 10.0)
    };
    let small = text("small", "F.SilkS", 0.6, 0.15, "");
    assert_eq!([edge(0.0), edge(20.0)].map(|e| of(&(e + &small)).len()), [1, 0]);
}

#[test]
fn texts_are_mirrored_in_back_only() {
    let of = |layer: &str, more: &str| {
        let found = findings("mirrored", SIZES, &text("words", layer, 1.0, 0.15, more), LINES);
        found.iter().map(|f| f.kind).collect::<Vec<_>>()
    };
    let mirror = "(justify mirror)";
    assert_eq!(of("F.SilkS", mirror), [Kind::MirroredTextOnFrontLayer]);
    assert_eq!(of("B.SilkS", ""), [Kind::NonmirroredTextOnBackLayer]);
    assert!(of("F.SilkS", "").is_empty() && of("B.SilkS", mirror).is_empty());
}

#[test]
fn lines_have_limits() {
    let of = |width: f64, more: &str| {
        let pen = format!("(stroke (width {width}) (type solid))");
        let items = format!(r#"(gr_circle (center 0 0) (end 2 0) {pen} {more} (layer "F.SilkS"))"#);
        findings("lines", SIZES, &items, LINES)
    };
    let found = of(0.1, "");
    assert_eq!(messages(&found), ["Line width out of range (rule 'lines' min width 0.1200 mm; actual 0.1000 mm)"]);
    let found = of(0.6, "");
    assert_eq!(messages(&found), ["Line width out of range (rule 'lines' max width 0.5000 mm; actual 0.6000 mm)"]);
    assert!(of(0.2, "").is_empty() && of(0.1, "(fill yes)").is_empty());
}

#[test]
fn letters_of_other_fonts_are_measured() {
    // An L whose strokes are 0.2 mm wide.
    let letter = "(xy 0 0) (xy 0.2 0) (xy 0.2 1) (xy 0.8 1) (xy 0.8 1.2) (xy 0 1.2)";
    let font = r#"(font (face "Some Sans") (size 1 1) (thickness 0.15))"#;
    let cache = format!(r#"(render_cache "L" 0 (polygon (pts {letter})))"#);
    let text = format!(r#"(gr_text "L" (at 0 0) (layer "F.SilkS") (uuid "t") (effects {font}) {cache})"#);
    let of = |min: &str| {
        let rule = format!("(rule lines (constraint line_width (min {min})))");
        findings("letters", &rule, &text, LINES).len()
    };
    assert_eq!([of("0.15mm"), of("0.25mm")], [0, 1]);
}
