//! The answers were checked with KiCad 11.

use ecad_board::{Board, Layer};
use ecad_rules::{Checker, Item, Kind, Limit, NoShapes, Rules, Settings, Severity, ZoneConnection};

const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
    (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (5 "F.SilkS" user) (25 "Edge.Cuts" user))
    (net 0 "") (net 1 "GND") (net 2 "HV") (net 3 "D+") (net 4 "D-")
    (footprint "Lib:Part" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000001") (at 0 0)
        (property "Reference" "U1" (at 0 0) (layer "F.SilkS"))
        (clearance 0.3) (thermal_gap 0.4)
        (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "GND"))
        (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "HV") (clearance 0.05)
            (solder_mask_margin 0.02))
        (pad "3" thru_hole circle (at 4 0) (size 1 1) (drill 0.5) (layers "*.Cu" "*.Mask") (net 1 "GND")
            (zone_connect 3)))
    (segment (start 0 5) (end 5 5) (width 0.2) (layer "F.Cu") (net 1))
    (segment (start 0 6) (end 5 6) (width 0.2) (layer "F.Cu") (net 2))
    (segment (start 0 7) (end 5 7) (width 0.2) (layer "F.Cu") (net 3))
    (segment (start 0 8) (end 5 8) (width 0.2) (layer "B.Cu") (net 4))
    (via (at 9 9) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 2))
    (zone (net 1) (net_name "GND") (layer "F.Cu") (name "Pour") (hatch edge 0.5)
        (connect_pads (clearance 0.7)) (min_thickness 0.25) (fill yes (thermal_gap 0.6) (thermal_bridge_width 0.8))
        (polygon (pts (xy 0 0) (xy 20 0) (xy 20 20) (xy 0 20)))))"#;

const PROJECT: &str = r#"{
    "board": {"design_settings": {"meta": {"version": 2}, "rules": {
        "min_clearance": 0.1, "min_track_width": 0.15, "min_hole_clearance": 0.25}}},
    "net_settings": {"meta": {"version": 5},
        "classes": [
            {"name": "Default", "clearance": 0.2, "track_width": 0.25, "diff_pair_gap": 0.15, "priority": 2147483647},
            {"name": "High", "clearance": 0.5, "priority": 0}],
        "netclass_patterns": [{"netclass": "High", "pattern": "HV*"}]}
}"#;

fn with<T>(rules: Option<&str>, f: impl FnOnce(&Checker<'_>) -> T) -> T {
    let board = Board::parse(BOARD).unwrap();
    let settings = Settings::new(&board, &serde_json::from_str(PROJECT).unwrap());
    let rules = Rules::new(&board, settings, rules, &NoShapes);
    assert_eq!(rules.error, None);
    f(&rules.on(&board, &NoShapes))
}

fn short(l: Option<Limit<'_>>) -> Option<(i32, String)> {
    l.map(|l| (l.min(), l.title()))
}

fn said(min: i32, title: &str) -> Option<(i32, String)> {
    Some((min, title.to_owned()))
}

const TOP: Option<Layer> = Some(Layer::F_CU);

#[test]
fn clearance_without_rules() {
    with(None, |check| {
        let b = check.board;
        let between = |x, y| short(check.eval(Kind::Clearance, x, Some(y), TOP));
        let track = |i: usize| Item::Track(&b.tracks[i]);
        let pad = |i: usize| Item::Pad(&b.footprints[0], &b.footprints[0].pads[i]);
        assert_eq!(between(track(0), track(1)), said(500_000, "netclass 'High'"));
        assert_eq!(between(track(0), track(2)), said(200_000, "netclass 'Default'"));
        assert_eq!(between(track(2), track(3)), said(150_000, "netclass 'Default' diff pair"));
        assert_eq!(between(track(0), Item::Zone(None, &b.zones[0])), said(700_000, "zone"));
        // Pads and footprints win over net classes, but not over the board's minimum.
        assert_eq!(between(pad(0), track(1)), said(300_000, "footprint U1"));
        assert_eq!(between(pad(1), track(1)), said(100_000, "board minimum"));
        assert_eq!(between(pad(1), pad(0)), said(300_000, "footprint U1"));
        assert_eq!(short(check.eval(Kind::HoleClearance, track(0), Some(track(1)), TOP)), said(250_000, "board setup constraints hole"));
    });
}

#[test]
fn custom_rules_win() {
    let rules = r#"(version 1)
        (rule wide (constraint track_width (min 0.3mm) (opt 0.4mm)) (condition "A.NetClass == 'High'"))
        (rule near (severity warning) (layer outer) (constraint clearance (min 0.12mm))
            (condition "A.NetName == 'HV' && B.Type == 'Track'"))
        (rule off (layer B.Cu) (constraint clearance (min 9mm)))
        (rule novia (constraint disallow via))"#;
    with(Some(rules), |check| {
        let b = check.board;
        let track = |i: usize| Item::Track(&b.tracks[i]);
        let near = check.eval(Kind::Clearance, track(0), Some(track(1)), TOP).unwrap();
        assert_eq!((near.min(), near.title(), near.severity()), (120_000, "rule 'near'".to_owned(), Severity::Warning));
        assert!(!near.is_implicit);
        let far = check.eval(Kind::Clearance, track(0), Some(track(1)), Some(Layer::B_CU));
        assert_eq!(short(far), said(9_000_000, "rule 'off'"));
        let width = |i| check.eval(Kind::TrackWidth, track(i), None, TOP).unwrap();
        assert_eq!((width(1).range.min, width(1).range.opt), (Some(300_000), Some(400_000)));
        assert_eq!((width(0).range.min, width(0).range.opt), (Some(150_000), Some(250_000)));
        let via = check.eval(Kind::Disallow, Item::Via(&b.vias[0]), None, None).unwrap();
        assert!(via.disallow.any());
        assert!(check.eval(Kind::Disallow, track(0), None, None).is_none());
    });
}

#[test]
fn joints() {
    with(Some("(version 1) (rule j (constraint thermal_relief_gap (min 0.9mm)) (condition \"A.Reference == 'U1'\"))"), |check| {
        let b = check.board;
        let (f, zone) = (&b.footprints[0], Item::Zone(None, &b.zones[0]));
        let connection = |i: usize| check.zone_connection(f, &f.pads[i], zone, Layer::F_CU);
        assert_eq!(connection(0).zone_connection, Some(ZoneConnection::Thermal));
        assert_eq!(connection(0).title(), "zone");
        assert_eq!(connection(2).title(), "pad");
        let pad = Item::Pad(f, &f.pads[0]);
        assert_eq!(short(check.eval(Kind::ThermalGap, pad, Some(zone), TOP)), said(900_000, "rule 'j'"));
        assert_eq!(short(check.eval(Kind::ThermalSpokeWidth, pad, Some(zone), TOP)), said(800_000, "zone"));
        let mask = |i: usize| check.eval(Kind::MaskExpansion, Item::Pad(f, &f.pads[i]), None, TOP).unwrap();
        assert_eq!((mask(0).range.opt, mask(1).range.opt), (Some(0), Some(20_000)));
    });
}

#[test]
fn pair_gap_keeps_clearance() {
    with(Some("(version 1) (rule c (constraint clearance (min 0.33mm)))"), |check| {
        let track = |i: usize| Item::Track(&check.board.tracks[i]);
        let gap = check.eval(Kind::PairGap, track(2), Some(track(3)), TOP).unwrap();
        assert_eq!((gap.range.min, gap.range.opt), (Some(330_000), Some(150_000)));
        assert_eq!(gap.min_rule.map(|r| r.title()), Some("rule 'c'".to_owned()));
    });
}

#[test]
fn a_thousand_rules_say_the_same_as_the_few_that_can_hold() {
    let few = [
        ("A.Type == 'Track' && B.Type == 'Track'", "clearance (min 0.31mm)"),
        ("A.Type == 'Via' && B.NetClass == 'High'", "clearance (min 0.32mm)"),
        ("A.Name == 'Pour' && B.hasNetclass('H*')", "clearance (min 0.33mm)"),
        ("A.Type == 'Via' && A.Net != B.Net && L == 'F.Cu'", "clearance (min 0.34mm)"),
        ("!(A.Type == 'Pad') && L == 'B.Cu'", "clearance (min 0.35mm)"),
        ("A.isMicroVia() || A.NetClass == 'High' && A.Type == 'Track'", "disallow track via"),
        ("A.Pad_Type == 'Through-hole'", "disallow pad"),
    ];
    let write = |rules: &[(&str, &str)]| {
        let rules = rules.iter().map(|(c, what)| format!("(rule \"{what}\" (constraint {what}) (condition \"{c}\"))"));
        rules.fold("(version 1)".to_owned(), |all, r| all + &r)
    };
    let mut many = vec![("A.Type == 'Track' && B.Type == 'Barcode' && A.Width > 0mm", "clearance (min 9mm)"); 500];
    many.extend(few);
    many.extend([("A.isMicroVia() && (A.Width > 0mm || A.Type == 'Pad')", "disallow pad via"); 500]);
    let answers = |rules: &[(&str, &str)]| {
        with(Some(&write(rules)), |check| {
            let b = check.board;
            let f = &b.footprints[0];
            let mut items: Vec<Item<'_>> = f.pads.iter().map(|p| Item::Pad(f, p)).collect();
            items.extend(b.tracks.iter().map(Item::Track));
            items.extend([Item::Via(&b.vias[0]), Item::Zone(None, &b.zones[0]), Item::Footprint(f)]);
            let mut said = Vec::new();
            for &one in &items {
                said.push(check.eval(Kind::Disallow, one, None, None).map(|l| (l.disallow, l.title())).map(|d| format!("{d:?}")));
                for &other in &items {
                    for layer in [None, TOP, Some(Layer::B_CU)] {
                        said.push(short(check.eval(Kind::Clearance, one, Some(other), layer)).map(|s| format!("{s:?}")));
                    }
                }
            }
            said
        })
    };
    let said = answers(&few);
    assert_eq!(said, answers(&many));
    for (_, what) in few {
        assert!(said.iter().flatten().any(|s| s.contains(what)), "{what}");
    }
}
