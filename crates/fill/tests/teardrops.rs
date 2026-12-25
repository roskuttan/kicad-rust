//! Teardrops that a refill makes on small boards of 20 x 20 mm.

use ecad_board::{Board, Layer, Zone};
use ecad_fill::refill;
use ecad_geom::{Pt, pt};
use ecad_poly::ring_contains;
use ecad_rules::TeardropStyle;

const TRACK: &str = r#"(segment (start 10 10) (end 15 10) (width 0.25) (layer "F.Cu") (net "A"))"#;

fn board_with(general: &str, items: &[&str]) -> Board {
    let layers = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (25 "Edge.Cuts" user))"#;
    let edge = r#"(gr_rect (start 0 0) (end 20 20) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#;
    Board::parse(format!("(kicad_pcb (version 20260710) {general} {layers} {edge} {})", items.concat())).unwrap()
}

fn board(items: &[&str]) -> Board {
    board_with("", items)
}

fn on() -> TeardropStyle {
    TeardropStyle { enabled: true, ..Default::default() }
}

/// 1 mm wide, in the middle of the board.
fn via(style: &TeardropStyle) -> String {
    format!(r#"(via (at 10 10) (size 1) (drill 0.4) (layers "F.Cu" "B.Cu") (net "A") {})"#, style.text())
}

/// Copper of the net nearly everywhere.
fn zone() -> &'static str {
    r#"(zone (net "A") (layer "F.Cu") (connect_pads yes (clearance 0.5)) (min_thickness 0.25)
        (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts (xy 1 1) (xy 19 1) (xy 19 19) (xy 1 19))))"#
}

fn fill(b: &mut Board) {
    let new = refill(b.clone());
    b.edit("Fill zones", |e| new.store(e)).unwrap();
}

fn teardrops(b: &Board) -> Vec<&Zone> {
    b.zones.iter().filter(|z| z.teardrop.is_some()).collect()
}

fn um(x: i32, y: i32) -> Pt {
    pt(x * 1000, y * 1000)
}

fn has_copper(z: &Zone, p: Pt) -> bool {
    z.fills.iter().any(|f| ring_contains(f.outline.points(), p))
}

#[test]
fn a_track_widens_towards_its_via() {
    let mut b = board(&[TRACK, &via(&on())]);
    fill(&mut b);
    let [drop] = teardrops(&b)[..] else { panic!("{:?}", b.zones) };
    // Half as long as the via is wide, from the edge of the via on, and nearly as wide as the via.
    assert!(has_copper(drop, um(10_900, 10_100)) && !has_copper(drop, um(11_100, 10_000)));
    assert!(has_copper(drop, um(10_250, 10_400)) && !has_copper(drop, um(9_900, 10_000)));
    assert_eq!((b.nets[drop.net.0 as usize].as_str(), drop.priority), ("A", 30_000));
}

#[test]
fn what_is_right_stays_and_what_nobody_wants_goes() {
    let mut b = board(&[TRACK, &via(&on())]);
    fill(&mut b);
    assert!(refill(b.clone()).is_empty());

    let node = b.vias[0].node;
    let off = |doc: &mut ecad_sexpr::Doc| {
        let word = doc.find(node, "teardrops").and_then(|t| doc.find(t, "enabled")).and_then(|e| doc.arg(e, 0));
        doc.set_atom(word.unwrap(), "no");
    };
    b.edit("Switch off", |e| e.change(node, off)).unwrap();
    let before = b.doc.write(Default::default());
    fill(&mut b);
    assert!(teardrops(&b).is_empty());
    b.undo().unwrap();
    assert_eq!(teardrops(&b).len(), 1);
    assert_eq!(b.doc.write(Default::default()), before);
}

#[test]
fn other_copper_makes_them_narrower() {
    let other = r#"(segment (start 10.7 9) (end 10.7 9.5) (width 0.2) (layer "F.Cu") (net "B"))"#;
    let mut b = board(&[TRACK, &via(&on()), other]);
    fill(&mut b);
    let [drop] = teardrops(&b)[..] else { panic!("{:?}", b.zones) };
    let widest = drop.outline[0].points().iter().map(|p| p.y).min().unwrap();
    assert!((9_500_000..9_870_000).contains(&widest), "{widest}");
    // The usual distance is 0.2, and the track of the other net ends at 9.6.
    assert!(!has_copper(drop, um(10_700, 9_795)));
}

#[test]
fn none_where_a_zone_joins_both() {
    let joined = |in_zones| {
        let mut b = board(&[TRACK, &pad(&TeardropStyle { in_zones, ..on() }), zone()]);
        fill(&mut b);
        teardrops(&b).len()
    };
    assert_eq!((joined(true), joined(false)), (1, 0));
}

fn pad(style: &TeardropStyle) -> String {
    let pad = format!(r#"(pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu") (net "A") {})"#, style.text());
    format!(r#"(footprint "x" (layer "F.Cu") (at 10 10) {pad})"#)
}

#[test]
fn an_open_track_opens_the_mask_over_its_teardrop() {
    let bare = r#"(segment (start 10 10) (end 15 10) (width 0.25) (layers "F.Cu" "F.Mask") (solder_mask_margin 0.05) (net "A"))"#;
    let mut b = board(&[bare, &via(&on())]);
    fill(&mut b);
    let all = teardrops(&b);
    let on = |layer: Layer| *all.iter().find(|z| z.layers.contains(layer)).unwrap();
    let (copper, mask) = (on(Layer::F_CU), on(Layer::F_MASK));
    assert_eq!(all.len(), 2);
    assert!(!has_copper(copper, um(10_250, 10_460)) && has_copper(mask, um(10_250, 10_460)));
}

#[test]
fn those_that_people_drew_stay() {
    let mut b = board(&[TRACK, &via(&on())]);
    fill(&mut b);
    let drawn = b.doc.write(Default::default()).replace("(kicad_pcb", "(kicad_pcb (general (legacy_teardrops yes))");
    let mut b = Board::parse(drawn.replace("(enabled yes)", "(enabled no)")).unwrap();
    fill(&mut b);
    assert_eq!(teardrops(&b).len(), 1);
}
