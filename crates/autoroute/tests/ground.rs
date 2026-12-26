//! Vias between ground areas, tracks as wide as before, and crystals that others stay away from.

use ecad_autoroute::quiet::length_inside;
use ecad_autoroute::solid::side_to_side;
use ecad_autoroute::task::Task;
use ecad_autoroute::wishes::Wishes;
use ecad_autoroute::{NewVia, Outcome, ground_vias, real::gaps, route_as_wished, strip};
use ecad_board::Board;
use ecad_compute::{Compute, Watch};
use ecad_geom::Pt;
use ecad_rules::Rules;
use ecad_shape::Places;

/// A board of 40 by 30 mm with two layers. `sides` are those with an area on ground.
fn board(sides: &str, parts: &str) -> Board {
    let area = format!(
        r#"(zone (net "GND") (layers {sides}) (uuid "z") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
        (fill yes (thermal_gap 0.2) (thermal_bridge_width 0.3)) (polygon (pts (xy 0.5 0.5) (xy 39.5 0.5) (xy 39.5 29.5) (xy 0.5 29.5))))"#
    );
    let start = r#"(kicad_pcb (version 20260710) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 40 30) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))"#;
    Board::parse(format!("{start}{parts}{})", if sides.is_empty() { String::new() } else { area })).unwrap()
}

/// A part with pads of 0.8 mm on the front: where they are, seen from the first one, and their nets.
fn part(name: &str, kind: &str, x: f64, y: f64, pads: &[(f64, f64, &str)]) -> String {
    let pad = |(i, (px, py, net)): (usize, &(f64, f64, &str))| {
        format!(r#"(pad "{}" smd rect (at {px} {py}) (size 0.8 0.8) (layers "F.Cu") (net "{net}") (uuid "{name}{i}"))"#, i + 1)
    };
    let pads: String = pads.iter().enumerate().map(pad).collect();
    format!(r#"(footprint "{kind}" (layer "F.Cu") (uuid "{name}") (at {x} {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS")) {pads})"#)
}

fn routed(b: &Board, wishes: &Wishes) -> Outcome {
    let rules = Rules::load(b, &Places::new(b));
    let out = route_as_wished(b, &rules, wishes, &Compute::new(Default::default()), &Watch::default());
    let mut done = b.clone();
    out.copper.add_to(&mut done).unwrap();
    assert_eq!((out.open.len(), gaps(&done, &rules).len()), (0, 0));
    out
}

fn on_ground<'a>(b: &'a Board, vias: &'a [NewVia]) -> impl Iterator<Item = &'a NewVia> {
    vias.iter().filter(|v| b.nets[v.net.0 as usize] == "GND")
}

fn signal() -> String {
    part("R1", "R", 5.0, 5.0, &[(0.0, 0.0, "A"), (2.0, 0.0, "GND")]) + &part("R2", "R", 30.0, 20.0, &[(0.0, 0.0, "A"), (2.0, 0.0, "GND")])
}

#[test]
fn ground_areas_are_joined_all_over() {
    let b = board(r#""F.Cu" "B.Cu""#, &signal());
    let found = routed(&b, &Wishes::default());
    assert!(found.ground_vias >= 8, "{}", found.ground_vias);
    let vias: Vec<Pt> = on_ground(&b, &found.copper.vias).map(|v| v.at).collect();
    for (x, y) in (0..=8).flat_map(|x| (0..=6).map(move |y| (x, y))) {
        let at = Pt { x: 1_000_000 + x * 4_700_000, y: 1_000_000 + y * 4_600_000 };
        let far = vias.iter().map(|v| v.distance(at)).fold(f64::INFINITY, f64::min);
        assert!(far < 10_500_000.0, "{at:?} is {far} from a via");
    }
    // Asked again, nothing is missing.
    let mut done = b.clone();
    found.copper.add_to(&mut done).unwrap();
    let rules = Rules::load(&done, &Places::new(&done));
    assert_eq!(ground_vias(&done, &rules, &Compute::new(Default::default()), &Watch::default()).vias, []);
}

#[test]
fn each_pad_has_its_own_way_down() {
    let parts: String = (0..6).map(|i| part(&format!("C{i}"), "Capacitor_SMD:C_0603", 6.0 + 5.0 * i as f64, 8.0 + 2.0 * i as f64, &[(0.0, 0.0, "A"), (1.6, 0.0, "GND")])).collect();
    let b = board(r#""F.Cu" "B.Cu""#, &parts);
    let found = routed(&b, &Wishes::default());
    let pads = b.footprints.iter().flat_map(|f| &f.pads).filter(|p| b.nets[p.net.0 as usize] == "GND");
    for p in pads {
        let own = on_ground(&b, &found.copper.vias).filter(|v| v.at.distance(p.position) < 1_500_000.0);
        assert!(own.count() > 0, "{:?}: {:?}", p.position, found.copper.vias);
        // The area on the front joins the two.
        assert!(found.copper.tracks.iter().all(|t| t.net != p.net));
    }
}

#[test]
fn nobody_has_to_have_them() {
    let b = board(r#""F.Cu" "B.Cu""#, &signal());
    assert_eq!(routed(&b, &Wishes { no_ground_vias: true, ..Wishes::default() }).ground_vias, 0);
    // One area has nothing to be joined to.
    let b = board(r#""B.Cu""#, &signal());
    let found = routed(&b, &Wishes::default());
    assert_eq!(found.ground_vias, 0, "{:?}", found.copper);
}

#[test]
fn what_was_there_before_comes_back() {
    let mut b = board(r#""F.Cu" "B.Cu""#, &signal());
    let old = r#"(segment (start 5 5) (end 5 20) (width 1.1) (layer "F.Cu") (net "A"))"#;
    let vias = [(12.3, 21.7), (33.1, 4.9)];
    b.edit("", |e| {
        e.add(old)?;
        for (x, y) in vias {
            e.add(&format!(r#"(via (at {x} {y}) (size 0.7) (drill 0.35) (layers "F.Cu" "B.Cu") (net "GND"))"#))?;
        }
        Ok(())
    })
    .unwrap();
    let before = strip(&mut b).unwrap();
    assert_eq!((before.widths.as_slice(), before.vias.len()), (&[("A".to_owned(), 1.1)][..], 2));
    let found = routed(&b, &Wishes { before, no_ground_vias: true, ..Wishes::default() });
    let wide: f64 = found.copper.tracks.iter().filter(|t| t.width == 1_100_000).map(|t| t.a.distance(t.b)).sum();
    assert!(wide > 0.9e6 * found.copper.length(), "{:?}", found.copper.tracks);
    let kept: Vec<(i32, i32, i32)> = on_ground(&b, &found.copper.vias).filter(|v| v.width == 700_000).map(|v| (v.at.x, v.at.y, v.drill)).collect();
    assert_eq!(kept, [(12_300_000, 21_700_000, 350_000), (33_100_000, 4_900_000, 350_000)]);
}

#[test]
fn widths_can_be_asked_for() {
    let b = board("", &signal());
    for width in [0.21, 0.5, 2.0] {
        let found = routed(&b, &Wishes { widths: vec![("A".into(), width)], ..Wishes::default() });
        let of_net = found.copper.tracks.iter().filter(|t| b.nets[t.net.0 as usize] == "A");
        let (mut all, mut good) = (0.0, 0.0);
        for t in of_net {
            all += t.a.distance(t.b);
            good += if t.width == (width * 1e6) as i32 { t.a.distance(t.b) } else { 0.0 };
        }
        assert!(good > 0.85 * all, "{width}: {good} of {all}, {:?}", found.copper.tracks);
    }
}

#[test]
fn heat_gets_out_of_chips() {
    let chip = r#"(footprint "QFN" (layer "F.Cu") (uuid "u") (at 20 15 30) (property "Reference" "U1" (at 0 0) (layer "F.SilkS"))
        (pad "1" smd rect (at -4 0 30) (size 0.8 0.3) (layers "F.Cu") (net "A") (uuid "u1"))
        (pad "2" smd rect (at 0 0 30) (size 4 3) (layers "F.Cu") (net "GND") (uuid "u2")))"#;
    let b = board(r#""B.Cu""#, &format!("{chip}{}", part("R1", "R", 5.0, 5.0, &[(0.0, 0.0, "A"), (2.0, 0.0, "GND")])));
    let found = routed(&b, &Wishes::default());
    let inside = on_ground(&b, &found.copper.vias).filter(|v| v.at.distance(Pt { x: 20_000_000, y: 15_000_000 }) < 2_500_000.0);
    assert!(inside.count() >= 6, "{:?}", found.copper.vias);
}

#[test]
fn others_stay_away_from_crystals() {
    let chip = [(0.0, 0.0, "XI"), (0.0, 2.0, "XO"), (4.0, 0.0, "GND"), (4.0, 2.0, "B"), (8.0, 0.0, "C"), (8.0, 2.0, "D"), (8.0, 4.0, "E"), (4.0, 4.0, "F")];
    let parts = [
        part("Y1", "Crystal:Crystal_SMD_3215-2Pin_3.2x1.5mm", 12.0, 14.0, &[(0.0, 0.0, "XI"), (0.0, 2.5, "XO")]),
        part("C1", "Capacitor_SMD:C_0402", 9.0, 14.0, &[(0.0, 0.0, "XI"), (-1.0, 0.0, "GND")]),
        part("C2", "Capacitor_SMD:C_0402", 9.0, 16.5, &[(0.0, 0.0, "XO"), (-1.0, 0.0, "GND")]),
        part("U1", "QFP", 18.0, 14.0, &chip),
        // Its straight way goes through between crystal and capacitors.
        part("R1", "R", 10.5, 4.0, &[(0.0, 0.0, "S"), (2.0, 0.0, "B")]),
        part("R2", "R", 10.5, 26.0, &[(0.0, 0.0, "S"), (2.0, 0.0, "C")]),
    ];
    let mut b = board("", &parts.concat());
    let found = routed(&b, &Wishes::default());
    found.copper.add_to(&mut b).unwrap();
    let places = Places::new(&b);
    let task = Task::new(&b, &Rules::load(&b, &places), &places);
    assert_eq!(task.quiet.len(), 1);
    let near: f64 = b.tracks.iter().map(|t| length_inside(&task, t.net.0, t.start.vec(), t.end.vec())).sum();
    assert_eq!(near, 0.0);
    // The straight way is one of those that are watched.
    let s = b.nets.iter().position(|n| n == "S").unwrap() as u32;
    let at = |x: f64, y: f64| Pt { x: (x * 1e6) as i32, y: (y * 1e6) as i32 }.vec();
    assert!(length_inside(&task, s, at(10.5, 4.0), at(10.5, 26.0)) > 2e6);
}

#[test]
fn wide_tracks_keep_away_from_copper_between_pads() {
    // A bridge of solder that belongs to no net lies on both pads.
    let bridge = r#"(footprint "F" (layer "F.Cu") (uuid "F1") (at 20 15) (property "Reference" "F1" (at 0 0) (layer "F.SilkS"))
        (fp_line (start -1.4 0) (end 1.4 0) (stroke (width 0.25) (type solid)) (layer "F.Cu") (uuid "s"))
        (pad "1" smd rect (at -1.6 0) (size 1.5 1.7) (layers "F.Cu") (net "A") (uuid "p1"))
        (pad "2" smd rect (at 1.6 0) (size 1.5 1.7) (layers "F.Cu") (net "B") (uuid "p2")))"#;
    let ends = part("R1", "R", 18.4, 27.0, &[(0.0, 0.0, "A")]) + &part("R2", "R", 21.6, 3.0, &[(0.0, 0.0, "B")]);
    let b = board("", &(ends + bridge));
    let found = routed(&b, &Wishes { widths: vec![("A".into(), 3.0)], ..Wishes::default() });
    let wide = found.copper.tracks.iter().filter(|t| t.width == 3_000_000);
    assert!(wide.clone().map(|t| t.a.distance(t.b)).sum::<f64>() > 5e6, "{:?}", found.copper.tracks);
    // Its right end is where the two are closest, or its middle for those above and below.
    let line = (Pt { x: 18_600_000, y: 15_000_000 }.vec(), Pt { x: 21_400_000, y: 15_000_000 }.vec());
    for t in wide {
        let far = side_to_side(t.a.vec(), t.b.vec(), line.0, line.1) - 1_500_000.0 - 125_000.0;
        assert!(far > 199_000.0, "{far} {t:?}");
    }
}

#[test]
fn ways_down_are_no_thinner_than_tracks_may_be() {
    // The least width of a track is more than that of the pads.
    let mut b = board(r#""B.Cu""#, &signal().replace("(size 0.8 0.8)", "(size 0.18 0.8)"));
    b.beside.settings = Some(r#"{"board": {"design_settings": {"rules": {"min_track_width": 0.2}}}}"#.into());
    let found = routed(&b, &Wishes::default());
    let least = found.copper.tracks.iter().map(|t| t.width).min();
    assert!(least >= Some(200_000), "{least:?}");
}
