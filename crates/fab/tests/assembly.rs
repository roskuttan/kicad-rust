use ecad_board::Board;
use ecad_fab::{Job, Stamp, assembly};

#[test]
fn each_variant_has_its_own_lists() {
    let part = |name: &str, more: &str| {
        format!(
            r#"(footprint "L:R" (layer "F.Cu") (uuid "{name}") (at 1 2)
  (property "Reference" "{name}" (at 0 0 0) (layer "F.SilkS"))
  (property "Value" "1k" (at 0 0 0) (layer "F.Fab")) {more})"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
(variants (variant (name "A/B"))) {} {})"#,
        part("R1", r#"(attr smd) (variant (name "A/B") (dnp yes))"#),
        part(
            "R2",
            r#"(attr smd dnp) (variant (name "A/B") (dnp no) (field (name "Value") (value "2k")))"#
        )
    );
    let mut board = Board::parse(text).unwrap();
    let stamp = Stamp::at(0);
    let of = |board: &Board| {
        let all = assembly(&Job { board, name: "p", stamp: &stamp }, Default::default());
        all.into_iter().map(|a| (a.places.name, a.places.text, a.parts.text)).collect::<Vec<_>>()
    };
    let both = of(&board);
    let [(usual, places, parts), (other, places_b, parts_b)] = &both[..] else { panic!() };
    assert_eq!((&**usual, &**other), ("p-all-pos.csv", "p-A_B-all-pos.csv"));
    assert!(places.contains("R1") && !places.contains("R2") && parts.contains("\"R1\",\"1k\""));
    assert!(!places_b.contains("R1") && places_b.contains("\"R2\",\"2k\""));
    assert!(!parts_b.contains("R1") && parts_b.contains("\"R2\",\"2k\""));
    assert!(board.choose_variant("A/B"));
    assert_eq!(of(&board), both[1..]);
}
