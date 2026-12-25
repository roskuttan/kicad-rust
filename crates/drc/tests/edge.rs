//! The board's outline, what is too close to it, and silkscreen.

use ecad_board::Board;
use ecad_drc::{Finding, Kind, check};
use std::path::Path;

const LAYERS: &str = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user)
    (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user) (35 "F.Fab" user))"#;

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

fn at(found: &Finding<Kind>) -> (i32, i32) {
    (found.at.x, found.at.y)
}

fn line(id: &str, layer: &str, from: &str, to: &str) -> String {
    let pen = "(stroke (width 0.1) (type solid))";
    format!(r#"(gr_line (start {from}) (end {to}) {pen} (layer "{layer}") (uuid "{id}"))"#)
}

/// A board of 20 by 10 mm.
fn frame() -> String {
    let pen = "(stroke (width 0.1) (type solid))";
    format!(r#"(gr_rect (start 0 0) (end 20 10) {pen} (fill no) (layer "Edge.Cuts") (uuid "e"))"#)
}

fn track(from: &str, to: &str) -> String {
    format!(r#"(segment (start {from}) (end {to}) (width 0.2) (layer "F.Cu") (net "") (uuid "a"))"#)
}

/// A part with one pad of 1 mm.
fn pad(x: f64, y: f64, layers: &str, more: &str) -> String {
    let pad = format!(r#"(pad "1" smd rect (at 0 0) (size 1 1) (layers {layers}) (uuid "a") {more})"#);
    format!(r#"(footprint "x" (layer "F.Cu") (uuid "f") (at {x} {y}) {pad})"#)
}

const EDGE: &str = "(rule edge (constraint edge_clearance (min 0.5mm)))";
const TOP: &str = r#""F.Cu" "F.Mask""#;

#[test]
fn copper_stays_away_from_the_edge() {
    let of = |items: &str| findings("edge", EDGE, &(frame() + items), &[Kind::CopperEdgeClearance]);
    // The middle of the outline's pen counts.
    let found = of(&track("5 0.4", "15 0.4"));
    let expected = "Board edge clearance violation (rule 'edge' clearance 0.5000 mm; actual 0.3000 mm)";
    assert_eq!(messages(&found), [expected]);
    assert!(found[0].items[0].uuid.ends_with('e') && found[0].items[1].uuid.ends_with('a'));
    assert_eq!((found[0].at.y, found[0].layer.as_deref()), (400_000, Some("F.Cu")));
    assert!(of(&track("5 0.6", "15 0.6")).is_empty());
    // A track across a corner has to move away from both sides, a pad is told only once.
    assert_eq!(messages(&of(&track("0.4 5", "5 0.4"))), [expected; 2]);
    let found = of(&track("0.5 0.4", "0.5 5"));
    assert_eq!(messages(&found), [expected]);
    let found = of(&pad(0.8, 0.9, TOP, ""));
    assert_eq!(messages(&found), [expected]);
    assert!(found[0].at.x < 800_000 && found[0].at.y > 400_000);
}

#[test]
fn some_pads_belong_to_the_edge() {
    let of = |more: &str| {
        let items = frame() + &pad(0.0, 5.0, TOP, more);
        findings("belong", EDGE, &items, &[Kind::CopperEdgeClearance]).len()
    };
    assert_eq!([of(""), of("(property pad_prop_castellated)")], [1, 0]);
}

#[test]
fn copper_outside_is_lost() {
    let of = |edge: &str, items: &str| {
        let found = findings("outside", "", &(edge.to_owned() + items), &[Kind::CopperOutsideBoard]);
        found.iter().map(|f| (f.message.clone(), at(f))).collect::<Vec<_>>()
    };
    let lost = pad(25.0, 5.0, TOP, "");
    let found = of(&frame(), &lost);
    assert_eq!((found.len(), found[0].1), (1, (25_000_000, 5_000_000)));
    assert!(of(&frame(), &pad(20.2, 5.0, TOP, "")).is_empty());
    // Nobody knows what is outside if the outline has a gap.
    assert!(of(&line("e", "Edge.Cuts", "0 0", "10 0"), &lost).is_empty());
}

#[test]
fn outlines_must_be_closed() {
    let of = |items: &str| findings("outline", "", items, &[Kind::InvalidOutline]);
    let edge = |id: &str, from: &str, to: &str| line(id, "Edge.Cuts", from, to);
    assert!(of(&frame()).is_empty());
    let found = of(&line("s", "F.SilkS", "2 2", "6 2"));
    assert_eq!(messages(&found), ["Board has malformed outline (no edges found on Edge.Cuts layer)"]);
    assert_eq!((at(&found[0]), found[0].items.len()), ((4_000_000, 2_000_000), 1));
    let three = edge("a", "0 0", "9 0") + &edge("b", "9 0", "9 9") + &edge("c", "9 9", "0 0.4");
    let found = of(&three);
    assert_eq!(messages(&found), ["Board has malformed outline (not a closed shape) (gap 0.3000 mm)"]);
    assert_eq!(at(&found[0]), (0, 200_000));
    let speck = r#"(gr_circle (center 5 5) (end 5.000001 5) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))"#;
    let found = of(&(frame() + speck));
    assert!(found[0].message.contains("(circle has null or very small radius: 1 nm)"), "{found:?}");
}

#[test]
fn outlines_must_not_cross() {
    let edge = |id: &str, from: &str, to: &str| line(id, "Edge.Cuts", from, to);
    let bow = edge("a", "0 0", "9 9") + &edge("b", "9 9", "9 0") + &edge("c", "9 0", "0 9") + &edge("d", "0 9", "0 0");
    let found = findings("cross", "", &bow, &[Kind::InvalidOutline]);
    assert_eq!(messages(&found), ["Board has malformed outline (self-intersecting)"]);
    assert_eq!(at(&found[0]), (4_500_000, 4_500_000));
}

const SILK: &[Kind] = &[Kind::SilkOverCopper, Kind::SilkOverlap, Kind::SilkEdgeClearance];

#[test]
fn silkscreen_is_cut_off() {
    let of = |rules: &str, items: &str| findings("silk", rules, &(frame() + items), SILK);
    let silk = |from: &str, to: &str| line("s", "F.SilkS", from, to);
    let kinds = |found: &[Finding<Kind>]| found.iter().map(|f| f.kind).collect::<Vec<_>>();
    assert!(of("", &silk("5 5", "8 5")).is_empty());
    let found = of("", &silk("5 5", "25 5"));
    assert_eq!((kinds(&found), at(&found[0])), (vec![Kind::SilkEdgeClearance], (20_000_000, 5_000_000)));
    let found = of("", &(silk("5 5", "8 5") + &pad(8.2, 5.0, TOP, "")));
    assert_eq!(messages(&found), ["Silkscreen clipped by solder mask"]);
    // Nothing is cut where the mask covers the copper.
    assert!(of("", &(silk("5 5", "8 5") + &pad(8.2, 5.0, r#""F.Cu""#, ""))).is_empty());
}

#[test]
fn silkscreen_can_have_rules() {
    let rule = "(rule ink (constraint silk_clearance (min 0.2mm)))";
    let text = |id: &str, y: f64| {
        let font = "(effects (font (size 1 1) (thickness 0.1)))";
        format!(r#"(gr_text "I" (at 5 {y}) (layer "F.SilkS") (uuid "{id}") {font})"#)
    };
    let of = |rules: &str, y: f64| findings("ink", rules, &(text("b", 5.0) + &text("a", y)), SILK);
    let found = of(rule, 6.2);
    assert_eq!((found.len(), found[0].kind), (1, Kind::SilkOverlap));
    assert!(found[0].message.starts_with("Silkscreen clearance (rule 'ink' clearance 0.2000 mm; actual 0."));
    assert!(found[0].items[0].uuid.ends_with('a') && found[0].items[1].uuid.ends_with('b'));
    assert!(of(rule, 7.0).is_empty() && of("", 6.2).is_empty());
}

#[test]
fn narrow_webs_of_mask_are_gone() {
    // Ink between two pads that are 0.2 mm apart.
    let pads = pad(5.0, 5.0, TOP, "") + &pad(6.2, 5.0, TOP, "").replace(r#"(uuid "f")"#, r#"(uuid "g")"#);
    let ink = line("s", "F.SilkS", "5.6 4.8", "5.6 5.2").replace("0.1", "0.05");
    let of = |web: f64| {
        let setup = format!("(setup (solder_mask_min_width {web}))");
        findings("webs", "", &(setup + &frame() + &pads + &ink), SILK)
    };
    assert!(of(0.0).is_empty() && of(0.1).is_empty());
    let found = of(0.3);
    assert_eq!(messages(&found), ["Silkscreen clipped by solder mask"]);
    assert_eq!((found[0].items.len(), found[0].layer.as_deref()), (1, Some("F.SilkS")));
}
