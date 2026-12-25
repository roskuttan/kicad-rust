//! Reads the settings of zones.

use ecad_board::{Board, Hatch, Islands, Layer, Pour, Teardrop, Thieving, ThievingPattern, ZoneCorners};
use ecad_geom::{Angle, MM, pt};

fn board(zones: &str) -> Board {
    let start = "(kicad_pcb (version 20260513) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal))";
    let setup = "(setup (zone_defaults (property (layer \"B.Cu\") (hatch_position (xy 1 2)))))";
    Board::parse(format!("{start} {setup} {zones})")).unwrap()
}

#[test]
fn reads_hatches() {
    let b = board(
        "(zone (layer \"F.Cu\") (property (layer \"F.Cu\") (hatch_position (xy 0.5 0)))
          (fill yes (mode hatch) (hatch_thickness 0.4) (hatch_gap 0.6) (hatch_orientation 45)
            (hatch_smoothing_level 2) (hatch_smoothing_value 0.3) (hatch_min_hole_area 0.2)
            (smoothing fillet) (radius 1.5) (island_removal_mode 2) (island_area_min 5)))",
    );
    let z = &b.zones[0];
    let hatch = Hatch {
        line_width: 400_000,
        gap: 600_000,
        angle: Angle(45.0),
        smoothing: 2,
        smoothing_ratio: 0.3,
        min_hole_ratio: 0.2,
    };
    assert_eq!(z.pour, Pour::Hatch(hatch));
    assert_eq!(z.corners, ZoneCorners::Round(1_500_000));
    assert_eq!(z.islands, Islands::RemoveBelow(5e12));
    assert_eq!(z.pattern_offsets, [(Layer::F_CU, pt(MM / 2, 0))]);
    assert_eq!(b.pattern_offsets, [(Layer::B_CU, pt(MM, 2 * MM))]);
}

#[test]
fn reads_thieving_and_teardrops() {
    let b = board(
        "(zone (layer \"F.Cu\") (fill yes (mode thieving)
            (thieving (type squares) (size 0.7) (gap 0) (stagger yes) (orientation 30))))
         (zone (layer \"F.Cu\") (attr (teardrop (type track_end)))
            (fill yes (island_removal_mode 1)))",
    );
    let thieving = Thieving {
        pattern: ThievingPattern::Squares,
        size: 700_000,
        gap: MM,
        line_width: 300_000,
        stagger: true,
        angle: Angle(30.0),
    };
    assert_eq!(b.zones[0].pour, Pour::Thieving(thieving));
    assert_eq!(b.zones[0].teardrop, None);
    assert_eq!(b.zones[1].teardrop, Some(Teardrop::Track));
    assert_eq!((b.zones[1].pour.clone(), b.zones[1].islands), (Pour::Solid, Islands::Keep));
}
