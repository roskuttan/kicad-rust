//! Fills the zones of small boards of 20 x 20 mm.

use ecad_board::{Board, Layer, LayerSet, ZoneFill};
use ecad_fill::refill;
use ecad_geom::{MM, Pt, pt};
use ecad_poly::ring_contains;
use ecad_sexpr::Style;

const SETTINGS: &str = "(thermal_gap 0.5) (thermal_bridge_width 0.5)";

fn board_of(version: u32, items: &[String]) -> Board {
    let layers = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))"#;
    let edge = r#"(gr_rect (start 0 0) (end 20 20) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#;
    Board::parse(format!("(kicad_pcb (version {version}) {layers} {edge} {})", items.concat())).unwrap()
}

fn board(items: &[String]) -> Board {
    board_of(20260710, items)
}

fn zone(net: &str, (from, to): (f64, f64), more: &str) -> String {
    let square = format!("(pts (xy {from} {from}) (xy {to} {from}) (xy {to} {to}) (xy {from} {to}))");
    let rules = "(connect_pads (clearance 0.5)) (min_thickness 0.25)";
    format!(r#"(zone (net "{net}") (layer "F.Cu") {rules} {more} (polygon {square}))"#)
}

fn solid(net: &str, ends: (f64, f64)) -> String {
    zone(net, ends, &format!("(fill yes {SETTINGS})"))
}

fn pad(x: f64, y: f64, net: &str) -> String {
    let pad = format!(r#"(pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu") (net "{net}"))"#);
    format!(r#"(footprint "x" (layer "F.Cu") (at {x} {y}) {pad})"#)
}

/// Fills the board and gives the copper of each zone.
fn fill(b: &mut Board) -> Vec<Vec<ZoneFill>> {
    let new = refill(b.clone());
    b.edit("Fill zones", |e| new.store(e)).unwrap();
    b.zones.iter().map(|z| z.fills.clone()).collect()
}

fn mm(x: f64, y: f64) -> Pt {
    pt((x * MM as f64) as i32, (y * MM as f64) as i32)
}

fn has_copper(fills: &[ZoneFill], x: f64, y: f64) -> bool {
    fills.iter().any(|f| ring_contains(&f.outline.flat(1.0), mm(x, y)))
}

/// In square millimetres.
fn area(fills: &[ZoneFill]) -> f64 {
    fills.iter().map(|f| f.outline.signed_area().abs() / 1e12).sum()
}

#[test]
fn copper_keeps_away_from_other_nets_and_joins_its_own() {
    let mut b = board(&[solid("GND", (1.0, 19.0)), pad(5.0, 5.0, "A"), pad(13.0, 13.0, "GND")]);
    let fills = &fill(&mut b)[0];
    assert_eq!(fills.len(), 1);
    // The pad of the other net ends at 6, the distance is 0.5.
    assert!(!has_copper(fills, 6.49, 5.0) && has_copper(fills, 6.51, 5.0));
    // Its own pad ends at 14. A spoke leads to it, with a gap at both sides.
    assert!(has_copper(fills, 14.25, 13.0) && !has_copper(fills, 14.25, 13.5) && has_copper(fills, 14.51, 13.5));
}

#[test]
fn a_zone_makes_place_for_a_more_important_one() {
    let more = format!("(priority 1) (fill yes {SETTINGS})");
    let zones = [solid("GND", (1.0, 19.0)), zone("A", (1.0, 10.0), &more)];
    let mut b = board(&[zones.concat(), pad(5.0, 5.0, "A"), pad(15.0, 15.0, "GND")]);
    let fills = fill(&mut b);
    assert!(has_copper(&fills[1], 9.9, 5.0) && !has_copper(&fills[1], 10.1, 5.0));
    assert!(!has_copper(&fills[0], 10.49, 5.0) && has_copper(&fills[0], 10.51, 5.0));
}

#[test]
fn lonely_copper_goes_unless_the_zone_keeps_it() {
    // A wall of another net cuts the zone in two parts, and only the left one has a pad.
    let wall = r#"(segment (start 10 0.5) (end 10 19.5) (width 0.2) (layer "F.Cu") (net "A"))"#;
    let items = |mode: &str| {
        let gnd = zone("GND", (1.0, 19.0), &format!("(fill yes {SETTINGS} {mode})"));
        [gnd, wall.to_owned(), pad(5.0, 5.0, "GND")]
    };
    let gone = &fill(&mut board(&items("")))[0];
    assert_eq!((gone.len(), has_copper(gone, 5.0, 15.0), has_copper(gone, 15.0, 15.0)), (1, true, false));
    let kept = &fill(&mut board(&items("(island_removal_mode 1)")))[0];
    let lonely: Vec<bool> = kept.iter().map(|f| f.island && has_copper(std::slice::from_ref(f), 15.0, 15.0)).collect();
    assert_eq!(lonely.len(), 2);
    assert_eq!(lonely.iter().filter(|l| **l).count(), 1);
    assert_eq!(kept.iter().filter(|f| f.island).count(), 1);
    let small = |mode: &str| fill(&mut board(&items(mode)))[0].len();
    assert_eq!(small("(island_removal_mode 2) (island_area_min 100)"), 2);
    assert_eq!(small("(island_removal_mode 2) (island_area_min 200)"), 1);
}

#[test]
fn hatched_zones_have_holes() {
    let hatch = "(mode hatch) (hatch_thickness 1) (hatch_gap 1.5) (hatch_orientation 0)";
    let items = [zone("GND", (1.0, 19.0), &format!("(fill yes {hatch} {SETTINGS})")), pad(10.0, 10.0, "GND")];
    let hatched = area(&fill(&mut board(&items))[0]);
    // A square of 1.5 in every square of 2.5 is open.
    let share = hatched / (18.0 * 18.0);
    assert!((0.6..0.75).contains(&share), "{share}");
}

#[test]
fn filling_again_changes_nothing() {
    let mut b = board(&[solid("GND", (1.0, 19.0)), pad(5.0, 5.0, "A"), pad(13.0, 13.0, "GND")]);
    let before = b.doc.write(Style::Normal);
    let mut copy = b.clone();
    refill(b.clone()).show(&mut copy);
    let fills = fill(&mut b);
    assert_eq!(copy.zones[0].fills, fills[0]);
    assert_eq!(copy.doc.write(Style::Normal), before);
    let after = b.doc.write(Style::Normal);
    assert!(refill(b.clone()).is_empty());
    let read = Board::parse(after.clone()).unwrap();
    assert_eq!(read.zones[0].fills, b.zones[0].fills);
    assert!(refill(read).is_empty());
    assert_eq!(b.undo().as_deref(), Some("Fill zones"));
    assert_eq!(b.doc.write(Style::Normal), before);
    assert!(b.zones[0].fills.is_empty());
    b.redo();
    assert_eq!(b.doc.write(Style::Normal), after);
}

#[test]
fn old_files_get_copper_they_can_hold() {
    let more = "(filled_areas_thickness yes) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5) (island_removal_mode 1))";
    let old = r#"(filled_polygon (layer "F.Cu") (pts (xy 2 2) (xy 3 2) (xy 3 3)))"#;
    let mut b = board_of(20211014, &[zone("GND", (1.0, 19.0), &format!("{more} {old}"))]);
    assert_eq!(b.zones[0].fill_pen, 250_000);
    let fills = &fill(&mut b)[0];
    assert_eq!((fills.len(), b.zones[0].fill_pen), (1, 0));
    assert!(has_copper(fills, 18.0, 18.0));
    let text = b.doc.write(Style::Normal);
    assert_eq!(text.matches("filled_polygon").count(), 1);
    assert!(text.contains("(filled_areas_thickness no)") && !text.contains("(xy 3 3)"));
    assert!(text.contains("(fill yes"));
}

#[test]
fn copper_for_a_zone_that_is_gone_is_an_error() {
    let mut b = board(&[solid("GND", (1.0, 19.0)), pad(5.0, 5.0, "GND")]);
    let new = refill(b.clone());
    let zone = b.zones[0].node;
    b.edit("Delete", |e| e.delete(&[zone])).unwrap();
    assert!(b.edit("Fill zones", |e| new.store(e)).is_err());
}

#[test]
fn holes_note_where_zones_join_them() {
    let via = |x: f64, net: &str| {
        let size = "(size 0.8) (drill 0.4)";
        format!(r#"(via (at {x} 10) {size} (layers "F.Cu" "B.Cu") (remove_unused_layers yes) (net "{net}"))"#)
    };
    let items = [solid("GND", (1.0, 12.0)), via(5.0, "GND"), via(8.0, "A"), via(15.0, "GND")];
    let layers = |b: &Board| b.vias.iter().map(|v| v.zone_layers).collect::<Vec<_>>();
    let mut b = board(&items);
    assert_eq!(layers(&b), [None; 3]);
    let mut shown = b.clone();
    refill(b.clone()).show(&mut shown);
    fill(&mut b);
    let front = LayerSet::of(&[Layer::F_CU]);
    assert_eq!(layers(&b), [Some(front), Some(LayerSet::EMPTY), Some(LayerSet::EMPTY)]);
    assert_eq!(layers(&b), layers(&shown));
    let text = b.doc.write(Style::Normal);
    assert_eq!(text.matches(r#"(zone_layer_connections "F.Cu")"#).count(), 1);
    let read = Board::parse(text).unwrap();
    assert_eq!(layers(&read), layers(&b));
    assert!(refill(read).is_empty());

    // Programs that read older files do not know the note.
    let mut old = board_of(20211014, &items);
    fill(&mut old);
    assert!(!old.doc.write(Style::Normal).contains("zone_layer_connections"));
    assert!(refill(old).is_empty());
}
