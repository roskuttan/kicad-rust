use ecad_board::{Board, Setting, Variant, Vary};
use ecad_sexpr::Style;

const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "pcbnew") (generator_version "8.0")
(general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (31 "B.Cu" signal))
(setup (pad_to_mask_clearance 0)) (net 0 "") (net 1 "A")
(footprint "L:R" (layer "F.Cu") (uuid "f1") (at 10 10)
  (property "Reference" "R1" (at 0 -2 0) (layer "F.SilkS") (uuid "p1"))
  (property "Value" "10k" (at 0 2 0) (layer "F.Fab") (uuid "p2"))
  (attr smd) (solder_mask_margin 0)
  (pad "1" smd rect (at 1 0) (size 1 2) (layers "F.Cu") (net 1 "A") (uuid "a1"))
  (model "x.step"))
(footprint "L:R" (layer "F.Cu") (uuid "f2") (at 20 10)
  (property "Reference" "R2" (at 0 -2 0) (layer "F.SilkS") (uuid "p3"))
  (attr smd dnp)))"#;

fn text(b: &Board) -> String {
    b.doc.write(Style::Normal)
}

#[test]
fn a_variant_changes_what_the_board_shows() {
    let mut b = Board::parse(BOARD).unwrap();
    let before = text(&b);
    let (r1, r2) = (b.footprints[0].node, b.footprints[1].node);
    b.edit("Vary", |e| {
        e.list_variants(&[Variant { name: "Cheap".into(), description: "Less".into() }])?;
        e.vary(r1, "Cheap", Vary::Field("Value", Some("22k")))?;
        e.vary(r1, "Cheap", Vary::Setting(Setting::InPartsList, Some(false)))?;
        e.vary(r1, "Cheap", Vary::Setting(Setting::Fitted, Some(true)))?;
        e.vary(r2, "Cheap", Vary::Setting(Setting::Fitted, Some(true)))
    })
    .unwrap();
    assert_eq!(b.version, 20260206);
    assert_eq!((b.footprints[0].value(), b.variant()), ("10k", ""));
    let after = text(&b);

    assert!(!b.choose_variant("Dear") && b.choose_variant("cheap"));
    assert_eq!((b.variant(), b.variant_description()), ("Cheap", "Less"));
    assert_eq!(b.footprints[0].value(), "22k");
    assert!(b.footprints[0].has_attribute("exclude_from_bom"));
    assert!(!b.footprints[0].has_attribute("dnp") && !b.footprints[1].has_attribute("dnp"));
    // Looking at it changes nothing, and it is read back the same.
    assert_eq!(text(&b), after);
    let mut again = Board::parse(&*after).unwrap();
    assert_eq!(again.variants(), b.variants());
    assert_eq!(again.footprints[0].variants, b.footprints[0].variants);
    assert_eq!(again.footprints[0].variants[0].dnp, None);
    // The old file said nothing with this zero.
    assert_eq!(again.footprints[0].margins.mask, None);
    assert!(again.choose_variant("Cheap") && again.choose_variant(""));
    assert!(again.footprints[1].has_attribute("dnp"));

    // An edit while a variant is shown keeps showing it.
    b.edit("Move", |e| e.translate(&[r1], ecad_geom::pt(5, 5))).unwrap();
    assert_eq!(b.footprints[0].value(), "22k");
    b.undo();
    b.undo();
    assert_eq!((b.version, text(&b)), (20240108, before));
    assert_eq!((b.variants().len(), b.footprints[0].value()), (0, "10k"));
    b.redo();
    assert_eq!((b.version, text(&b)), (20260206, after));
    assert_eq!(b.footprints[0].value(), "22k");

    b.edit("Same", |e| e.vary(r1, "Cheap", Vary::Same)).unwrap();
    assert!(b.footprints[0].variants.is_empty());
}

#[test]
fn a_change_that_fails_leaves_the_version() {
    let mut b = Board::parse(BOARD).unwrap();
    let before = text(&b);
    let r1 = b.footprints[0].node;
    let failed = b.edit("Vary", |e| {
        e.vary(r1, "A", Vary::Setting(Setting::Fitted, Some(false)))?;
        e.vary(r1, "A", Vary::Setting(Setting::OnBoard, Some(false)))
    });
    assert!(failed.is_err());
    assert_eq!((b.version, text(&b)), (20240108, before));
}
