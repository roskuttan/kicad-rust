//! Nets that people must not touch keep wide gaps to all others, whatever that costs.

use ecad_autoroute::wishes::Wishes;
use ecad_autoroute::{Outcome, Why, route_as_wished};
use ecad_board::{Board, NetId};
use ecad_compute::{Compute, Watch};
use ecad_geom::Pt;
use ecad_rules::{Item, Rules, Settings};
use ecad_shape::Places;
use ecad_shape::item::Outlines;

const GAP: f64 = 6.5;
const MAINS: [&str; 3] = ["L", "N", "L_FUSED"];

/// A supply with its mains side on the left and four copper layers. Through pads have a hole.
fn board(pads: &[(f64, f64, &str)], more: &str) -> Board {
    let pad = |(i, (x, y, net)): (usize, &(f64, f64, &str))| {
        let (kind, layers) = if i % 3 == 0 { ("smd", "\"F.Cu\"") } else { ("thru_hole", "\"*.Cu\"") };
        let drill = if i % 3 == 0 { "" } else { "(drill 0.8)" };
        format!(
            r#"(footprint "P" (layer "F.Cu") (uuid "f{i}") (at {x} {y}) (property "Reference" "R{i}" (at 0 0) (layer "F.SilkS"))
            (pad "1" {kind} circle (at 0 0) (size 1.6 1.6) {drill} (layers {layers}) (net "{net}") (uuid "p{i}")))"#
        )
    };
    let pads: String = pads.iter().enumerate().map(pad).collect();
    let start = r#"(kicad_pcb (version 20260710) (generator "x")
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 60 40) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))"#;
    Board::parse(format!("{start}{pads}{more})")).unwrap()
}

/// Terminal, fuse, supply module and an optocoupler, and a low voltage part whose nets go all around.
const PADS: [(f64, f64, &str); 18] = [
    (4.0, 12.0, "L"), (4.0, 28.0, "N"), (12.0, 6.0, "L"), (18.0, 6.0, "L_FUSED"),
    (20.0, 14.0, "L_FUSED"), (20.0, 26.0, "N"), (40.0, 14.0, "+5V"), (40.0, 26.0, "GND"),
    (22.0, 34.0, "N"), (32.0, 34.0, "ZERO"), (32.0, 36.5, "GND"),
    (55.0, 4.0, "+5V"), (55.0, 8.0, "GND"), (55.0, 34.0, "ZERO"), (30.0, 3.0, "SIG"), (36.0, 37.5, "SIG"),
    (55.0, 20.0, "SIG"), (45.0, 36.0, "+5V"),
];

const RULES: &str = r#"(version 1)
    (rule "mains" (condition "A.hasNetclass('Mains') && !B.hasNetclass('Mains')") (constraint clearance (min 6.5mm)))"#;

fn routed(b: &Board, rules: &str, wishes: &Wishes) -> Outcome {
    let class = |name: &str, width: f64| {
        serde_json::json!({"name": name, "clearance": 0.2, "track_width": width, "via_diameter": 0.6, "via_drill": 0.3})
    };
    let of_mains = MAINS.map(|n| serde_json::json!({"netclass": "Mains", "pattern": n}));
    let project = serde_json::json!({"net_settings": {
        "classes": [class("Default", 0.2), class("Mains", 1.0)], "netclass_patterns": of_mains, "meta": {"version": 5}
    }});
    let rules = Rules::new(b, Settings::new(b, &project), Some(rules), &Places::new(b));
    assert!(rules.error.is_none(), "{:?}", rules.error);
    route_as_wished(b, &rules, wishes, &Compute::new(Default::default()), &Watch::default())
}

/// The least distance in millimetres between the copper of both sides, seen from above through all
/// layers or on the same ones only. Between pads it was there before.
fn gap(b: &Board, through: bool) -> f64 {
    let outlines = Outlines::without_rules(b, 1_000);
    let is_mains = |n: NetId| MAINS.contains(&b.nets[n.0 as usize].as_str());
    let items: Vec<(bool, bool, Vec<_>)> = Item::all(b).filter_map(|i| {
        let net = i.net().filter(|n| *n != NetId::NONE)?;
        let is_track = matches!(i, Item::Track(_));
        let on = i.layers(b).iter().filter(|&l| is_track || outlines.has_copper(i, l));
        Some((is_mains(net), matches!(i, Item::Pad(..)), on.map(|l| (l, outlines.shape(i, l))).collect()))
    }).collect();
    let mut least = f64::INFINITY;
    for (_, is_pad, a) in items.iter().filter(|i| i.0) {
        for (_, _, b) in items.iter().filter(|i| !i.0 && !(i.1 && *is_pad)) {
            for (l, a) in a {
                for (_, b) in b.iter().filter(|b| through || b.0 == *l) {
                    least = least.min(a.hit(b, 30_000_000).map_or(f64::INFINITY, |h| h.distance as f64 / 1e6));
                }
            }
        }
    }
    least
}

fn laid(b: &Board, found: &Outcome) -> Board {
    let mut b = b.clone();
    found.copper.add_to(&mut b).unwrap();
    b
}

#[test]
fn wide_gaps_hold_through_all_layers() {
    let b = board(&PADS, "");
    let found = routed(&b, RULES, &Wishes::default());
    assert_eq!(found.open, []);
    let gap = gap(&laid(&b, &found), true);
    assert!((GAP - 0.001..GAP + 3.0).contains(&gap), "{gap} mm");
}

#[test]
fn a_net_that_would_have_to_cross_stays_open() {
    // The mains net on the right is walled in by the gaps of others.
    let mut pads = PADS.to_vec();
    pads.push((50.0, 28.0, "N"));
    let b = board(&pads, "");
    let found = routed(&b, RULES, &Wishes::default());
    let open: Vec<_> = found.open.iter().map(|o| (b.nets[o.net.0 as usize].as_str(), o.why)).collect();
    println!("{open:?}");
    assert!(open.contains(&("N", Why::Apart(6_500_000))), "{open:?}");
    let gap = gap(&laid(&b, &found), true);
    assert!(gap >= GAP - 0.001, "{gap} mm");
}

#[test]
fn pads_that_are_too_close_get_no_tracks() {
    // Two of them are only 4 mm apart from the start.
    let b = board(&[(10.0, 10.0, "L"), (10.0, 30.0, "L"), (15.6, 10.0, "A"), (40.0, 10.0, "A"), (40.0, 30.0, "B"), (50.0, 30.0, "B")], "");
    let found = routed(&b, RULES, &Wishes::default());
    let open: Vec<_> = found.open.iter().map(|o| (b.nets[o.net.0 as usize].as_str(), o.why)).collect();
    assert_eq!(open, [("L", Why::Apart(6_500_000)), ("A", Why::Apart(6_500_000))]);
    assert!(found.copper.tracks.iter().all(|t| b.nets[t.net.0 as usize] == "B"));
}

#[test]
fn creepage_and_areas_are_kept_as_well() {
    let rules = r#"(version 1) (rule "mains" (condition "A.hasNetclass('Mains') && !B.hasNetclass('Mains')")
        (constraint clearance (min 3mm)) (constraint creepage (min 6.5mm)))"#;
    let area = r#"(zone (layers "*.Cu") (uuid "k") (hatch edge 0.5)
        (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))
        (polygon (pts (xy 27 0) (xy 29 0) (xy 29 40) (xy 27 40))))"#;
    let b = board(&PADS, area);
    let found = routed(&b, rules, &Wishes::default());
    assert_eq!(found.open, []);
    let gap = gap(&laid(&b, &found), true);
    assert!(gap >= GAP - 0.001, "{gap} mm");
    let is_out = |x: i32, r: i32| x + r <= 27_000_000 || x - r >= 29_000_000;
    assert!(found.copper.tracks.iter().all(|t| is_out(t.a.x, t.width / 2) && is_out(t.b.x, t.width / 2) && (t.a.x < 28_000_000) == (t.b.x < 28_000_000)));
    assert!(found.copper.vias.iter().all(|v| is_out(v.at.x, v.width / 2)));
}

#[test]
fn whoever_wants_it_may_cross_on_another_layer() {
    let mut pads = PADS.to_vec();
    pads.push((50.0, 28.0, "N"));
    let b = board(&pads, "");
    let found = routed(&b, RULES, &Wishes { gaps_through: Some(f64::INFINITY), ..Wishes::default() });
    assert_eq!(found.open, []);
    let b = laid(&b, &found);
    assert!(gap(&b, false) >= GAP - 0.001 && gap(&b, true) < GAP);
}

#[test]
fn rules_for_an_area_are_kept() {
    // Low voltage must not enter the mains side at all, wherever that is.
    let area = r#"(zone (name "mains side") (layers "*.Cu") (uuid "k") (hatch edge 0.5)
        (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed))
        (polygon (pts (xy 0 10) (xy 35 10) (xy 35 33) (xy 0 33))))"#;
    let rules = r#"(version 1) (rule "side" (condition "!A.hasNetclass('Mains') && A.insideArea('mains side')") (constraint disallow track via))"#;
    let mut pads = PADS.to_vec();
    pads.extend([(26.0, 3.0, "AUX"), (26.0, 37.0, "AUX")]);
    let b = board(&pads, area);
    let is_in = |p: Pt| p.x < 35_000_000 && (10_000_000..33_000_000).contains(&p.y);
    let count = |rules: &str| {
        let found = routed(&b, rules, &Wishes::default());
        assert_eq!(found.open, []);
        let low = |n: NetId| !MAINS.contains(&b.nets[n.0 as usize].as_str());
        // Each track that is inside somewhere has an end or its middle there.
        let middle = |a: Pt, b: Pt| Pt { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
        let tracks = found.copper.tracks.iter().filter(|t| [t.a, t.b, middle(t.a, t.b)].into_iter().any(is_in));
        tracks.map(|t| t.net).chain(found.copper.vias.iter().filter(|v| is_in(v.at)).map(|v| v.net)).partition::<Vec<_>, _>(|n| low(*n))
    };
    let (low, mains) = count(rules);
    assert!(low.is_empty() && !mains.is_empty(), "{low:?} {mains:?}");
    assert!(!count("(version 1)").0.is_empty());
}
