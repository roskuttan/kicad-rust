//! Solder mask, forbidden areas, and pads that cannot be made.

mod common;

use common::{at, findings, messages};
use ecad_drc::Kind;

/// A part with these pads.
fn part(id: &str, x: f64, more: &str) -> String {
    format!(r#"(footprint "x" (layer "F.Cu") (uuid "{id}") (at {x} 0) {more})"#)
}

/// A pad of 1 mm in the middle of a part.
fn pad(id: &str, x: f64, net: &str) -> String {
    let look = r#"smd rect (size 1 1) (layers "F.Cu" "F.Mask")"#;
    format!(r#"(pad "{id}" {look} (at {x} 0) (net "{net}") (uuid "{id}"))"#)
}

fn track(id: &str, net: &str, y: f64) -> String {
    let ends = format!("(start -5 {y}) (end 5 {y})");
    format!(r#"(segment {ends} (width 0.2) (layer "F.Cu") (net "{net}") (uuid "{id}"))"#)
}

#[test]
fn openings_need_a_web_of_mask_between_them() {
    let of = |web: f64, items: &str| {
        let setup = format!("(setup (pad_to_mask_clearance 0.05) (solder_mask_min_width {web}))");
        findings("web", "", &(setup + items), &[Kind::SolderMaskBridge])
    };
    // 0.2 mm of copper distance leave 0.1 mm of mask.
    let two = |net: &str| part("a", 0.0, &pad("1", 0.0, "A")) + &part("b", 1.2, &pad("2", 0.0, net));
    let found = of(0.15, &two("B"));
    assert_eq!(messages(&found), ["Front solder mask aperture bridges items with different nets"]);
    assert_eq!((at(&found[0]).0, found[0].layer.as_deref()), (600_000, Some("F.Mask")));
    assert_eq!(found[0].rule.as_deref(), Some("board setup solder mask min width"));
    assert!(of(0.05, &two("B")).is_empty());
    assert!(of(0.15, &two("A")).is_empty());
    let one = |attr: &str| part("a", 0.0, &(pad("1", 0.0, "A") + &pad("2", 1.2, "B") + attr));
    assert_eq!(of(0.15, &one("")).len(), 1);
    assert!(of(0.15, &one("(attr smd allow_soldermask_bridges)")).is_empty());
}

#[test]
fn solder_joins_what_an_opening_lays_bare() {
    let of = |items: &str| findings("bare", "", items, &[Kind::SolderMaskBridge]);
    let wide = "(setup (pad_to_mask_clearance 0.3))";
    let next_to = |y: f64| format!("{wide}{}{}", part("a", 0.0, &pad("1", 0.0, "A")), track("t", "B", y));
    // The pad ends at 0.5 mm, its opening at 0.8 mm.
    assert_eq!(of(&next_to(0.8)).len(), 1);
    assert!(of(&next_to(1.0)).is_empty());
    // An opening of its own only matters if it shows two nets.
    let window = r#"(gr_rect (start -1 -1) (end 1 1) (stroke (width 0) (type solid)) (fill yes)
        (layer "F.Mask") (uuid "o"))"#;
    let tracks = |net: &str| window.to_owned() + &track("s", "A", -0.5) + &track("t", net, 0.5);
    let found = of(&tracks("B"));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].items.len(), 3);
    assert!(found[0].items[0].name.contains("Rectangle"), "{}", found[0].items[0].name);
    assert_eq!(found[0].at.y, 0);
    assert!(of(&tracks("A")).is_empty());
}

#[test]
fn areas_keep_things_out() {
    let of = |rules: &str, items: &str| findings("out", rules, items, &[Kind::ItemsNotAllowed]);
    let area = r#"(zone (net 0) (net_name "") (layer "F.Cu") (uuid "z") (name "quiet") (hatch edge 0.5)
        (keepout (tracks not_allowed) (vias allowed) (pads not_allowed) (copperpour allowed)
        (footprints allowed)) (polygon (pts (xy -1 -1) (xy 1 -1) (xy 1 1) (xy -1 1))))"#;
    let found = of("", &(area.to_owned() + &track("t", "A", 0.0)));
    assert_eq!(messages(&found), ["Items not allowed"]);
    assert!(at(&found[0]).0.abs() <= 1_000_000);
    assert!(of("", &(area.to_owned() + &track("t", "A", 2.0))).is_empty());
    let in_area = |x: f64| of("", &(area.to_owned() + &part("a", x, &pad("1", 0.0, "A"))));
    let found = in_area(0.0);
    assert_eq!(messages(&found), ["Items not allowed (keepout area 'quiet')"]);
    assert_eq!(at(&found[0]), (0, 0));
    // The pad starts at 0.9 mm and ends outside.
    let found = in_area(1.4);
    assert_eq!(found.len(), 1);
    assert!((900_000..=1_000_000).contains(&at(&found[0]).0));
    assert!(in_area(1.6).is_empty());
    let rule = "(rule none (constraint disallow track))";
    assert_eq!(messages(&of(rule, &track("t", "A", 0.0))), ["Items not allowed (rule 'none')"]);
}

#[test]
fn texts_do_not_belong_to_the_outline() {
    let text = |layer: &str| {
        let text = format!(r#"(gr_text "x" (at 3 4) (layer "{layer}") (uuid "t"))"#);
        findings("text", "", &text, &[Kind::TextOnEdgeCuts])
    };
    let found = text("Edge.Cuts");
    assert_eq!(messages(&found), ["Text or graphic on Edge.Cuts layer"]);
    assert_eq!(at(&found[0]), (3_000_000, 4_000_000));
    assert!(text("F.SilkS").is_empty());
}

#[test]
fn pads_have_to_make_sense() {
    let of = |look: &str| {
        let part = part("f", 0.0, &format!(r#"(pad "1" {look} (at 0 0) (uuid "p"))"#));
        let wanted = [Kind::Padstack, Kind::PadstackInvalid, Kind::ThroughHolePadWithoutHole];
        messages(&findings("pads", "", &part, &wanted)).join(", ")
    };
    let hole = |drill: &str| of(&format!(r#"thru_hole circle (size 1 1) (layers "*.Cu") (drill {drill})"#));
    assert_eq!(hole("0.5"), "");
    assert_eq!(hole("1"), "Padstack is questionable (PTH pad hole leaves no copper)");
    assert_eq!(hole("0"), "Through hole pad has no hole");
    assert_eq!(of(r#"smd rect (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste")"#), "");
    assert_eq!(
        of(r#"smd rect (size 1 1) (layers "F.Cu" "B.Mask")"#),
        "Padstack is questionable (SMD pad has copper and mask layers on different sides of the board)",
    );
    assert_eq!(
        of(r#"smd rect (size 1 1) (layers "F.Cu") (clearance -0.1)"#),
        "Padstack is questionable (negative local clearance values have no effect)",
    );
    assert_eq!(
        of(r#"smd trapezoid (size 1 1) (rect_delta 1.5 0) (layers "F.Cu")"#),
        "Padstack is not valid (trapezoid delta is too large)",
    );
    assert_eq!(
        of(r#"connect rect (size 1 1) (layers "F.Cu" "F.Paste")"#),
        "Padstack is questionable (connector pads normally have no solder paste; use a SMD pad instead)",
    );
}

#[test]
fn footprints_say_what_they_are() {
    let of = |attr: &str, more: &str| {
        let part = part("f", 0.0, &(attr.to_owned() + &pad("1", 0.0, "A") + more));
        let wanted = [Kind::FootprintTypeMismatch, Kind::Footprint];
        messages(&findings("type", "", &part, &wanted)).join(", ")
    };
    let title = "Footprint component type doesn't match footprint pads";
    assert_eq!(of("(attr smd)", ""), "");
    assert_eq!(of("", ""), "");
    assert_eq!(of("(attr through_hole)", ""), format!("{title} (expected 'SMD'; actual 'Through hole')"));
    let hole = |more: &str| {
        let look = r#"thru_hole circle (at 3 0) (size 1 1) (layers "*.Cu") (drill 0.5)"#;
        format!(r#"(pad "2" {look} {more} (uuid "h"))"#)
    };
    assert_eq!(of("(attr smd)", &hole("")), format!("{title} (expected 'Through hole'; actual 'SMD')"));
    assert_eq!(of("(attr smd)", &hole("(property pad_prop_heatsink)")), "");
    assert_eq!(
        of(r#"(net_tie_pad_groups "1, 3")"#, ""),
        "Footprint is not valid (net-tie pad group contains unknown pad number 3)",
    );
}
