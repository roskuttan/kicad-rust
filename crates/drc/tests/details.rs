//! Copper that is too thin or badly joined, holes in the stack of the board, texts, and rules that
//! few boards have.

mod common;

use common::{at, findings, messages};
use ecad_drc::{Finding, Kind};

fn track(id: &str, from: (f64, f64), to: (f64, f64), width: f64) -> String {
    let ends = format!("(start {} {}) (end {} {})", from.0, from.1, to.0, to.1);
    format!(r#"(segment {ends} (width {width}) (layer "F.Cu") (net "A") (uuid "{id}"))"#)
}

/// A square pad of 1 mm on the front.
fn pad(id: &str, x: f64, y: f64) -> String {
    let look = r#"smd rect (at 0 0) (size 1 1) (layers "F.Cu")"#;
    let pad = format!(r#"(pad "1" {look} (net "A") (uuid "{id}"))"#);
    format!(r#"(footprint "x" (layer "F.Cu") (uuid "f{id}") (at {x} {y}) {pad})"#)
}

/// A zone with copper of this shape.
fn zone(corners: &[(f64, f64)]) -> String {
    let points: String = corners.iter().map(|(x, y)| format!("(xy {x} {y})")).collect();
    format!(
        r#"(zone (net "A") (layer "F.Cu") (uuid "a") (connect_pads (clearance 0.5)) (min_thickness 0.25)
        (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts {points}))
        (filled_polygon (layer "F.Cu") (pts {points})))"#
    )
}

#[test]
fn pads_need_enough_bridges_to_their_zone() {
    // A gap of 0.5 mm around the pad, cut open along the line at -1, with a bridge on the left and
    // maybe one on the right.
    let around = |has_two: bool| {
        let mut all = vec![(-5.0, -1.0), (-5.0, -5.0), (5.0, -5.0), (5.0, 5.0), (-5.0, 5.0), (-5.0, -1.0)];
        all.extend([(-1.0, -1.0), (-1.0, -0.25), (-0.4, -0.25), (-0.4, 0.25), (-1.0, 0.25), (-1.0, 1.0)]);
        all.push((1.0, 1.0));
        if has_two {
            all.extend([(1.0, 0.25), (0.4, 0.25), (0.4, -0.25), (1.0, -0.25)]);
        }
        all.extend([(1.0, -1.0), (-1.0, -1.0)]);
        zone(&all) + &pad("1", 0.0, 0.0)
    };
    let of = |has_two| findings("bridges", "", &around(has_two), &[Kind::StarvedThermal]);
    let found = of(false);
    let message = "Thermal relief connection to zone incomplete (layer F.Cu; board setup constraints zone fill \
        strategy min spoke count 2; actual 1)";
    assert_eq!(messages(&found), [message]);
    assert_eq!(found[0].items.len(), 2);
    assert!(of(true).is_empty());
}

#[test]
fn copper_can_have_necks() {
    let halves = |half: f64| {
        let (low, high) = (2.0 - half, 2.0 + half);
        let upper = [(0.0, 0.0), (4.0, 0.0), (4.0, low), (6.0, low), (6.0, 0.0), (10.0, 0.0)];
        let lower = [(10.0, 4.0), (6.0, 4.0), (6.0, high), (4.0, high), (4.0, 4.0), (0.0, 4.0)];
        zone(&[upper, lower].concat())
    };
    let of = |min: f64, items: &str| {
        let rule = format!("(rule thin (constraint connection_width (min {min}mm)))");
        findings("necks", &rule, items, &[Kind::ConnectionWidth])
    };
    let found = of(0.2, &halves(0.05));
    let message = "Copper connection too narrow (rule 'thin' minimum connection width 0.2000 mm; \
        actual 0.1000 mm) (F.Cu)";
    // Once for both ends of the neck.
    assert_eq!(messages(&found), [message]);
    assert_eq!(found[0].at.y, 2_000_000);
    assert_eq!((found[0].wanted, found[0].actual), (Some(200_000), Some(100_000)));
    assert!(of(0.05, &halves(0.05)).is_empty());
    assert!(of(0.2, &halves(0.15)).is_empty());
    // A track along the neck makes it wider.
    let helped = halves(0.05) + &track("t", (3.0, 2.0), (7.0, 2.0), 0.5);
    assert!(of(0.2, &helped).is_empty());
}

const FOUR: &str = r#"(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)
    (25 "Edge.Cuts" user))"#;

/// A board with four copper layers and soft insulation next to the outer ones.
fn stack() -> String {
    let copper = |name: &str| format!(r#"(layer "{name}" (type "copper") (thickness 0.035))"#);
    let between = |n: u32, kind: &str, thick: f64| {
        format!(r#"(layer "dielectric {n}" (type "{kind}") (thickness {thick}))"#)
    };
    let outer = copper("F.Cu") + &between(1, "prepreg", 0.1) + &copper("In1.Cu");
    let inner = between(2, "core", 1.2) + &copper("In2.Cu") + &between(3, "prepreg", 0.1);
    format!("{FOUR} (setup (stackup {outer}{inner}{}))", copper("B.Cu"))
}

fn micro(id: &str, top: &str, bottom: &str) -> String {
    let layers = format!(r#"(layers "{top}" "{bottom}")"#);
    format!(r#"(via micro (at 0 0) (size 0.3) (drill 0.1) {layers} (net "A") (uuid "{id}"))"#)
}

#[test]
fn a_laser_drills_through_one_soft_layer() {
    let kinds = [
        Kind::MicroviaCrossesCore,
        Kind::MicroviaSpansDielectrics,
        Kind::MicroviaStackDepth,
        Kind::MicroviaStackNotFilled,
    ];
    let of = |items: &str| -> Vec<Kind> {
        findings("laser", "", &(stack() + items), &kinds).iter().map(|f| f.kind).collect()
    };
    assert!(of(&micro("a", "F.Cu", "In1.Cu")).is_empty());
    assert_eq!(of(&micro("a", "In1.Cu", "In2.Cu")), [Kind::MicroviaCrossesCore]);
    let deep = of(&micro("a", "F.Cu", "In2.Cu"));
    assert!(deep.contains(&Kind::MicroviaSpansDielectrics), "{deep:?}");
}

#[test]
fn deep_holes_have_to_be_wide() {
    let of = |max: f64| {
        let rule = format!("(rule deep (constraint hole_aspect_ratio (max {max})))");
        let via = r#"(via (at 0 0) (size 0.4) (drill 0.2) (layers "F.Cu" "B.Cu") (net "A") (uuid "v"))"#;
        findings("deep", &rule, &(stack() + via), &[Kind::HoleAspectRatio])
    };
    // 1.54 mm of board.
    assert_eq!(messages(&of(7.5)), ["Aspect ratio 7.70 exceeds the 7.50 limit"]);
    assert!(of(8.0).is_empty());
}

#[test]
fn texts_have_values_for_all_their_variables() {
    let kinds = [Kind::UnresolvedVariable, Kind::GenericWarning, Kind::GenericError];
    let of = |more: &str| findings("words", "", more, &kinds);
    let text = |words: &str| {
        let look = r#"(at 1 2) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.1)))"#;
        format!(r#"(gr_text "{words}" {look} (uuid "a"))"#)
    };
    let open = of(&text("made by ${NOBODY_KNOWS}"));
    assert_eq!(messages(&open), ["Unresolved text variable"]);
    assert_eq!((at(&open[0]), open[0].layer.as_deref()), ((1_000_000, 2_000_000), Some("F.SilkS")));
    let known = r#"(property "NOBODY_KNOWS" "me")"#;
    assert!(of(&(known.to_owned() + &text("made by ${NOBODY_KNOWS}"))).is_empty());
    assert!(of(&text(r"\\${NOBODY_KNOWS}")).is_empty());
    let noted = of(&text("R1 ${DRC_WARNING check this} ${NOBODY_KNOWS}"));
    assert_eq!(messages(&noted), ["check this"]);
    assert_eq!(noted[0].kind, Kind::GenericWarning);
    assert_eq!(of(&text("${DRC_ERROR wrong part}"))[0].kind, Kind::GenericError);
    // The title block around the board.
    let title = r#"(title_block (title "${NOBODY_KNOWS}"))"#;
    let framed = of(title);
    assert_eq!(messages(&framed), ["Unresolved text variable (in drawing sheet)"]);
    assert!(framed[0].items.is_empty() && framed[0].layer.is_none());
    assert!(of(&(known.to_owned() + title)).is_empty());
}

#[test]
fn rules_can_say_what_has_to_be_true() {
    let rules = r#"(rule wide (constraint assertion "A.Width >= 0.3mm") (condition "A.Type == 'Track'"))"#;
    let of = |width| {
        let line = track("t", (0.0, 0.0), (5.0, 0.0), width);
        findings("truth", rules, &line, &[Kind::AssertionFailure])
    };
    let found = of(0.2);
    assert_eq!(messages(&found), ["Assertion failure (rule 'wide')"]);
    assert_eq!((found[0].rule.as_deref(), found[0].layer.as_deref()), (Some("wide"), Some("F.Cu")));
    assert!(of(0.3).is_empty());
}

#[test]
fn boards_can_lack_a_copper_layer() {
    let lost = r#"(segment (start 0 0) (end 5 0) (width 0.2) (layer "In1.Cu") (net "A") (uuid "t"))"#;
    let of = |items: &str| findings("lost", "", items, &[Kind::ItemOnDisabledLayer]);
    assert_eq!(messages(&of(lost)), ["Item on a disabled copper layer (layer In1.Cu)"]);
    assert!(of(&(FOUR.to_owned() + lost)).is_empty());
}

#[test]
fn net_classes_name_things_that_exist() {
    let classes = r#"[{"name": "Default"}, {"name": "Fast", "tuning_profile": "gone"},
        {"name": "Slow", "tuning_profile": "here"}, {"name": "odd\\"}]"#;
    let profiles = r#"{"tuning_profiles_impedance_geometric": [{"profile_name": "here", "layer_entries": []}]}"#;
    let project = format!(r#"{{"net_settings": {{"classes": {classes}}}, "tuning_profiles": {profiles}}}"#);
    std::fs::write(format!("{}/classes.kicad_pro", env!("CARGO_TARGET_TMPDIR")), project).unwrap();
    let found = findings("classes", "", "", &[Kind::MissingTuningProfile, Kind::GenericWarning]);
    let odd = r"Net class 'odd\' cannot be used in rules; its clearance and width are not checked";
    let mut all = messages(&found);
    all.sort_unstable();
    assert_eq!(all, ["Missing tuning profile (Net Class: Fast, Tuning Profile: gone)", odd]);
}

#[test]
fn tracks_can_bend_too_sharply() {
    let rules = "(rule bend (constraint track_angle (min 90)))";
    let bend = |x: f64, y: f64| {
        track("a", (0.0, 0.0), (5.0, 0.0), 0.2) + &track("b", (5.0, 0.0), (x, y), 0.2)
    };
    let of = |items: &str| findings("bend", rules, items, &[Kind::TrackAngle]);
    let found = of(&bend(2.0, 3.0));
    assert_eq!(messages(&found), ["Track angle (rule 'bend' min angle 90.0°; actual 45.0°)"]);
    assert_eq!(at(&found[0]), (5_000_000, 0));
    assert!(of(&bend(5.0, 3.0)).is_empty());
    // In a pad it does not matter.
    assert!(of(&(bend(2.0, 3.0) + &pad("1", 5.0, 0.0))).is_empty());
    // A track that ends on another one leaves on both sides of it.
    let branch = track("a", (0.0, 0.0), (6.0, 0.0), 0.2) + &track("b", (3.0, 0.0), (5.0, 2.0), 0.2);
    assert_eq!(messages(&of(&branch)), ["Track angle (rule 'bend' min angle 90.0°; actual 45.0°)"]);
}

#[test]
fn pieces_of_a_track_can_be_too_short() {
    let rules = "(rule piece (constraint track_segment_length (min 1mm) (max 4mm)))";
    let of = |length: f64| -> Vec<Finding<Kind>> {
        let line = track("t", (0.0, 0.0), (length, 0.0), 0.2);
        findings("piece", rules, &line, &[Kind::TrackSegmentLength])
    };
    let short = of(0.5);
    assert_eq!(messages(&short), ["Track segment length (rule 'piece' min length 1.0000 mm; actual 0.5000 mm)"]);
    assert_eq!(at(&short[0]), (250_000, 0));
    assert_eq!(messages(&of(5.0)), ["Track segment length (rule 'piece' max length 4.0000 mm; actual 5.0000 mm)"]);
    assert!(of(2.0).is_empty());
}

#[test]
fn sharp_points_of_copper_can_break_off() {
    let of = |tip: f64| {
        let body = [(0.0, 0.0), (4.0, 0.0), (4.0, 1.0), (tip, 1.3), (4.0, 1.6), (4.0, 3.0), (0.0, 3.0)];
        findings("sharp", "", &zone(&body), &[Kind::CopperSliver])
    };
    let found = of(8.0);
    assert_eq!(messages(&found), ["Copper sliver (F.Cu)"]);
    assert_eq!(at(&found[0]), (8_000_000, 1_300_000));
    assert!(of(5.0).is_empty());
}

#[test]
fn stitching_the_same_place_twice_is_no_good() {
    let area = |id: &str, net: &str, x: i32| {
        let points = format!("(xy {x} 0) (xy {} 0) (xy {} 4) (xy {x} 4)", x + 4, x + 4);
        let head = format!(r#"(uuid "{id}") (type via_stitch) (name "s") (layer "F.Cu")"#);
        format!(r#"(generated {head} (net_name "{net}") (outline (pts {points})) (members))"#)
    };
    let nets = r#"(net 1 "A") (net 2 "B")"#;
    let of = |a: &str, b: &str| {
        findings("stitch", "", &format!("{nets}{a}{b}"), &[Kind::ViaStitchOverlap])
    };
    let found = of(&area("a", "A", 0), &area("b", "A", 2));
    assert_eq!(messages(&found), ["Via-stitching zones overlap for same net"]);
    assert_eq!((at(&found[0]), found[0].items.len()), ((3_000_000, 2_000_000), 2));
    assert!(of(&area("a", "A", 0), &area("b", "B", 2)).is_empty());
    assert!(of(&area("a", "A", 0), &area("b", "A", 5)).is_empty());
}
