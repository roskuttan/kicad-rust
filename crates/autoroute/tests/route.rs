//! Routing small boards from the start.

use ecad_autoroute::{Outcome, Why, real::gaps, route, route::Router, solid::point_to_side, strip};
use ecad_board::{Board, Layer};
use ecad_compute::{Choice, Compute, Watch};
use ecad_geom::Vec2;
use ecad_connect::{Contacts, anchors, missing};
use ecad_rules::{Item, Kind, Rules};
use ecad_shape::Places;
use ecad_shape::item::{Outlines, hole};
use std::num::NonZeroUsize;

const START: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
(gr_rect (start 0 0) (end 20 20) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))"#;

/// A board of 20 by 20 mm with pads of 1 mm on the front, and something else.
fn board(pads: &[(f64, f64, &str)], more: &str) -> Board {
    let pad = |(i, (x, y, net)): (usize, &(f64, f64, &str))| {
        format!(
            r#"(footprint "P" (layer "F.Cu") (uuid "f{i}") (at {x} {y})
            (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "{net}") (uuid "p{i}")))"#
        )
    };
    let pads: String = pads.iter().enumerate().map(pad).collect();
    Board::parse(format!("{START}{pads}{more})")).unwrap()
}

fn routed(board: &mut Board, cores: usize) -> Outcome {
    let compute = Compute::new(Choice { cores: NonZeroUsize::new(cores) });
    let rules = Rules::load(board, &Places::new(board));
    let found = route(board, &rules, &compute, &Watch::default());
    found.copper.add_to(board).unwrap();
    found
}

/// How many connections are missing, without a look at zones.
fn open(board: &Board) -> usize {
    let nets = anchors(board, 5_000, None);
    nets.values().map(|a| missing(&a.iter().map(|a| a.place()).collect::<Vec<_>>()).len()).sum()
}

/// Pairs of things of different nets that are closer than the rules allow.
fn too_close(board: &Board) -> usize {
    let places = Places::new(board);
    let rules = Rules::load(board, &places);
    let checker = rules.on(board, &places);
    let outlines = Outlines::new(board, &rules);
    let contacts = Contacts::new(&outlines);
    let items: Vec<Item<'_>> = contacts.items.iter().map(|c| c.item).collect();
    let mut found = 0;
    for (i, &a) in items.iter().enumerate() {
        for &b in items[..i].iter().filter(|b| b.net() != a.net()) {
            for layer in [Layer::F_CU, Layer::B_CU] {
                let is_there = |i: Item<'_>| if let Item::Track(t) = i { t.layer == layer } else { outlines.has_copper(i, layer) };
                if !is_there(a) || !is_there(b) {
                    continue;
                }
                let gap = checker.eval(Kind::Clearance, a, Some(b), Some(layer)).map_or(0, |l| l.min());
                found += outlines.shape(a, layer).touches(&outlines.shape(b, layer), gap - 500) as usize;
            }
        }
    }
    found
}

#[test]
fn pads_side_by_side_get_a_straight_track() {
    let mut b = board(&[(5.0, 10.0, "A"), (15.0, 10.0, "A")], "");
    let found = routed(&mut b, 1);
    assert_eq!((found.wanted, found.open.len(), found.copper.vias.len()), (1, 0, 0));
    // From the middle of one pad to that of the other.
    let ends: Vec<_> = found.copper.tracks.iter().map(|t| (t.a.x + t.b.x, t.a.y, t.b.y)).collect();
    assert_eq!((ends, found.copper.length()), (vec![(20_000_000, 10_000_000, 10_000_000)], 10.0));
    assert_eq!((open(&b), too_close(&b)), (0, 0));
}

/// Four nets that all cross each other.
const CROSSING: [(f64, f64, &str); 8] = [
    (3.0, 10.0, "A"), (17.0, 10.0, "A"), (10.0, 3.0, "B"), (10.0, 17.0, "B"),
    (4.0, 4.0, "C"), (16.0, 16.0, "C"), (16.0, 4.0, "D"), (4.0, 16.0, "D"),
];

#[test]
fn crossing_nets_find_their_ways() {
    let mut b = board(&CROSSING, "");
    let found = routed(&mut b, 2);
    assert_eq!((found.wanted, found.open.len()), (4, 0));
    assert_eq!((open(&b), too_close(&b)), (0, 0));
    // Everything is one step for undo.
    b.undo().unwrap();
    assert_eq!((b.tracks.len(), b.vias.len(), open(&b)), (0, 0, 4));
}

#[test]
fn the_result_does_not_depend_on_the_cores() {
    let [one, three] = [1, 3].map(|cores| routed(&mut board(&CROSSING, ""), cores));
    assert_eq!(one, three);
}

#[test]
fn tracks_that_are_there_stay_and_are_used() {
    let old = r#"(segment (start 5 10) (end 12 10) (width 0.2) (layer "F.Cu") (net "A") (uuid "s1"))
        (segment (start 10 2) (end 10 9.5) (width 0.2) (layer "F.Cu") (net "B") (uuid "s2"))"#;
    let mut b = board(&[(5.0, 10.0, "A"), (15.0, 10.0, "A"), (10.0, 2.0, "B"), (10.0, 18.0, "B")], old);
    let found = routed(&mut b, 1);
    assert_eq!((found.wanted, found.open.len(), open(&b), too_close(&b)), (2, 0, 0, 0));
    let of_a: f64 = found.copper.tracks.iter().filter(|t| b.nets[t.net.0 as usize] == "A").map(|t| t.a.distance(t.b)).sum();
    assert!(of_a < 3.1e6, "{of_a}");
    strip(&mut b).unwrap();
    assert_eq!((b.tracks.len(), b.vias.len()), (0, 0));
}

#[test]
fn what_cannot_be_reached_is_said_with_its_place() {
    // A ring of holes in the board around one of the pads.
    let ring = r#"(gr_circle (center 15 10) (end 17 10) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#;
    let mut b = board(&[(5.0, 10.0, "A"), (15.0, 10.0, "A"), (5.0, 15.0, "B"), (15.0, 15.0, "B")], ring);
    let found = routed(&mut b, 1);
    assert_eq!((found.wanted, found.open.len()), (2, 1), "{found:?}");
    let o = found.open[0];
    assert_eq!(o.why, Why::NoRoom);
    assert_eq!((b.nets[o.net.0 as usize].as_str(), o.from.distance(o.to)), ("A", 10e6));
    assert_eq!((open(&b), too_close(&b)), (1, 0));
}

#[test]
fn stopped_work_gives_what_is_good_so_far() {
    let mut b = board(&CROSSING, "");
    let rules = Rules::load(&b, &Places::new(&b));
    let watch = Watch::default();
    watch.stop();
    let found = route(&b, &rules, &Compute::new(Choice::default()), &watch);
    assert_eq!(found.open.len(), open(&b));
    found.copper.add_to(&mut b).unwrap();
    assert_eq!(too_close(&b), 0);
}

#[test]
fn pads_in_a_plane_need_no_tracks() {
    let zone = r#"(zone (net "GND") (layers "B.Cu" "F.Cu") (uuid "z1") (hatch edge 0.5) (connect_pads (clearance 0.3)) (min_thickness 0.25)
        (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts (xy 0 0) (xy 20 0) (xy 20 20) (xy 0 20))))"#;
    let mut b = board(&[(5.0, 10.0, "GND"), (15.0, 10.0, "GND"), (10.0, 5.0, "A"), (10.0, 15.0, "A")], zone);
    let found = routed(&mut b, 1);
    assert_eq!((found.wanted, found.open.len()), (2, 0));
    assert!(found.copper.tracks.iter().all(|t| b.nets[t.net.0 as usize] == "A"));
}

#[test]
fn holes_of_vias_stay_away_from_pads() {
    let mut b = board(&CROSSING, "");
    let found = routed(&mut b, 1);
    let least = Rules::load(&b, &Places::new(&b)).settings.setup.hole_clearance as f64;
    for v in &b.vias {
        let (line, width) = hole(Item::Via(v)).unwrap();
        for p in b.footprints.iter().flat_map(|f| &f.pads).filter(|p| p.net != v.net) {
            let (dx, dy) = ((line.a.x - p.position.x).abs() as f64 - 5e5, (line.a.y - p.position.y).abs() as f64 - 5e5);
            assert!(dx.max(0.0).hypot(dy.max(0.0)) >= width as f64 / 2.0 + least - 500.0);
        }
    }
    assert_eq!(b.vias.len(), found.copper.vias.len());
}

#[test]
fn hatched_planes_are_joined_where_they_have_copper() {
    let hatched = r#"(zone (net "G") (layer "F.Cu") (uuid "z") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.25)
        (fill yes (mode hatch) (thermal_gap 0.3) (thermal_bridge_width 0.3) (hatch_thickness 0.3) (hatch_gap 1.5) (hatch_orientation 0))
        (polygon (pts (xy 0.5 0.5) (xy 19.5 0.5) (xy 19.5 19.5) (xy 0.5 19.5))))"#;
    let mut pads = vec![(2.0, 2.0, "G"), (18.0, 2.0, "G"), (2.0, 18.0, "G"), (18.0, 18.0, "G"), (10.0, 10.0, "G")];
    pads.extend([(1.5, 6.0, "A"), (18.5, 7.0, "A"), (1.5, 13.0, "B"), (18.5, 14.0, "B"), (6.0, 1.5, "C"), (7.0, 18.5, "C")]);
    pads.extend([(8.5, 9.0, "D"), (11.5, 11.0, "D"), (8.5, 11.0, "E"), (11.5, 9.0, "E")]);
    let mut b = board(&pads, hatched);
    let found = routed(&mut b, 2);
    assert_eq!(found.open, []);
    let rules = Rules::load(&b, &Places::new(&b));
    assert_eq!((gaps(&b, &rules), too_close(&b)), (vec![], 0));
}

#[test]
fn tight_places_get_small_vias() {
    // The pad in the middle is walled in, and next to it there is only room for a small one.
    let corners = ["8.7 8.7", "11.3 8.7", "11.3 11.3", "8.7 11.3"];
    let wall = |i: usize| {
        let (a, b) = (corners[i], corners[(i + 1) % 4]);
        format!(r#"(segment (start {a}) (end {b}) (width 0.2) (layer "F.Cu") (net "W"))"#)
    };
    let mut b = board(&[(10.0, 10.0, "A"), (3.0, 10.0, "A")], &(0..4).map(wall).collect::<String>());
    let found = routed(&mut b, 1);
    // The one closest to the walls comes last.
    let mut vias: Vec<_> = found.copper.vias.iter().map(|v| (v.at.x, v.width)).collect();
    vias.sort_unstable();
    let sizes: Vec<i32> = vias.iter().map(|v| v.1).collect();
    assert_eq!((found.open.len(), sizes), (0, vec![600_000, 500_000]));
    assert_eq!(too_close(&b), 0);
}

#[test]
fn boards_without_connections_are_fine() {
    let found = routed(&mut board(&[], ""), 1);
    assert_eq!((found.wanted, found.copper.tracks.len()), (0, 0));
    let found = routed(&mut board(&[(5.0, 5.0, "A"), (10.0, 10.0, "B")], ""), 1);
    assert_eq!((found.wanted, found.copper.tracks.len()), (0, 0));
}

#[test]
fn tracks_look_as_if_drawn_by_hand() {
    let mut b = board(&[
        (3.0, 3.03, "A"), (17.0, 16.0, "A"), (3.0, 6.0, "B"), (15.51, 4.0, "B"), (10.0, 2.0, "C"), (9.4, 18.0, "C"),
        (2.0, 12.0, "D"), (18.0, 12.33, "D"), (10.0, 10.0, "D"),
    ], "");
    let found = routed(&mut b, 1);
    assert_eq!((found.open.len(), too_close(&b)), (0, 0));
    for t in &found.copper.tracks {
        let (x, y) = ((t.a.x - t.b.x).abs(), (t.a.y - t.b.y).abs());
        assert!(x < 3 || y < 3 || (x - y).abs() < 3, "odd angle: {t:?}");
        assert!(x.max(y) >= 100_000, "tiny: {t:?}");
    }
    // Each pad has a track that ends in its middle.
    for p in b.footprints.iter().flat_map(|f| &f.pads) {
        let is_end = |q: ecad_geom::Pt| q.distance(p.position) < 1_000.0;
        assert!(found.copper.tracks.iter().any(|t| is_end(t.a) || is_end(t.b)), "{:?}", p.position);
    }
}

#[test]
fn grounds_get_wider_tracks_where_there_is_room() {
    let mut b = board(&[(3.0, 5.0, "GND"), (17.0, 5.0, "GND"), (3.0, 10.0, "A"), (17.0, 10.0, "A")], "");
    let found = routed(&mut b, 1);
    let widths = |net: &str| -> Vec<i32> {
        found.copper.tracks.iter().filter(|t| b.nets[t.net.0 as usize] == net).map(|t| t.width).collect()
    };
    assert_eq!((widths("GND"), widths("A")), (vec![400_000], vec![200_000]));
    assert_eq!((found.open.len(), too_close(&b)), (0, 0));
}

#[test]
fn pads_with_one_spoke_get_another_bridge() {
    let zone = r#"(zone (net "G") (layer "F.Cu") (uuid "z") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.25)
        (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts (xy 0.5 0.5) (xy 19.5 0.5) (xy 19.5 19.5) (xy 0.5 19.5))))"#;
    // Others are in the way of three of the four spokes, but not of a slanted track.
    let mut b = board(&[(10.0, 10.0, "G"), (8.4, 10.0, "A"), (11.6, 10.0, "B"), (10.0, 8.4, "C"), (5.0, 15.0, "G")], zone);
    let found = routed(&mut b, 1);
    let [t] = &found.copper.tracks[..] else { panic!("{found:?}") };
    let (x, y) = ((t.b.x - 10_000_000).abs(), (t.b.y - 10_000_000).abs());
    assert!(x == y && x > 750_000, "{t:?}");
    assert_eq!(too_close(&b), 0);
}

/// How long both tracks of a pair are, and how much of the first one is next to the other one.
fn pair_of(found: &Outcome, board: &Board) -> ([f64; 2], f64) {
    let of = |name: &str| {
        let net = board.nets.iter().position(|n| n == name).unwrap();
        found.copper.tracks.iter().filter(|t| t.net.0 as usize == net).collect::<Vec<_>>()
    };
    let lines = ["USB_P", "USB_N"].map(of);
    let long = lines.each_ref().map(|l| l.iter().map(|t| t.a.distance(t.b)).sum::<f64>() / 1e6);
    let near = |p: Vec2| lines[1].iter().any(|t| point_to_side(p, t.a.vec(), t.b.vec()) < 0.9e6);
    let mut beside = 0.0;
    for t in &lines[0] {
        for i in 0..50 {
            let p = t.a.vec() + (t.b - t.a).vec().scaled((i as f64 + 0.5) / 50.0);
            beside += if near(p) { t.a.distance(t.b) / 50e6 } else { 0.0 };
        }
    }
    (long, beside / long[0])
}

#[test]
fn pairs_run_side_by_side_and_are_equally_long() {
    let mut b = board(&[(3.0, 4.3, "USB_P"), (3.0, 5.7, "USB_N"), (17.0, 14.3, "USB_P"), (17.0, 15.7, "USB_N"), (10.0, 3.0, "B"), (10.0, 17.0, "B")], "");
    let found = routed(&mut b, 2);
    assert_eq!((found.wanted, found.open.len()), (3, 0));
    assert_eq!((open(&b), too_close(&b)), (0, 0));
    let (long, beside) = pair_of(&found, &b);
    assert!((long[0] - long[1]).abs() < 0.1, "{long:?}");
    assert!(beside > 0.7, "{beside}");
}

#[test]
fn pairs_that_arrive_turned_around_change_sides_at_vias() {
    let mut b = board(&[(1.2, 9.3, "USB_P"), (1.2, 10.7, "USB_N"), (18.8, 10.7, "USB_P"), (18.8, 9.3, "USB_N")], "");
    let found = routed(&mut b, 2);
    assert_eq!((found.wanted, found.open.len()), (2, 0));
    assert_eq!((open(&b), too_close(&b)), (0, 0));
    let (long, beside) = pair_of(&found, &b);
    assert!(beside > 0.5 && !found.copper.vias.is_empty(), "{beside} {long:?}");
}

#[test]
fn tracks_stay_out_of_openings_in_the_solder_mask() {
    let part = r#"(footprint "J" (layer "F.Cu") (uuid "j") (at 10 10)
        (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net "C") (uuid "j1"))
        (pad "" smd rect (at 0 0) (size 6 6) (layers "F.Mask") (uuid "j2")))"#;
    let mut b = board(&[(3.0, 10.0, "A"), (17.0, 10.0, "A"), (10.0, 3.0, "C")], part);
    let found = routed(&mut b, 1);
    assert_eq!((found.wanted, found.open.len(), open(&b), too_close(&b)), (2, 0, 0, 0));
    let of_a = found.copper.tracks.iter().filter(|t| b.nets[t.net.0 as usize] == "A" && t.layer == Layer::F_CU);
    let is_out = |t: &ecad_autoroute::NewTrack| {
        (0..=20).map(|i| t.a.vec() + (t.b - t.a).vec().scaled(i as f64 / 20.0)).all(|p| (p.x - 10e6).abs().max((p.y - 10e6).abs()) >= 3e6)
    };
    assert!(of_a.into_iter().all(is_out));
}

#[test]
fn planes_are_known_by_what_fills_them() {
    // For each layer, the nets that fill it, and which of them should be kept free of tracks.
    let cases: [(&[&str], &[usize]); 6] = [
        (&["", "GND"], &[]),
        (&["", "GND", "+5V", ""], &[1, 2]),
        (&["GND", "GND", "GND", "GND"], &[1, 2]),
        (&["", "GND", "", "", "GND", ""], &[1, 4]),
        (&["GND"; 6], &[1, 4]),
        (&["GND"; 8], &[1, 4, 6]),
    ];
    for (nets, planes) in cases {
        let last = nets.len() - 1;
        let name = |l: usize| if l == 0 { "F.Cu".into() } else if l == last { "B.Cu".into() } else { format!("In{l}.Cu") };
        let number = |l: usize| if l == 0 { 0 } else if l == last { 2 } else { 2 * l + 2 };
        let layers: String = (0..=last).map(|l| format!(r#"({} "{}" signal)"#, number(l), name(l))).collect();
        let zones: String = nets.iter().enumerate().filter(|n| !n.1.is_empty()).map(|(l, net)| {
            format!(r#"(zone (net "{net}") (layer "{}") (uuid "z{l}") (hatch edge 0.5) (connect_pads (clearance 0.3)) (min_thickness 0.2)
                (fill (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts (xy 1 1) (xy 19 1) (xy 19 19) (xy 1 19))))"#, name(l))
        }).collect();
        let part = |i: usize, net: &str| format!(
            r#"(footprint "C" (layer "F.Cu") (uuid "c{i}") (at {} 5) (property "Reference" "C{i}")
            (pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net "{net}") (uuid "c{i}a")))"#, 3 + 2 * i);
        let parts: String = ["GND", "GND", "GND", "+5V", "+5V", "+5V"].iter().enumerate().map(|(i, n)| part(i, n)).collect();
        let text = START.replace(r#"(0 "F.Cu" signal) (2 "B.Cu" signal)"#, &layers);
        let b = Board::parse(format!("{text}{parts}{zones})")).unwrap();
        let places = Places::new(&b);
        let task = ecad_autoroute::task::Task::new(&b, &Rules::load(&b, &places), &places);
        let found: Vec<usize> = (0..=last).filter(|&l| task.prices[l] > 1.0).collect();
        assert_eq!(found, planes, "{nets:?}");
    }
}

#[test]
fn a_second_plan_may_have_more_pairs_than_the_first() {
    let b = board(&[
        (3.0, 4.3, "USB_P"), (3.0, 5.7, "USB_N"), (17.0, 4.3, "USB_P"), (17.0, 5.7, "USB_N"),
        (3.0, 13.3, "ETH_P"), (3.0, 14.7, "ETH_N"), (17.0, 13.3, "ETH_P"), (17.0, 14.7, "ETH_N"),
    ], "");
    let (places, watch) = (Places::new(&b), Watch::default());
    let rules = Rules::load(&b, &places);
    let task = || ecad_autoroute::task::Task::new(&b, &rules, &places);
    let (mut first, mut second) = (task(), task());
    assert_eq!(first.pairs.len(), 2);
    first.pairs.pop();
    let step = first.grid_step();
    let nets = |links: Vec<ecad_autoroute::pairs::Link>| links.iter().map(|l| l.net).collect::<Vec<_>>();
    let (few, more) = (nets(first.join_pairs()), nets(second.join_pairs()));
    assert_eq!((few.len(), more.len()), (1, 2));
    let mut old = Router::new(&first, step, &watch);
    old.plan(&few);
    let mut new = Router::after(&old, &second, &watch);
    new.plan_from(&old, &more);
    assert!(more.iter().all(|&n| new.missing_of(n) == 0));
}

#[test]
fn others_keep_their_distance_from_a_line_of_a_pair() {
    let b = board(&[(3.0, 3.0, "USB_P"), (3.0, 5.0, "USB_N"), (3.0, 9.0, "A"), (17.0, 9.0, "A")], "");
    let project = serde_json::json!({"net_settings": {"classes": [{
        "name": "Default", "clearance": 0.3, "track_width": 0.2, "via_diameter": 0.6, "via_drill": 0.3, "diff_pair_width": 0.2, "diff_pair_gap": 0.12
    }], "meta": {"version": 3}}});
    let places = Places::new(&b);
    let rules = Rules::new(&b, ecad_rules::Settings::new(&b, &project), None, &places);
    let task = ecad_autoroute::task::Task::new(&b, &rules, &places);
    let gaps = task.things.iter().filter(|t| t.is_copper).map(|t| task.gaps[t.gaps as usize][0].track);
    assert_eq!(gaps.collect::<Vec<_>>(), [300_000.0; 4]);
}

/// The board without anything on its back.
fn one_layer() -> String {
    r#"(zone (layer "B.Cu") (uuid "k") (hatch edge 0.5) (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour allowed) (footprints allowed))
        (polygon (pts (xy 0 0) (xy 20 0) (xy 20 20) (xy 0 20))))"#.into()
}

#[test]
fn nets_go_around_the_ends_of_others_when_there_is_no_other_way() {
    let mut b = board(&CROSSING, &one_layer());
    let found = routed(&mut b, 1);
    assert_eq!((found.wanted, found.open.len(), found.copper.vias.len()), (4, 0, 0));
    assert_eq!((open(&b), too_close(&b)), (0, 0));
}

#[test]
fn what_has_to_cross_on_one_layer_is_left_open() {
    // Each net reaches from edge to edge, so there is no way around.
    let mut b = board(&[(0.9, 10.0, "A"), (19.1, 10.0, "A"), (10.0, 0.9, "B"), (10.0, 19.1, "B"), (5.0, 5.0, "C"), (15.0, 5.0, "C")], &one_layer());
    let found = routed(&mut b, 1);
    assert_eq!((found.wanted, found.open.len()), (3, 1));
    assert_eq!((open(&b), too_close(&b)), (1, 0));
}

#[test]
fn all_pads_of_a_fine_chip_get_out() {
    // Between tracks of 0.2 mm that leave pads 0.4 mm apart there is just the distance they need.
    let pad = |i: usize| {
        let (x, y) = (if i < 7 { -2.0 } else { 2.0 }, (i % 7) as f64 * 0.4 - 1.2);
        format!(r#"(pad "{i}" smd rect (at {x} {y}) (size 0.75 0.2) (layers "F.Cu") (net "N{i}") (uuid "u{i}"))"#)
    };
    let chip: String = (0..14).map(pad).collect();
    // The others are in another order, so many have to cross.
    let names: Vec<String> = [3, 0, 5, 1, 6, 2, 4, 10, 13, 8, 12, 7, 11, 9].map(|i| format!("N{i}")).into();
    let others: Vec<(f64, f64, &str)> = names.iter().enumerate().map(|(i, n)| (if i < 7 { 3.0 } else { 17.0 }, 3.0 + 2.2 * (i % 7) as f64, n.as_str())).collect();
    let mut b = board(&others, &format!(r#"(footprint "U" (layer "F.Cu") (uuid "u") (at 10 10) {chip})"#));
    let found = routed(&mut b, 2);
    assert_eq!((found.wanted, found.open.len()), (14, 0));
    assert_eq!((open(&b), too_close(&b)), (0, 0));
}

#[test]
fn ways_out_are_only_kept_where_there_is_room_for_them() {
    let chip = |more: &str| {
        let pad = |i: usize| format!(r#"(pad "{i}" smd rect (at {} 0) (size 0.2 0.75) (layers "F.Cu") (net "N{i}") (uuid "u{i}"))"#, i as f64 * 0.4);
        let pads: String = (0..4).map(pad).collect();
        let others: Vec<(f64, f64, String)> = (0..4).map(|i| (3.0 + 4.0 * i as f64, 17.0, format!("N{i}"))).collect();
        let others: Vec<(f64, f64, &str)> = others.iter().map(|o| (o.0, o.1, o.2.as_str())).collect();
        let b = board(&others, &format!(r#"(footprint "U" (layer "F.Cu") (uuid "u") (at 10 10) {pads}){more}"#));
        let places = Places::new(&b);
        let task = ecad_autoroute::task::Task::new(&b, &Rules::load(&b, &places), &places);
        // How many at the upper and at the lower ends.
        let kept = |is_up: bool| task.kept.iter().filter(|t| (t.solid.bounds.max.y < 10_000_000) == is_up).count();
        (kept(true), kept(false))
    };
    assert_eq!(chip(""), (4, 4));
    // Something above the second one: it has to turn there, so its neighbours must not be in its way.
    let wall = r#"(footprint "R" (layer "F.Cu") (uuid "r") (at 10.4 9) (pad "1" smd rect (at 0 0) (size 0.2 0.2) (layers "F.Cu") (net "X") (uuid "r1")))"#;
    assert_eq!(chip(wall), (1, 4));
}

#[test]
fn copper_without_a_net_that_belongs_to_a_pad_does_not_shut_it_in() {
    let antenna = r#"(footprint "AE" (layer "F.Cu") (uuid "a") (at 10 10) (pad "1" smd rect (at 0 0) (size 0.5 0.5) (layers "F.Cu") (net "A") (uuid "a1"))
        (fp_poly (pts (xy 0 -1) (xy 2 -1) (xy 2 1) (xy 0 1)) (stroke (width 0) (type solid)) (fill yes) (layer "F.Cu") (uuid "a2")))"#;
    let mut b = board(&[(3.0, 10.0, "A"), (10.0, 5.0, "B"), (10.0, 15.0, "B")], antenna);
    let found = routed(&mut b, 1);
    assert_eq!((found.wanted, found.open.len()), (2, 0));
    // Others stay away from it.
    let of_b = found.copper.tracks.iter().filter(|t| b.nets[t.net.0 as usize] == "B" && t.layer == Layer::F_CU);
    let is_out = |p: Vec2| (p.x - 11e6).abs().max((p.y - 10e6).abs()) >= 1.29e6;
    assert!(of_b.into_iter().all(|t| (0..=20).all(|i| is_out(t.a.vec() + (t.b - t.a).vec().scaled(i as f64 / 20.0)))));
}

#[test]
fn the_lines_of_a_crystal_are_no_pair() {
    let pairs = |value: &str, lib: &str, reference: &str| {
        let part = |name: &str, lib: &str, value: &str, x: f64| format!(
            r#"(footprint "{lib}" (layer "F.Cu") (uuid "{name}") (at {x} 10) (property "Reference" "{name}") (property "Value" "{value}")
            (pad "1" smd rect (at 0 -1) (size 1 1) (layers "F.Cu") (net "X_P") (pinfunction "XIN") (uuid "{name}1"))
            (pad "2" smd rect (at 0 1) (size 1 1) (layers "F.Cu") (net "X_N") (pinfunction "XOUT") (uuid "{name}2"))
            (pad "3" smd rect (at 0 3) (size 1 1) (layers "F.Cu") (net "GND") (uuid "{name}3")))"#);
        let parts = part("U1", "Package_SO:SOIC-8", "MCU", 5.0) + &part(reference, lib, value, 15.0);
        let b = Board::parse(format!("{START}{parts})")).unwrap();
        let places = Places::new(&b);
        ecad_autoroute::task::Task::new(&b, &Rules::load(&b, &places), &places).pairs.len()
    };
    assert_eq!((pairs("USB", "Connector:USB", "J1"), pairs("32.768kHz", "Crystal:Crystal_SMD", "Y1")), (1, 0));
}

#[test]
fn pads_outside_of_the_board_stay_open() {
    let mut b = board(&[(-9.0, 3.0, "A"), (-9.0, 8.0, "A"), (30.0, 25.0, "B"), (35.0, 30.0, "B"), (3.0, 3.0, "C"), (17.0, 3.0, "C")], "");
    let found = routed(&mut b, 1);
    assert_eq!((found.wanted, found.open.len()), (3, 2));
    assert!(found.open.iter().all(|o| o.why == Why::NoRoom));
}
