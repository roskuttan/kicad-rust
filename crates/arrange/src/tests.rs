use crate::problem::Problem;
use crate::random::Random;
use crate::state::State;
use crate::*;
use ecad_geom::{MM, pt};

/// A chip with its capacitors, crystal and LED in a heap on one corner of the board, lying at odd
/// angles, and a connector and a locked hole where they belong.
fn board() -> Board {
    let part = |lib: &str, name: &str, value: &str, at: &str, more: &str, pads: &[(&str, f64, f64, &str, &str)]| {
        let pads: String = pads.iter().map(|(number, x, y, net, function)| {
            format!(
                r#"(pad "{number}" smd rect (at {x} {y}) (size 0.6 0.5) (layers "F.Cu") (net "{net}") (pinfunction "{function}"))"#
            )
        }).collect();
        let half = if lib.contains("QFP") { 5.0 } else if lib.contains("Conn") { 3.5 } else { 1.1 };
        let yard = format!(
            r#"(fp_rect (start -{half} -{}) (end {half} {}) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))"#,
            half * 0.7, half * 0.7,
        );
        format!(
            r#"(footprint "{lib}" {more} (layer "F.Cu") (at {at}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {yard} {pads})"#
        )
    };
    let two = |lib: &str, name: &str, value: &str, at: &str, a: &str, b: &str| {
        part(lib, name, value, at, "", &[("1", -0.6, 0.0, a, ""), ("2", 0.6, 0.0, b, "")])
    };
    let text = [
        r#"(gr_rect (start 0 0) (end 40 30) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#.into(),
        part("Package_QFP:LQFP", "U1", "MCU", "3 3 30", "", &[
            ("1", -4.0, -2.0, "+3V3", "VDD"), ("2", -4.0, 0.0, "XI", "X1"), ("3", -4.0, 1.0, "XO", "X2"),
            ("4", 4.0, 2.0, "+3V3", "VDD"), ("5", 4.0, 0.0, "GND", "VSS"), ("6", 4.0, -2.0, "LED", "PA1"),
            ("7", -4.0, -1.0, "GND", "VSS"), ("8", 0.0, 3.0, "TX", "TX"),
        ]),
        two("Capacitor_SMD:C_0402", "C1", "100n", "3 3 45", "+3V3", "GND"),
        two("Capacitor_SMD:C_0402", "C2", "100n", "4 3 90", "+3V3", "GND"),
        two("Capacitor_SMD:C_0402", "C5", "12p", "3 4", "XI", "GND"),
        two("Capacitor_SMD:C_0402", "C6", "12p", "4 4 200", "XO", "GND"),
        two("Crystal:Crystal_SMD", "Y1", "12MHz", "5 5 270", "XI", "XO"),
        two("Resistor_SMD:R_0402", "R1", "1k", "-20 5", "LED", "LED_A"),
        two("LED_SMD:LED_0603", "D1", "red", "-20 5", "LED_A", "GND"),
        part("Connector_JST:Conn", "J1", "UART", "35 15 90", "", &[
            ("1", -2.0, 0.0, "TX", ""), ("2", 0.0, 0.0, "GND", ""), ("3", 2.0, 0.0, "+3V3", ""),
        ]),
        part("Resistor_SMD:R_0402", "R9", "0", "20 15", "(locked yes)", &[("1", -0.6, 0.0, "", ""), ("2", 0.6, 0.0, "", "")]),
    ];
    Board::parse(format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {})"#,
        text.concat()
    )).unwrap()
}

fn node(b: &Board, name: &str) -> NodeId {
    b.footprints.iter().find(|f| f.reference() == name).unwrap().node
}

fn place(b: &Board, name: &str) -> (Pt, f64) {
    let f = b.footprints.iter().find(|f| f.reference() == name).unwrap();
    (f.transform.translate, f.transform.rotate.normalized().0)
}

fn state(p: &Problem) -> State<'_> {
    State::new(p, p.parts.iter().map(|p| p.start).collect())
}

#[test]
fn places_all_parts_and_says_why() {
    let mut board = board();
    let (before, saved) = (place(&board, "J1"), board.doc.write(Default::default()));
    let options = Options::default();
    let found = arrange(&board, Roles::of(&board), &options, &|_| true);
    let best = &found[0];
    assert!(best.no_room.is_empty());
    assert_eq!((best.report.overlaps, best.report.outside), (0, 0), "{:?}", best.report);
    assert_eq!(best.moves.len(), 8);
    let why = |name: &str| best.moves.iter().find(|m| m.reference == name).unwrap().reason.as_str();
    assert!(why("C1").contains("of U1, because it steadies its supply"), "{}", why("C1"));
    assert!(why("Y1").contains("of U1, because clock tracks must be short"), "{}", why("Y1"));

    board.edit("Place", |e| best.apply(e)).unwrap();
    assert_eq!(place(&board, "J1"), before);
    assert_eq!(place(&board, "R9").0, pt(20 * MM, 15 * MM));
    // Read anew, the board is as good as was said, and nothing lies aslant.
    let problem = Problem::new(&board, Roles::of(&board), &Options { keep_angles: true, ..options });
    let again = state(&problem);
    assert!(again.cost.is_legal(), "{:?}", again.cost);
    assert!((again.cost.wires - best.report.wires).abs() < 0.1, "{:?} {:?}", again.cost, best.report);
    assert!(problem.parts.iter().all(|p| p.base.0 == 0.0));
    assert!(best.report.reach(&[ecad_roles::BondKind::Decoupling]).unwrap() < 3.0, "{:?}", best.report);
    board.undo();
    assert_eq!(board.doc.write(Default::default()), saved);
}

#[test]
fn finds_the_same_again_and_stops_when_told() {
    let board = board();
    let options = Options { effort: 0.2, ..Options::default() };
    let places = || {
        let found = arrange(&board, Roles::of(&board), &options, &|_| true);
        found.iter().flat_map(|f| f.moves.iter().map(|m| (m.to, m.angle.0 as i32))).collect::<Vec<_>>()
    };
    assert_eq!(places(), places());
    assert!(arrange(&board, Roles::of(&board), &options, &|p| p < 0.3).is_empty());
}

#[test]
fn parts_on_the_other_side_come_back_as_planned() {
    let mut board = board();
    let options = Options { both_sides: true, move_connectors: true, ..Options::default() };
    let problem = Problem::new(&board, Roles::of(&board), &options);
    let mut random = Random::new(5);
    let places: Vec<_> = problem.parts.iter().map(|p| {
        let at = pt(random.below(40 * MM as usize) as i32, random.below(30 * MM as usize) as i32);
        if p.is_fixed { p.start } else { problem::Place { at, pose: random.below(8) as u8 } }
    }).collect();
    let planned = State::new(&problem, places.clone());
    board.edit("Place", |e| Proposal::new(&problem, &places).apply(e)).unwrap();
    let problem = Problem::new(&board, Roles::of(&board), &options);
    let real = state(&problem);
    let same = |a: f64, b: f64| (a - b).abs() < 0.05 * a.max(1.0);
    let (a, b) = (planned.cost, real.cost);
    assert!(same(a.wires, b.wires) && same(a.pulls, b.pulls) && same(a.overlap, b.overlap) && same(a.outside, b.outside), "{a:?} {b:?}");
}

#[test]
fn others_follow_a_part_that_was_moved() {
    let mut board = board();
    let options = Options::default();
    let best = arrange(&board, Roles::of(&board), &options, &|_| true).remove(0);
    board.edit("Place", |e| best.apply(e)).unwrap();
    let chip = node(&board, "U1");
    let from = place(&board, "U1").0;
    let to = pt(if from.x > 20 * MM { 8 * MM } else { 30 * MM }, 22 * MM);
    board.edit("Move", |e| e.translate(&[chip], pt(to.x - from.x, to.y - from.y))).unwrap();
    let next = adapt(&board, Roles::of(&board), &[chip], &options, &|_| true).unwrap();
    board.edit("Follow", |e| next.apply(e)).unwrap();
    assert_eq!(place(&board, "U1").0, to);
    assert_eq!((next.report.overlaps, next.report.outside), (0, 0));
    assert!(next.report.reach(&[ecad_roles::BondKind::Decoupling]).unwrap() < 3.0, "{:?}", next.report);
}

#[test]
fn finds_a_free_place_near_a_point() {
    let mut board = board();
    let part = node(&board, "C1");
    let target = pt(20 * MM, 15 * MM);
    let (at, angle) = place_near(&board, Roles::of(&board), part, 0, target).unwrap();
    board.edit("Move", |e| {
        let (from, old) = (pt(3 * MM, 3 * MM), Angle(45.0));
        e.rotate(&[part], from, Angle(angle.0 - old.0))?;
        e.translate(&[part], pt(at.x - from.x, at.y - from.y))
    }).unwrap();
    let f = board.footprints.iter().find(|f| f.node == part).unwrap();
    let far = f.pads[0].position.distance(target) / MM as f64;
    // R9 lies on the point itself.
    assert!((0.5..2.0).contains(&far), "{far}");
    let options = Options { only: Some([part].into()), ..Options::default() };
    let problem = Problem::new(&board, Roles::of(&board), &options);
    assert!(state(&problem).cost.is_legal());
}

#[test]
fn undo_goes_back_exactly() {
    let board = board();
    let problem = Problem::new(&board, Roles::of(&board), &Options { both_sides: true, ..Options::default() });
    let moves = Moves::new(&problem, true);
    let mut random = Random::new(3);
    let mut now = State::new(&problem, anneal::scatter(&problem, &mut random));
    let mut change = Vec::new();
    for k in 0..2000 {
        let (cost, places) = (now.cost, now.places.clone());
        moves.pick(&now, &mut random, 20e6, &mut change);
        now.try_places(&change);
        if k % 3 == 0 {
            now.keep();
            let fresh = State::new(&problem, now.places.clone()).cost;
            assert!((fresh.total(1.0) - now.cost.total(1.0)).abs() < 1e-6, "{fresh:?} {:?}", now.cost);
        } else {
            now.undo();
            assert_eq!((now.cost, &now.places), (cost, &places));
        }
    }
}
