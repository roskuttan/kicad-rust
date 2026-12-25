//! Distances along the board's surface, around slots and holes.

use common::{at, findings, messages};
use ecad_drc::{Finding, Kind};
use ecad_geom::{Pt, pt};
use std::f64::consts::PI;

mod common;

const LAYERS: &str = r#"(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal)
    (2 "B.Cu" signal) (25 "Edge.Cuts" user))"#;
const RULE: &str = r#"(rule "C" (constraint creepage (min 10mm)))"#;

fn mm(x: f64, y: f64) -> Pt {
    pt((x * 1e6).round() as i32, (y * 1e6).round() as i32)
}

fn pad(net: &str, layers: &str, x: f64, y: f64, size: f64) -> String {
    let shape = format!(r#"(at 0 0) (size {size} {size}) (layers "{layers}")"#);
    let pad = format!(r#"(pad "1" smd circle {shape} (net "{net}") (uuid "{net} {x} {y}"))"#);
    format!(r#"(footprint "x" (layer "F.Cu") (at {x} {y}) {pad})"#)
}

fn hole(x: f64, y: f64, drill: &str) -> String {
    let shape = format!(r#"(at 0 0) (size 1 1) (drill {drill}) (layers "*.Cu")"#);
    format!(r#"(footprint "x" (layer "F.Cu") (at {x} {y}) (pad "" np_thru_hole circle {shape}))"#)
}

fn frame([left, top, right, bottom]: [f64; 4]) -> String {
    let line = "(stroke (width 0.05) (type solid)) (fill no)";
    format!(r#"(gr_rect (start {left} {top}) (end {right} {bottom}) {line} (layer "Edge.Cuts"))"#)
}

fn board() -> String {
    frame([-50.0, -50.0, 50.0, 50.0])
}

fn check(name: &str, rules: &str, items: &str) -> Vec<Finding<Kind>> {
    findings(name, rules, &(LAYERS.to_owned() + items), &[Kind::Creepage])
}

fn actual(found: &[Finding<Kind>]) -> Vec<f64> {
    found.iter().map(|f| f64::from(f.actual.unwrap()) / 1e6).collect()
}

/// How long a way is.
fn length(f: &Finding<Kind>) -> f64 {
    f.path.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>() / 1e6
}

#[test]
fn copper_is_too_close_along_the_surface() {
    let pads = |x| board() + &pad("A", "F.Cu", 0.0, 0.0, 1.0) + &pad("B", "F.Cu", x, 0.0, 1.0);
    let found = check("near", RULE, &pads(8.0));
    assert_eq!(messages(&found), ["Creepage violation (rule 'C' creepage 10.0000 mm; actual 7.0000 mm)"]);
    assert_eq!(found[0].path, [mm(7.5, 0.0), mm(0.5, 0.0)]);
    assert_eq!(at(&found[0]), (7_500_000, 0));
    assert!(check("just-right", RULE, &pads(11.0)).is_empty());
    assert!(check("same-net", RULE, &pads(8.0).replace(r#""B""#, r#""A""#)).is_empty());
    assert!(check("no-rule", "", &pads(8.0)).is_empty());
}

#[test]
fn the_way_goes_around_slots() {
    // Two corners of the slot are nearer than the others: 3 mm to the side and 2.5 mm up.
    let pads = pad("A", "F.Cu", -3.5, 0.0, 1.0) + &pad("B", "F.Cu", 3.5, 0.0, 1.0);
    let found = check("slot", RULE, &(board() + &pads + &frame([-0.5, -2.5, 0.5, 10.0])));
    let way = 2.0 * (3.0_f64.hypot(2.5) - 0.5) + 1.0;
    assert!((actual(&found)[0] - way).abs() < 1e-6);
    assert_eq!(found[0].path[1..3], [mm(0.5, -2.5), mm(-0.5, -2.5)]);
    // Both ways are too long.
    assert!(check("long-slot", RULE, &(board() + &pads + &frame([-0.5, -5.0, 0.5, 5.0]))).is_empty());
    // A slot that is open to one side of the board leaves only one way.
    let notch = |depth: f64| {
        let cut = format!("(xy 0.5 9) (xy 0.5 {depth}) (xy -0.5 {depth}) (xy -0.5 9)");
        let corners = format!("(xy -9 -9) (xy 9 -9) (xy 9 9) {cut} (xy -9 9)");
        let line = r#"(stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts")"#;
        format!("(gr_poly (pts {corners}) {line})")
    };
    assert!((actual(&check("notch", RULE, &(notch(-2.5) + &pads)))[0] - way).abs() < 1e-6);
    assert!(check("deep-notch", RULE, &(notch(-6.0) + &pads)).is_empty());
}

#[test]
fn the_way_follows_round_holes() {
    let pads = pad("A", "F.Cu", -4.0, 0.0, 1.0) + &pad("B", "F.Cu", 4.0, 0.0, 1.0);
    let rule = RULE.replace("10mm", "11mm");
    // How far the middle of the round end is from the pads.
    for (name, drill, up) in [("hole", "2", 0.0_f64), ("long-hole", "oval 2 6", 2.0)] {
        let found = check(name, &rule, &(board() + &pads + &hole(0.0, 0.0, drill)));
        // Straight to the circle, along it, and straight on.
        let far = up.hypot(4.0);
        let along = 2.0 * (PI - 4.0_f64.atan2(up) - (1.0 / far).acos());
        let way = 2.0 * (far * far - 1.0).sqrt() + along - 1.0;
        assert!((actual(&found)[0] - way).abs() < 1e-4, "{:?} {way}", actual(&found));
        assert!((length(&found[0]) - way).abs() < 1e-3);
    }
}

#[test]
fn without_an_outline_only_the_distance_counts() {
    let pads = pad("A", "F.Cu", -3.0, 0.0, 1.0) + &pad("B", "F.Cu", 3.0, 0.0, 1.0);
    assert_eq!(actual(&check("no-outline", RULE, &(pads.clone() + &hole(0.0, 0.0, "2")))), [5.0]);
    // Copper outside the board is cut away.
    let edge = |right| frame([-50.0, -50.0, right, 50.0]);
    assert!(check("outside", RULE, &(edge(2.0) + &pads)).is_empty());
    assert!((actual(&check("cut-in-half", RULE, &(edge(3.0) + &pads)))[0] - 5.0).abs() < 1e-4);
    let slot = frame([-3.3, -20.0, 0.0, 20.0]);
    let found = check("cut-pad", r#"(rule "C" (constraint creepage (min 60mm)))"#, &(board() + &pads + &slot));
    // From where the slot cuts the pad, along the slot's edge.
    let way = (20.0 - 0.4) + 3.3 + (3.0_f64.hypot(20.0) - 0.5);
    assert!((actual(&found)[0] - way).abs() < 1e-4, "{:?} {way}", actual(&found));
}

#[test]
fn each_layer_counts() {
    let pads = pad("A", "*.Cu", 0.0, 0.0, 1.0) + &pad("B", "*.Cu", 5.0, 0.0, 1.0);
    let found = check("all-layers", RULE, &(board() + &pads));
    assert_eq!((found.len(), found[0].layer.as_deref()), (1, Some("F.Cu")));
    let track = |layer: &str| {
        let place = format!(r#"(start 3 -1) (end 3 1) (width 0.2) (layer "{layer}")"#);
        format!(r#"(segment {place} (net "B") (uuid "{layer}"))"#)
    };
    let found = check("inside", RULE, &(board() + &pads + &track("In2.Cu") + &track("B.Cu")));
    let layers: Vec<_> = found.iter().map(|f| f.layer.as_deref().unwrap()).collect();
    assert_eq!(layers, ["B.Cu", "In2.Cu", "F.Cu"]);
    assert_eq!(actual(&found), [2.4, 2.4, 4.0]);
    let apart = pad("A", "F.Cu", 0.0, 0.0, 1.0) + &pad("B", "B.Cu", 5.0, 0.0, 1.0);
    assert!(check("other-side", RULE, &(board() + &apart)).is_empty());
}

#[test]
fn rules_can_ask_for_items() {
    // The track is nearer than the pad, but only pads have to stay away.
    let track = r#"(segment (start 4 0) (end 8 0) (width 0.2) (layer "F.Cu") (net "B") (uuid "t"))"#;
    let pads = board() + &pad("A", "F.Cu", 0.0, 0.0, 1.0) + &pad("B", "F.Cu", 8.0, 0.0, 1.0);
    let rule = |other: &str| {
        let both = format!("A.NetName == 'A' && B.NetName == 'B' && B.Type == '{other}'");
        format!(r#"(rule "C" (condition "{both}") (constraint creepage (min 10mm)))"#)
    };
    assert_eq!(actual(&check("to-pads", &rule("Pad"), &(pads.clone() + track))), [7.0]);
    assert_eq!(actual(&check("to-tracks", &rule("Track"), &(pads.clone() + track))), [3.4]);
    assert!(check("to-vias", &rule("Via"), &(pads + track)).is_empty());
}

/// Numbers that look random and are always the same.
struct Dice(u64);

impl Dice {
    /// From 0 to 1.
    fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f64 / (1 << 24) as f64
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        ((low + (high - low) * self.roll()) * 100.0).round() / 100.0
    }
}

type Slot = [f64; 4];

/// Whether a line stays out of a slot, by cutting off what is not in it.
fn misses([left, top, right, bottom]: Slot, a: (f64, f64), b: (f64, f64)) -> bool {
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for (start, way, low, high) in [(a.0, b.0 - a.0, left, right), (a.1, b.1 - a.1, top, bottom)] {
        if way == 0.0 {
            if start <= low || start >= high {
                return true;
            }
            continue;
        }
        let (s, t) = ((low - start) / way, (high - start) / way);
        (from, to) = (from.max(s.min(t)), to.min(s.max(t)));
    }
    to - from < 1e-9
}

/// The shortest way between two points, found by trying all corners.
fn shortest(slots: &[Slot], a: (f64, f64), b: (f64, f64)) -> f64 {
    let corners = slots.iter().flat_map(|s| [(s[0], s[1]), (s[2], s[1]), (s[2], s[3]), (s[0], s[3])]);
    let points: Vec<(f64, f64)> = [a, b].into_iter().chain(corners).collect();
    let mut far = vec![f64::MAX; points.len()];
    let mut open: Vec<usize> = (0..points.len()).collect();
    far[0] = 0.0;
    while let Some(k) = (0..open.len()).min_by(|&i, &j| far[open[i]].total_cmp(&far[open[j]])) {
        let i = open.swap_remove(k);
        for &j in &open {
            let (p, q) = (points[i], points[j]);
            if slots.iter().all(|s| misses(*s, p, q)) {
                far[j] = far[j].min(far[i] + (p.0 - q.0).hypot(p.1 - q.1));
            }
        }
    }
    far[1]
}

#[test]
fn ways_through_many_slots_are_the_shortest() {
    let mut dice = Dice(7);
    for round in 0..40 {
        let mut slots: Vec<Slot> = Vec::new();
        for _ in 0..30 {
            let (x, y) = (dice.between(-15.0, 15.0), dice.between(-15.0, 15.0));
            let (w, h) = (dice.between(0.2, 8.0), dice.between(0.2, 8.0));
            let new = [x, y, x + w, y + h];
            let is_apart = |a: &Slot, b: &Slot| a[0] > b[2] + 0.3 || a[1] > b[3] + 0.3;
            if slots.iter().all(|s| is_apart(s, &new) || is_apart(&new, s)) {
                slots.push(new);
            }
        }
        let mut pads: Vec<(f64, f64)> = Vec::new();
        while pads.len() < 6 {
            let (x, y) = (dice.between(-20.0, 20.0), dice.between(-20.0, 20.0));
            let is_free = |s: &Slot| x < s[0] - 0.6 || x > s[2] + 0.6 || y < s[1] - 0.6 || y > s[3] + 0.6;
            if slots.iter().all(is_free) && pads.iter().all(|p| (p.0 - x).hypot(p.1 - y) > 1.1) {
                pads.push((x, y));
            }
        }
        let names = ["A", "B", "C", "D", "E", "F"];
        let items: String = slots.iter().map(|s| frame(*s)).collect();
        let copper: String = pads.iter().zip(names).map(|(p, n)| pad(n, "F.Cu", p.0, p.1, 1.0)).collect();
        let rule = r#"(rule "C" (constraint creepage (min 25mm)))"#;
        let found = check(&format!("maze-{round}"), rule, &(board() + &items + &copper));
        let mut count = 0;
        for (i, a) in pads.iter().enumerate() {
            for (j, b) in pads.iter().enumerate().skip(i + 1) {
                let way = shortest(&slots, *a, *b) - 1.0;
                let name = |i: usize| format!("{} {} {}", names[i], pads[i].0, pads[i].1).to_lowercase();
                let both = [name(j), name(i)];
                let ours = found.iter().find(|f| both.iter().all(|b| f.items.iter().any(|i| i.uuid == *b)));
                assert_eq!(ours.is_some(), way < 25.0, "{round} {both:?} {way}");
                let Some(ours) = ours else { continue };
                count += 1;
                let actual = f64::from(ours.actual.unwrap()) / 1e6;
                assert!((actual - way).abs() < 1e-5, "{round} {both:?} {actual} {way}");
                assert!((length(ours) - way).abs() < 1e-5);
            }
        }
        assert_eq!(count, found.len());
    }
}
