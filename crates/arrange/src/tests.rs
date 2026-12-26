use crate::problem::Problem;
use crate::random::Random;
use crate::state::State;
use crate::*;
use ecad_board::Layer;
use ecad_geom::{MM, Rect, pt};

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
    for board in [board(), channels()] {
        undo_goes_back_on(&board);
    }
}

fn undo_goes_back_on(board: &Board) {
    let problem = Problem::new(board, Roles::of(board), &Options { both_sides: true, ..Options::default() });
    let moves = Moves::new(&problem);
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

/// Parts that were only just brought in, beside each other, with nothing drawn yet.
fn new_board() -> Board {
    let part = |lib: &str, name: &str, x: i32, drawn: &str, pads: &str| format!(
        r#"(footprint "{lib}" (layer "F.Cu") (at {x} 10) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "" (at 0 0) (layer "F.Fab")) {drawn} {pads})"#
    );
    let rect = |layer: &str, x: f64, y: f64, to_x: f64, to_y: f64| format!(
        r#"(fp_rect (start {x} {y}) (end {to_x} {to_y}) (stroke (width 0.05) (type solid)) (fill no) (layer "{layer}"))"#
    );
    let body = |x: f64, y: f64, to_x: f64, to_y: f64| {
        rect("F.Fab", x, y, to_x, to_y) + &rect("F.CrtYd", x - 0.5, y - 0.5, to_x + 0.5, to_y + 0.5)
    };
    let row = |x: f64, y: f64, nets: &[&str]| -> String {
        let pad = |(i, net): (usize, &&str)| format!(
            r#"(pad "{}" smd rect (at {} {y}) (size 0.6 1.2) (layers "F.Cu") (net "{net}"))"#, i + 1, x + i as f64
        );
        nets.iter().enumerate().map(pad).collect()
    };
    let line = r#"(fp_line (start -4 3) (end 4 3) (stroke (width 0.1) (type solid)) (layer "Dwgs.User"))
        (fp_text user "PCB Edge" (at 0 2.6) (layer "Dwgs.User"))"#;
    let hole = r#"(pad "" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers "*.Cu" "*.Mask"))"#;
    let mut text: String = (0..4).map(|i| part("MountingHole:MountingHole_3.2mm_M3", &format!("H{i}"), i * 5, "", hole)).collect();
    text += &part("Connector_USB:USB_C_Receptacle_Horizontal", "J1", 30, &(body(-4.5, -4.0, 4.5, 4.0) + line),
        &row(-2.0, -3.5, &["VBUS", "D+", "D-", "CC", "GND"]));
    text += &part("Connector_JST:JST_PH_S4B-PH-SM4-TB_1x04_Horizontal", "J2", 45, &body(-4.0, -1.0, 4.0, 6.5),
        &row(-1.5, -0.5, &["SDA", "SCL", "VBUS", "GND"]));
    text += &part("RF_Module:ESP32-WROOM-32", "U1", 60, &body(-9.0, -15.0, 9.0, 10.0),
        &row(-4.0, 9.5, &["D+", "D-", "CC", "SDA", "SCL", "VBUS", "GND", "IO"]));
    text += &part("Resistor_SMD:R_0603", "R1", 80, &body(-0.8, -0.4, 0.8, 0.4), &row(-0.5, 0.0, &["CC", "GND"]));
    Board::parse(format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {text})"#
    )).unwrap()
}

#[test]
fn a_new_board_gets_an_outline_with_connectors_at_its_edge() {
    let mut board = new_board();
    let best = arrange(&board, Roles::of(&board), &Options::default(), &|_| true).remove(0);
    let edge = best.outline.unwrap().bounds;
    assert!(best.no_room.is_empty());
    board.edit("Place", |e| best.apply(e)).unwrap();
    let closed = ecad_shape::closed::board_area(&board, 10_000);
    assert!(closed.is_good);
    assert_eq!(closed.area.bounds(), edge);

    let on = |name: &str, x: f64, y: f64| {
        let f = board.footprints.iter().find(|f| f.reference() == name).unwrap();
        f.transform.apply(pt((x * 1e6) as i32, (y * 1e6) as i32))
    };
    // How far a point is from the edge that it is nearest to, if the part looks that way.
    let is_at_edge = |front: Pt, back: Pt| {
        let d = front - back;
        let sides = [(edge.max.x - front.x, d.x), (front.x - edge.min.x, -d.x), (edge.max.y - front.y, d.y), (front.y - edge.min.y, -d.y)];
        sides.iter().any(|&(far, ahead)| far.abs() <= MM / 4 && ahead > MM / 2)
    };
    assert!(is_at_edge(on("J1", 0.0, 3.0), on("J1", 0.0, 0.0)), "{:?} in {edge:?}", on("J1", 0.0, 3.0));
    assert!(is_at_edge(on("J2", 0.0, 6.5), on("J2", 0.0, 0.0)), "{:?} in {edge:?}", on("J2", 0.0, 6.5));
    assert!(is_at_edge(on("U1", 0.0, -15.0), on("U1", 0.0, 0.0)), "{:?} in {edge:?}", on("U1", 0.0, -15.0));
    let mut corners: Vec<(bool, bool)> = (0..4).map(|i| {
        let at = on(&format!("H{i}"), 0.0, 0.0);
        let (x, y) = ((at.x - edge.min.x).min(edge.max.x - at.x), (at.y - edge.min.y).min(edge.max.y - at.y));
        assert!((2 * MM..5 * MM).contains(&x) && (2 * MM..5 * MM).contains(&y), "{at:?} in {edge:?}");
        (at.x - edge.min.x > 5 * MM, at.y - edge.min.y > 5 * MM)
    }).collect();
    corners.sort_unstable();
    corners.dedup();
    assert_eq!(corners.len(), 4);

    // Once they have their place, they keep it.
    let again = arrange(&board, Roles::of(&board), &Options::default(), &|_| true).remove(0);
    assert!(again.outline.is_none());
    let names: Vec<&str> = again.moves.iter().map(|m| m.reference.as_str()).collect();
    assert_eq!(names, ["U1", "R1"]);
}

#[test]
fn measures_the_way_to_the_edge() {
    let corners = [(0, 0), (20, 0), (20, 10), (10, 10), (10, 30), (0, 30)];
    let area: Vec<Pt> = corners.iter().map(|&(x, y)| pt(x * MM, y * MM)).collect();
    let region = region::Region::new(&area.into(), &[]);
    let far = |x: i32, y: i32| [0, 1, 2, 3].map(|q| region.to_edge(pt(x * MM, y * MM), q).round() as i32);
    assert_eq!(far(4, 3), [16, 3, 4, 27]);
    assert_eq!(far(4, 20), [6, 20, 4, 10]);
    // Right of the long arm and below the short one.
    assert_eq!(far(13, 14), [-3, 14, 13, -4]);
}

#[test]
fn a_connector_in_a_notch_opens_the_edge() {
    let text = new_board().doc.write(Default::default());
    // The edge around the plug, open towards the outside.
    let notch = r#"(fp_line (start -3 3) (end -3 -1) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))
        (fp_line (start -3 -1) (end 3 -1) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))
        (fp_line (start 3 -1) (end 3 3) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))
        (fp_text user "PCB Edge""#;
    let mut board = Board::parse(text.replacen(r#"(fp_text user "PCB Edge""#, notch, 1)).unwrap();
    let best = arrange(&board, Roles::of(&board), &Options::default(), &|_| true).remove(0);
    board.edit("Place", |e| best.apply(e)).unwrap();
    let closed = ecad_shape::closed::board_area(&board, 10_000);
    assert!(closed.is_good);
    let (w, h) = best.outline.unwrap().size();
    let missing = (w * h) as f64 - closed.area.area().abs();
    assert!((missing / 1e12 - 24.0).abs() < 0.1, "{missing}");
}

#[test]
fn names_stand_beside_their_parts() {
    let mut board = board();
    let best = arrange(&board, Roles::of(&board), &Options::default(), &|_| true).remove(0);
    board.edit("Place", |e| best.apply(e)).unwrap();
    let mut boxes: Vec<Rect> = Vec::new();
    for f in &board.footprints {
        let pads: Vec<Rect> = f.pads.iter().map(|p| Rect::of([p.position]).grown(MM / 4)).collect();
        let t = f.texts.iter().find(|t| t.field.as_deref() == Some("Reference")).unwrap();
        if ["J1", "R9"].contains(&t.text.as_str()) {
            continue;
        }
        assert!([0.0, 90.0].contains(&t.angle.normalized().0), "{} {:?}", t.text, t.angle);
        let ink = ecad_shape::item::text(t, &t.text, 10_000).bounds();
        assert!(!pads.iter().any(|p| p.touches(&ink)), "{} is on a pad", t.text);
        let room = pads.iter().fold(Rect::EMPTY, |a, b| a.union(*b));
        assert!(room.grown(5 * MM / 2).touches(&ink), "{} is too far away", t.text);
        assert!(!boxes.iter().any(|b| b.touches(&ink)), "{} is on another name", t.text);
        boxes.push(ink);
    }
    // They were found once, so there is nothing left to do.
    let all = board.footprints.iter().map(|f| f.node).collect();
    let again = labels::labels(&board, &all);
    assert!(again.len() < 5, "{again:?}");
}

#[test]
fn layouts_are_judged_by_their_tracks() {
    let board = board();
    let found = arrange(&board, Roles::of(&board), &Options::default(), &|_| true);
    let count = found.len();
    let compute = ecad_compute::Compute::new(Default::default());
    let watch = ecad_compute::Watch::default();
    let all = try_out(&board, found, &compute, &watch).unwrap();
    assert_eq!(all.len(), count);
    let (done, total) = watch.progress();
    assert!(total > 0 && done <= total, "{done} of {total}");
    for pair in all.windows(2) {
        assert!(pair[0].left() <= pair[1].left());
    }
    let best = &all[0];
    assert!(best.routed.open.is_empty(), "{:?}", best.routed.open);
    let finished = best.finished().unwrap();
    assert_eq!(finished.tracks.len(), best.placed().tracks.len() + best.routed.copper.tracks.len());
    // The board that was given stays as it was.
    let place = |b: &Board| b.footprints.iter().map(|f| f.pads[0].position).collect::<Vec<_>>();
    assert_ne!(place(&finished), place(&board));
}

/// Three times the same sheet, each with a chip, its capacitor, a resistor and two knobs, and a
/// connector that all of them lead to.
fn channels() -> Board {
    let mut text = String::from(
        r#"(kicad_pcb (version 20250114) (generator "test") (general (thickness 1.6)) (paper "A4")
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (31 "F.CrtYd" user "F.Courtyard")
        (35 "F.Fab" user) (25 "Edge.Cuts" user)) (net 0 "")
        (gr_rect (start 0 0) (end 80 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#,
    );
    let mut part = |name: &str, value: &str, path: &str, (w, h): (f64, f64), nets: &[String]| {
        let pads: String = nets.iter().enumerate().map(|(i, net)| format!(
            r#"(pad "{}" thru_hole circle (at {} 0) (size 1.2 1.2) (drill 0.7) (layers "*.Cu") (net "{net}"))"#,
            i + 1, (i as f64 - (nets.len() - 1) as f64 / 2.0) * 2.0,
        )).collect();
        text += &format!(
            r#"(footprint "test:{value}" (layer "F.Cu") (at 90 10) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "{value}" (at 0 0) (layer "F.Fab")) (path "{path}")
            (fp_rect (start -{w} -{h}) (end {w} {h}) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")) {pads})"#
        );
    };
    let net = |c: usize, n: &str| format!("/CH{c}/{n}");
    for c in 1..=3 {
        let (sheet, gnd, vcc) = (format!("/sheet-{c}"), "GND".to_owned(), "VCC".to_owned());
        let at = |symbol: &str| format!("{sheet}/{symbol}");
        part(&format!("U{c}"), "LM358", &at("u"), (5.0, 3.0), &[net(c, "a"), net(c, "b"), gnd.clone(), vcc.clone()]);
        part(&format!("C{c}"), "100n", &at("c"), (2.0, 1.0), &[vcc.clone(), gnd.clone()]);
        part(&format!("R{c}"), "10k", &at("r"), (2.0, 1.0), &[net(c, "a"), net(c, "x")]);
        part(&format!("RV{}", 2 * c), "knob", &at("v"), (5.0, 5.0), &[net(c, "x"), net(c, "b"), gnd.clone()]);
        part(&format!("RV{}", 2 * c + 1), "knob", &at("w"), (5.0, 5.0), &[net(c, "b"), net(c, "out"), gnd]);
    }
    part("J1", "plug", "/j", (6.0, 2.0), &[net(1, "out"), net(2, "out"), net(3, "out"), "GND".into(), "VCC".into()]);
    Board::parse(text + ")").unwrap()
}

#[test]
fn channels_look_alike() {
    let mut board = channels();
    let options = Options { count: 1, ..Options::default() };
    let best = arrange(&board, Roles::of(&board), &options, &|_| true).remove(0);
    assert!(best.no_room.is_empty());
    board.edit("Place", |e| best.apply(e)).unwrap();
    let at = |name: &str| {
        let f = board.footprint(name).unwrap();
        (f.transform.translate, f.transform.rotate.normalized())
    };
    let names = |c: usize| [format!("U{c}"), format!("C{c}"), format!("R{c}"), format!("RV{}", 2 * c), format!("RV{}", 2 * c + 1)];
    let mut apart = Vec::new();
    for c in 2..=3 {
        let by: Vec<_> = names(1).iter().zip(&names(c)).map(|(a, b)| {
            assert_eq!(at(a).1, at(b).1, "{b} is turned another way than {a}");
            at(b).0 - at(a).0
        }).collect();
        assert!(by.iter().all(|b| *b == by[0]), "channel {c}: {by:?}");
        apart.push(by[0]);
    }
    // They stand in a row or a column, or in an angle.
    let in_line = |p: &ecad_geom::Pt| p.x == 0 || p.y == 0;
    let last = apart[1] - apart[0];
    assert!([apart[0], apart[1], last].iter().filter(|p| in_line(p)).count() >= 2, "{apart:?}");
}

#[test]
fn circuits_on_one_page_repeat_too() {
    // The same board, but each symbol is drawn on its own.
    let mut text = channels().doc.write(Default::default());
    for c in 1..=3 {
        for kind in ["u", "c", "r", "v", "w"] {
            text = text.replace(&format!("(path \"/sheet-{c}/{kind}\")"), &format!("(path \"/{kind}{c}\")"));
        }
    }
    assert!(!text.contains("sheet-1"));
    let mut board = Board::parse(text).unwrap();
    let roles = Roles::of(&board);
    let problem = Problem::new(&board, roles.clone(), &Options { move_connectors: true, ..Options::default() });
    let teams = &problem.alike.teams;
    assert_eq!(teams.len(), 1, "{teams:?}");
    assert_eq!(teams[0].channels.len(), 3, "{teams:?}");
    let mut names: Vec<&str> = teams[0].channels[1].iter().map(|&i| problem.parts[i as usize].reference.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["C2", "R2", "RV4", "RV5", "U2"]);

    let best = arrange(&board, roles, &Options { count: 1, move_connectors: true, ..Options::default() }, &|_| true).remove(0);
    assert!(best.no_room.is_empty());
    board.edit("Place", |e| best.apply(e)).unwrap();
    // Seen from its chip, each part is at the same place, however the channel is turned.
    let seen = |chip: &str, part: &str| {
        let at = |name: &str| board.footprint(name).unwrap().transform;
        (at(chip).invert(at(part).translate), (at(part).rotate - at(chip).rotate).normalized())
    };
    for c in 2..=3 {
        for (kind, one, other) in [("C", 1, c), ("R", 1, c), ("RV", 2, 2 * c), ("RV", 3, 2 * c + 1)] {
            let (a, b) = (seen("U1", &format!("{kind}{one}")), seen(&format!("U{c}"), &format!("{kind}{other}")));
            assert_eq!(a, b, "{kind}{other}");
        }
    }
}

/// A connector with two rows of pins along x at `rows`, drawn with `lines` and a courtyard around the pins.
fn socket(lib: &str, name: &str, at: &str, rows: [f64; 2], pins: usize, lines: &[[f64; 4]]) -> String {
    let half = (pins / 2 - 1) as f64 * 0.4;
    let pads: String = (0..pins).map(|i| {
        let (x, y) = (-half + (i % (pins / 2)) as f64 * 0.8, rows[i / (pins / 2)]);
        format!(r#"(pad "{}" smd rect (at {x} {y}) (size 0.5 1) (layers "F.Cu") (net "{name}{i}"))"#, i + 1)
    }).collect();
    let lines: String = lines.iter().map(|[a, b, c, d]| {
        format!(r#"(fp_line (start {a} {b}) (end {c} {d}) (stroke (width 0.1) (type solid)) (layer "F.SilkS"))"#)
    }).collect();
    let (x, y0, y1) = (half + 1.0, rows[0].min(rows[1]) - 1.0, rows[0].max(rows[1]) + 1.0);
    format!(
        r#"(footprint "{lib}" (layer "F.Cu") (at {at}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS")) {lines} {pads}
        (fp_rect (start -{x} {y0}) (end {x} {y1}) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")))"#
    )
}

fn board_of(parts: &[String]) -> Board {
    Board::parse(format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {})"#,
        parts.concat()
    )).unwrap()
}

#[test]
fn two_connectors_of_one_module_stay_together() {
    let module = [[-20.0, -20.0, 20.0, -20.0], [20.0, -20.0, 20.0, 20.0], [20.0, 20.0, -20.0, 20.0], [-20.0, 20.0, -20.0, -20.0]];
    let mut parts = vec![
        socket("Modules:Conn_Left", "J1", "50 50", [-15.0, -12.0], 40, &module),
        socket("Modules:Conn_Right", "J2", "50 50.5 90", [12.0, 15.0], 40, &module),
    ];
    // Without a drawing in common they are only two connectors.
    parts.push(socket("Modules:Conn_Other", "J3", "50 50", [-1.5, 1.5], 10, &[]));
    let mut b = board_of(&parts);
    let roles = Roles::of(&b);
    let best = arrange(&b, roles, &Options::default(), &|_| true).swap_remove(0);
    assert!(best.no_room.is_empty(), "{:?}", best.no_room);
    b.edit("Place", |e| best.apply(e)).unwrap();
    assert_eq!(place(&b, "J1"), place(&b, "J2"));
    assert_ne!(place(&b, "J1").0, place(&b, "J3").0);
    let area = Rect::of(b.shapes.iter().flat_map(|s| match s.geometry {
        ecad_geom::Geometry::Rect { a, b, .. } => [a, b],
        _ => panic!("{:?}", s.geometry),
    }));
    let at = place(&b, "J1").0;
    assert!(area.contains(at - pt(20 * MM, 20 * MM)) && area.contains(at + pt(20 * MM, 20 * MM)), "the module lies over the board");
}

#[test]
fn a_connector_goes_into_its_cage() {
    // Open to the right in its own drawing, which is three quarter turns from where pin 1 of the connector looks.
    let line = |a: f64, b: f64, c: f64, d: f64| {
        format!(r#"(fp_line (start {a} {b}) (end {c} {d}) (stroke (width 0.1) (type solid)) (layer "F.Fab"))"#)
    };
    let pad = |x: f64, y: f64| format!(r#"(pad "" thru_hole circle (at {x} {y}) (size 1.4 1.4) (drill 1) (layers "*.Cu") (net "GND"))"#);
    let cage = format!(
        r#"(footprint "Conn:SFP_Cage" (layer "F.Cu") (at 80 80) (property "Reference" "J5" (at 0 0) (layer "F.SilkS")) {} {})"#,
        [line(-10.0, -8.0, 38.0, -8.0), line(38.0, -8.0, 38.0, 8.0), line(38.0, 8.0, -10.0, 8.0), line(-10.0, 8.0, -10.0, -8.0)].concat(),
        [pad(-6.0, -7.0), pad(-6.0, 7.0), pad(10.0, -7.0), pad(10.0, 7.0), pad(20.0, -7.0), pad(20.0, 7.0)].concat(),
    );
    let mut b = board_of(&[cage, socket("Conn:SFP_1x20", "J6", "80 81", [-4.1, 4.1], 20, &[]), socket("Conn:Header", "J7", "80 79", [-1.5, 1.5], 10, &[])]);
    let roles = Roles::of(&b);
    let best = arrange(&b, roles, &Options::default(), &|_| true).swap_remove(0);
    b.edit("Place", |e| best.apply(e)).unwrap();
    let (cage, inner) = (place(&b, "J5"), place(&b, "J6"));
    assert_eq!(cage.0, inner.0);
    // Pin 1 looks up in the connector's own drawing.
    assert_eq!((inner.1 + 90.0 - cage.1).rem_euclid(360.0), 0.0, "{cage:?} {inner:?}");
}

/// A chip with 10 by 10 balls whose supply comes in at its middle, and six capacitors for it.
fn ball_grid(layers: &str) -> Board {
    let pad = |number: String, x: f64, y: f64, size: f64, net: &str| {
        format!(r#"(pad "{number}" smd rect (at {x} {y}) (size {size} {size}) (layers "F.Cu") (net "{net}"))"#)
    };
    let part = |lib: &str, name: &str, value: &str, at: &str, half: f64, pads: &str| format!(
        r#"(footprint "{lib}" (layer "F.Cu") (at {at}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS")) (property "Value" "{value}" (at 0 0) (layer "F.Fab"))
        (fp_rect (start -{half} -{half}) (end {half} {half}) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")) {pads})"#
    );
    let balls: String = (0..100).map(|i| {
        let (x, y) = (i % 10, i / 10);
        let net = match ((3..7).contains(&x) && (3..7).contains(&y), (x + y) % 2) {
            (true, 0) => "+1V0".into(),
            (true, _) => "GND".into(),
            _ => format!("S{}", i / 2),
        };
        pad(format!("{}{}", (b'A' + y as u8) as char, x + 1), f64::from(x) * 0.8 - 3.6, f64::from(y) * 0.8 - 3.6, 0.4, &net)
    }).collect();
    let two = [pad("1".into(), -0.5, 0.0, 0.5, "+1V0"), pad("2".into(), 0.5, 0.0, 0.5, "GND")].concat();
    let capacitors: String = (1..7).map(|i| part("Capacitor_SMD:C_0402", &format!("C{i}"), "100n", &format!("{i} 2"), 0.9, &two)).collect();
    let chip = part("Package_BGA:BGA-100", "U1", "FPGA", "20 15", 4.5, &balls);
    Board::parse(format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) {layers} (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 40 30) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts")) {chip}{capacitors})"#
    )).unwrap()
}

#[test]
fn capacitors_go_under_a_field_of_pins() {
    let count_under = |layers: &str| {
        let mut board = ball_grid(layers);
        let found = arrange(&board, Roles::of(&board), &Options { count: 1, effort: 0.5, ..Options::default() }, &|_| true);
        assert!(found[0].no_room.is_empty());
        board.edit("Place", |e| found[0].apply(e)).unwrap();
        let chip = board.footprints.iter().find(|f| f.reference() == "U1").unwrap();
        assert_eq!(chip.side, ecad_board::Layer::F_CU);
        board.footprints.iter().filter(|f| {
            let d = f.transform.translate - chip.transform.translate;
            f.side != chip.side && d.x.abs() < 4 * MM && d.y.abs() < 4 * MM
        }).count()
    };
    assert_eq!(count_under(r#"(4 "In1.Cu" signal) (6 "In2.Cu" signal)"#), 6);
    // With two layers the tracks from the pins need the room on the back.
    assert_eq!(count_under(""), 0);
}

#[test]
fn a_sensor_keeps_away_from_what_gets_hot() {
    let part = |lib: &str, name: &str, value: &str, at: &str, more: &str, pins: [(&str, &str); 2]| {
        let pads: String = pins.iter().enumerate().map(|(i, (net, function))| format!(
            r#"(pad "{}" smd rect (at {} 0) (size 1 1.5) (layers "F.Cu") (net "{net}") (pinfunction "{function}"))"#, i + 1, i as f64 * 3.0 - 1.5,
        )).collect();
        format!(
            r#"(footprint "{lib}" {more} (layer "F.Cu") (at {at}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS")) (property "Value" "{value}" (at 0 0) (layer "F.Fab"))
            (fp_rect (start -2.5 -1.5) (end 2.5 1.5) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")) {pads})"#
        )
    };
    let away = |value: &str, seed: u64| {
        let mut board = Board::parse(format!(
            r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
            (gr_rect (start 0 0) (end 60 40) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts")) {} {} {})"#,
            part("Connector_JST:Conn", "J1", "5V", "30 20", "(locked yes)", [("+5V", "+5V"), ("GND", "GND")]),
            part("Resistor_SMD:R_2512", "R1", value, "5 5", "", [("+5V", ""), ("GND", "")]),
            part("Package_TO_SOT_SMD:SOT-23", "U1", "TMP102", "6 6", "", [("+5V", "VCC"), ("GND", "GND")]),
        )).unwrap();
        let found = arrange(&board, Roles::of(&board), &Options { count: 1, seed, ..Options::default() }, &|_| true);
        let why = &found[0].moves.iter().find(|m| m.reference == "U1").unwrap().reason;
        assert_eq!(why.contains("away from R1"), value == "22", "{why}");
        board.edit("Place", |e| found[0].apply(e)).unwrap();
        place(&board, "R1").0.distance(place(&board, "U1").0) / f64::from(MM)
    };
    // 1.1 W, and nothing worth mentioning.
    let (hot, cold) = (away("22", 1), away("100k", 1));
    assert!(hot > 15.0 && hot > 2.0 * cold, "{hot} {cold}");
}

/// A board with parts of two pads in one heap, and whatever else is given.
fn heap(size: (f64, f64), outline: bool, parts: usize, more: &str) -> Board {
    let own: String = (1..=parts).map(|i| {
        let nets = [i, i + 1].map(|n| if n % 5 == 0 { "GND".into() } else { format!("S{n}") });
        let pad = |k: usize| format!(r#"(pad "{}" smd rect (at {} 0) (size 0.8 0.9) (layers "F.Cu") (net "{}"))"#, k + 1, k as f64 * 1.6 - 0.8, nets[k]);
        format!(
            r#"(footprint "Resistor_SMD:R_0603" (layer "F.Cu") (at -20 5) (property "Reference" "R{i}" (at 0 0) (layer "F.Fab")) (property "Value" "1k" (at 0 0) (layer "F.Fab"))
            (fp_rect (start -1.5 -0.75) (end 1.5 0.75) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")) {}{})"#, pad(0), pad(1),
        )
    }).collect();
    let edge = format!(r#"(gr_rect (start 0 0) (end {} {}) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#, size.0, size.1);
    Board::parse(format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {} {own}{more})"#,
        if outline { &edge } else { "" }
    )).unwrap()
}

fn placed(mut board: Board) -> (Board, Proposal) {
    let found = arrange(&board, Roles::of(&board), &Options { count: 1, effort: 0.5, ..Options::default() }, &|_| true).remove(0);
    board.edit("Place", |e| found.apply(e)).unwrap();
    (board, found)
}

#[test]
fn parts_go_to_both_sides_if_one_is_too_small() {
    let on_back = |size| {
        let (board, found) = placed(heap(size, true, 24, ""));
        assert!(found.no_room.is_empty(), "{size:?}: {} without room", found.no_room.len());
        board.footprints.iter().filter(|f| f.side == ecad_board::Layer::B_CU).count()
    };
    // They take 108 mm².
    assert!(on_back((11.0, 10.0)) > 4);
    assert_eq!(on_back((20.0, 15.0)), 0);
}

#[test]
fn a_footprint_may_draw_the_whole_board() {
    // Its connector is on the back.
    let module = r#"(footprint "Modules:Card" (locked yes) (layer "F.Cu") (at 15 10) (property "Reference" "U9" (at 0 0) (layer "F.Fab")) (property "Value" "Card" (at 0 0) (layer "F.Fab"))
        (fp_rect (start -15 -10) (end 15 10) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        (fp_rect (start -12 5) (end 12 9) (stroke (width 0.05) (type solid)) (fill no) (layer "B.CrtYd"))
        (pad "1" smd rect (at -10 7) (size 1 2) (layers "B.Cu") (net "S1")) (pad "2" smd rect (at 10 7) (size 1 2) (layers "B.Cu") (net "S2")))"#;
    let (board, found) = placed(heap((0.0, 0.0), false, 12, module));
    assert!(found.no_room.is_empty(), "{} without room", found.no_room.len());
    assert!(board.footprints.iter().all(|f| f.side == ecad_board::Layer::F_CU));
}

#[test]
fn radio_parts_go_under_their_shield() {
    let pad = |x: f64, y: f64| format!(r#"(pad "1" smd rect (at {x} {y}) (size 1 1) (layers "F.Cu") (net "GND"))"#);
    let along = [-9.0, -4.5, 0.0, 4.5, 9.0];
    let pads: String = along.iter().flat_map(|&v| [pad(v, -9.0), pad(v, 9.0)]).chain(along[1..4].iter().flat_map(|&v| [pad(-9.0, v), pad(9.0, v)])).collect();
    let yard = |half: f64| format!(r#"(fp_rect (start -{half} -{half}) (end {half} {half}) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))"#);
    let shield = format!(
        r#"(footprint "Own:BMI-20" (layer "F.Cu") (at -20 5) (property "Reference" "J5" (at 0 0) (layer "F.Fab")) (property "Value" "can" (at 0 0) (layer "F.Fab")) {}{}{pads})
        (footprint "Connector_JST:Conn" (layer "F.Cu") (at -20 5) (property "Reference" "J1" (at 0 0) (layer "F.Fab")) (property "Value" "x" (at 0 0) (layer "F.Fab")) {}
        (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu") (net "S1")) (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu") (net "GND")))"#,
        yard(9.75), yard(8.25), yard(2.0),
    );
    let (board, found) = placed(heap((40.0, 30.0), true, 12, &shield));
    assert!(found.no_room.is_empty());
    let middle = place(&board, "J5").0;
    let is_under = |name: &str| {
        let d = place(&board, name).0 - middle;
        d.x.abs().max(d.y.abs()) < 8 * MM
    };
    assert!((1..=12).all(|i| is_under(&format!("R{i}"))));
    assert!(!is_under("J1"));
}

#[test]
fn a_round_board_has_its_sockets_at_the_edge() {
    let mut board = new_board();
    let best = arrange(&board, Roles::of(&board), &Options { form: Form::Round, ..Options::default() }, &|_| true).remove(0);
    let outline = best.outline.unwrap();
    assert!(best.no_room.is_empty() && outline.form == Form::Round);
    board.edit("Place", |e| best.apply(e)).unwrap();
    let closed = ecad_shape::closed::board_area(&board, 10_000);
    assert!(closed.is_good && (closed.area.area().abs() / 1e12 / outline.area() - 1.0).abs() < 0.01);
    let (middle, radius) = (state::middle(&outline.bounds), outline.size().0 as f64 / 2e6);
    let f = board.footprints.iter().find(|f| f.reference() == "J1").unwrap();
    // The ends of its front are at the edge or a little inside, and the middle of it is no deeper.
    let from_middle = |x: i32| f.transform.apply(pt(x * MM, 3 * MM)).distance(middle) / 1e6;
    let ends = from_middle(-4).max(from_middle(4));
    assert!(ends <= radius + 0.1 && ends > radius - 1.0, "{ends} of {radius}");
}

#[test]
fn the_smallest_board_is_smaller_and_still_connected() {
    let board = heap((0.0, 0.0), false, 24, "");
    let (roles, compute) = (Roles::of(&board), ecad_compute::Compute::new(Default::default()));
    let options = Options { room: 1.5, ..Options::default() };
    let try_it = |options: &Options, below| {
        smallest(&board, &roles, options, below, &compute, &Default::default(), &|_| Ok(())).unwrap()
    };
    let one_side = try_it(&options, None).unwrap();
    assert_eq!(one_side.left(), 0);
    // The parts take 108 mm².
    let area = one_side.proposal.outline.unwrap().area();
    assert!((108.0..150.0).contains(&area), "{area}");
    let both = try_it(&Options { both_sides: true, ..options.clone() }, Some(area)).unwrap();
    let both = both.proposal.outline.unwrap().area();
    assert!(both < 0.8 * area, "{both}");
    assert!(try_it(&options, Some(100.0)).is_none());
}

#[test]
fn says_how_much_larger_a_board_has_to_be() {
    let fit = |w: f64, h: f64| {
        let board = heap((w, h), true, 24, "");
        fit(&board, &Roles::of(&board), &Options::default(), &|_| true).unwrap()
    };
    assert!(fit(20.0, 15.0).is_good());
    let small = fit(8.0, 6.0);
    // 108 mm² on both sides of 48.
    assert!(!small.is_good() && !small.both_sides);
    assert!(small.larger.is_some_and(|l| (1.05..1.8).contains(&l)), "{small:?}");
    assert!(small.text().contains("longer and wider"), "{}", small.text());
}

#[test]
fn names_without_room_get_small_or_go() {
    // Two rows of pads close to each other with long names, and nothing free around them.
    let part = |i: i32, name: &str| format!(
        r#"(footprint "Resistor_SMD:R_0402" (layer "F.Cu") (at {} {}) (property "Reference" "{name}" (at 0 0 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15)))) (property "Value" "1k" (at 0 0) (layer "F.Fab"))
        (pad "1" smd rect (at -0.5 0) (size 0.9 0.9) (layers "F.Cu") (net "A")) (pad "2" smd rect (at 0.5 0) (size 0.9 0.9) (layers "F.Cu") (net "B")))"#,
        1.0 + 2.0 * f64::from(i % 5), 0.6 + 1.1 * f64::from(i / 5),
    );
    let of = |parts: i32, size: (f64, f64)| {
        let parts: String = (0..parts).map(|i| part(i, &format!("R{}", 100 + i))).collect();
        let mut board = Board::parse(format!(
            r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
            (gr_rect (start 0 0) (end {} {}) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts")) {parts})"#, size.0, size.1
        )).unwrap();
        let all = board.footprints.iter().map(|f| f.node).collect();
        let found = labels::labels(&board, &all);
        board.edit("Names", |e| labels::apply(&found, e)).unwrap();
        let names = board.footprints.iter().map(|f| f.texts.iter().find(|t| t.field.as_deref() == Some("Reference")).unwrap());
        names.map(|t| (t.visible, t.size.y)).collect::<Vec<_>>()
    };
    assert_eq!(of(1, (20.0, 20.0)), [(true, MM)]);
    let crowded = of(25, (10.0, 5.6));
    assert!(crowded.iter().filter(|n| !n.0).count() > 15, "{crowded:?}");
}

/// The same board with a field for some of its parts.
fn with_fields(board: &Board, fields: &[(&str, &str, &str)]) -> Board {
    let mut text = board.doc.write(Default::default());
    for (part, name, value) in fields {
        let at = text.find(&format!(r#"(property "Reference" "{part}""#)).unwrap();
        text.insert_str(at, &format!(r#"(property "{name}" "{value}" (at 0 0) (layer "F.Fab") (hide yes)) "#));
    }
    Board::parse(text).unwrap()
}

#[test]
fn parts_go_where_a_person_wants_them() {
    let board = with_fields(&new_board(), &[
        ("J1", wish::FIELD, "bottom edge 14"),
        ("J2", wish::FIELD, "left edge"),
        ("U1", wish::FIELD, "right"),
        ("R1", wish::FIELD, "at 12 8 turned 90, back"),
        ("H0", wish::FIELD, "middle"),
    ]);
    for form in [Form::Rectangle, Form::Round] {
        let (mut board, options) = (board.clone(), Options { form, count: 1, room: 3.0, ..Options::default() });
        let best = arrange(&board, Roles::of(&board), &options, &|_| true).remove(0);
        assert!(best.no_room.is_empty(), "{form:?}");
        let why = &best.moves.iter().find(|m| m.reference == "R1").unwrap().reason;
        assert_eq!(why, "where it is wanted: at 12 8 back turned 90");
        board.edit("Place", |e| best.apply(e)).unwrap();
        assert_eq!(broken(&board), [], "{form:?}");
        let edge = best.outline.unwrap().bounds;
        assert_eq!(place(&board, "R1"), (edge.min + pt(12 * MM, 8 * MM), 90.0));
        let r = board.footprints.iter().find(|f| f.reference() == "R1").unwrap();
        assert_eq!(r.side, ecad_board::Layer::B_CU);
        // Its opening looks down and to the left.
        assert_eq!(place(&board, "J1").1, 0.0);
        assert_eq!(place(&board, "J2").1, 270.0);
        if form == Form::Rectangle {
            assert_eq!(place(&board, "J1").0.x, edge.min.x + 14 * MM);
        }
    }
}

/// Every part says that it is to stay where it is, and all are placed anew.
#[test]
fn parts_stay_where_a_person_keeps_them() {
    let options = Options { count: 1, room: 3.0, ..Options::default() };
    let mut first = with_fields(&new_board(), &[("R1", wish::FIELD, "back turned 90 at 12 8")]);
    let best = arrange(&first, Roles::of(&first), &options, &|_| true).remove(0);
    first.edit("Place", |e| best.apply(e)).unwrap();
    let here = Here::of(&first).unwrap();
    let wishes: Vec<Wish> = first.footprints.iter().map(|f| here.wish(f)).collect();
    let of = |name: &str| wishes[first.footprints.iter().position(|f| f.reference() == name).unwrap()].to_string();
    assert_eq!(of("R1"), "at 12 8 back turned 90");
    assert!(of("J1").contains(" edge "), "{}", of("J1"));
    let mut again = first.clone();
    again.edit("Keep", |e| {
        let all: Vec<_> = e.board().footprints.iter().map(|f| f.node).collect();
        all.iter().zip(&wishes).try_for_each(|(n, w)| e.set_field(*n, wish::FIELD, &w.to_string()))
    }).unwrap();
    assert_eq!(broken(&again), []);
    // Moved away, they find back.
    again.edit("Move", |e| {
        let all: Vec<_> = e.board().footprints.iter().map(|f| f.node).collect();
        all.iter().enumerate().try_for_each(|(i, n)| e.translate(&[*n], pt(i as i32 * MM, MM)))
    }).unwrap();
    let best = arrange(&again, Roles::of(&again), &Options { count: 1, ..Options::default() }, &|_| true).remove(0);
    again.edit("Place", |e| best.apply(e)).unwrap();
    for (a, b) in first.footprints.iter().zip(&again.footprints) {
        let away = a.transform.translate.distance(b.transform.translate);
        assert!(away < 2_000.0 && a.side == b.side, "{}: {} became {}", a.reference(), here.wish(a), here.wish(b));
        assert_eq!(a.transform.rotate.normalized(), b.transform.rotate.normalized(), "{}", a.reference());
    }
}

/// A place that was named exactly counts, also if something is there. Then that is said.
#[test]
fn says_what_is_in_the_way_of_a_named_place() {
    let plain = board();
    let here = Here::of(&plain).unwrap();
    let chip = plain.footprints.iter().find(|f| f.reference() == "U1").unwrap();
    let wish = here.wish(chip).to_string();
    let board = with_fields(&plain, &[("C1", wish::FIELD, &wish)]);
    let node = board.footprints.iter().find(|f| f.reference() == "C1").unwrap().node;
    let options = Options { only: Some(HashSet::from([node])), ..Options::default() };
    let found = arrange(&board, Roles::of(&board), &options, &|_| true);
    assert_eq!(found[0].on_others, [node], "{wish}");
    assert!(found[0].no_room.is_empty());
}

#[test]
fn says_what_is_not_as_wanted() {
    let mut board = with_fields(&board(), &[
        ("J1", wish::FIELD, "left"), ("U1", wish::FIELD, "somewhere"), ("C1", wish::FIELD, "back"), ("C2", wish::FIELD, "at 90 5"),
    ]);
    let texts = |b: &Board| broken(b).into_iter().map(|b| b.text).collect::<Vec<_>>();
    let before = texts(&board);
    assert_eq!(before.len(), 4, "{before:?}");
    let found = arrange(&board, Roles::of(&board), &Options { count: 1, ..Options::default() }, &|_| true);
    board.edit("Place", |e| found[0].apply(e)).unwrap();
    let after = texts(&board);
    let [a, b] = &after[..] else { panic!("{after:?}") };
    assert!(after.iter().any(|t| t.starts_with("The field Placement of U1 says \"somewhere\"")), "{a}");
    assert!(after.iter().any(|t| t.starts_with("C2 is off the board")), "{b}");
}

#[test]
fn tall_parts_keep_out_of_low_places() {
    let area = r#"(zone (net 0) (net_name "") (layer "F.Cu") (name "max 3 mm") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25)
        (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed)) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5))
        (polygon (pts (xy 0 0) (xy 14 0) (xy 14 20) (xy 0 20))))"#;
    let tall: Vec<String> = (1..=6).map(|i| format!("R{i}")).collect();
    let fields: Vec<(&str, &str, &str)> = tall.iter().map(|r| (r.as_str(), "Height", "8")).collect();
    let board = with_fields(&heap((24.0, 20.0), true, 24, area), &fields);
    let (mut board, found) = placed(board);
    assert!(found.no_room.is_empty());
    let is_low = |b: &Board, name: &str| place(b, name).0.x < 15 * MM;
    assert!(tall.iter().all(|r| !is_low(&board, r)));
    assert!((7..=24).any(|i| is_low(&board, &format!("R{i}"))));
    assert_eq!(broken(&board), []);
    let (node, at) = (node(&board, "R1"), place(&board, "R1").0);
    board.edit("Move", |e| e.translate(&[node], pt(5 * MM - at.x, 0))).unwrap();
    assert_eq!(broken(&board)[0].text, "R1 is 8.0 mm tall, but only 3 mm are free on the front in that area");
}

#[test]
fn what_is_too_tall_for_a_side_goes_to_the_other() {
    let folder = std::env::temp_dir().join(format!("ecad-tall-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("b.kicad_pro"), r#"{"text_variables": {"MAX_HEIGHT_FRONT": "2 mm"}}"#).unwrap();
    let text = with_fields(&heap((24.0, 20.0), true, 12, ""), &[("R3", "Height", "5 mm")]).doc.write(Default::default());
    std::fs::write(folder.join("b.kicad_pcb"), text).unwrap();
    let (board, found) = placed(Board::open(&folder.join("b.kicad_pcb")).unwrap());
    let on_back = board.footprints.iter().filter(|f| f.side == ecad_board::Layer::B_CU);
    assert_eq!(on_back.map(|f| f.reference()).collect::<Vec<_>>(), ["R3"]);
    assert_eq!(broken(&board), []);
    let why = &found.moves.iter().find(|m| m.reference == "R3").unwrap().reason;
    assert!(why.starts_with("on the back as the front has room for only 2 mm, near R"), "{why}");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The parts of a small new board, with some more things on it.
fn few(more: &str) -> Board {
    let part = |name: &str, at: &str, nets: [&str; 2]| format!(
        r#"(footprint "Resistor_SMD:R_0603" (layer "F.Cu") (at {at}) (property "Reference" "{name}" (at 0 -1.5) (layer "F.SilkS"))
        (fp_rect (start -1.5 -0.7) (end 1.5 0.7) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
        (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu") (net "{}"))
        (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu") (net "{}")))"#, nets[0], nets[1],
    );
    let text = [part("R1", "10 10", ["A", "B"]), part("R2", "20 10", ["B", "C"]), part("R3", "30 10", ["C", "A"]), more.to_owned()];
    Board::parse(format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {})"#,
        text.concat()
    )).unwrap()
}

#[test]
fn a_new_board_ends_near_its_parts() {
    let hole = r#"(footprint "MountingHole:MountingHole_2.2mm_M2" (layer "F.Cu") (at 0 0) (property "Reference" "H1" (at 0 0) (layer "F.Fab"))
        (pad "" np_thru_hole circle (at 0 0) (size 2.2 2.2) (drill 2.2) (layers "*.Cu" "*.Mask")))"#;
    for (more, form, most) in [("", Form::Rectangle, 50.0), ("", Form::Round, 65.0), (hole, Form::Rectangle, 110.0)] {
        let board = few(more);
        let options = Options { form, effort: 0.2, count: 1, ..Options::default() };
        let found = arrange(&board, Roles::of(&board), &options, &|_| true);
        let outline = found[0].outline.unwrap();
        assert!(outline.area() <= most, "{form:?} {} mm²", outline.area());
        let mut done = board.clone();
        done.edit("Place parts", |e| found[0].apply(e)).unwrap();
        // Nothing reaches the edge, and a hole went along with its corner. Around it, room is short.
        let gap = if more.is_empty() { MM / 2 } else { MM / 4 };
        let area = outline.polygon();
        for p in done.footprints.iter().flat_map(|f| &f.pads) {
            let half = i32::max(p.stack.on(Layer::F_CU).size.x, p.stack.on(Layer::F_CU).size.y) / 2 + gap;
            for corner in [pt(-half, -half), pt(half, -half), pt(half, half), pt(-half, half)] {
                let corner = if form == Form::Round { pt(corner.x * 7 / 10, corner.y * 7 / 10) } else { corner };
                assert!(area.contains(p.position + corner), "{form:?} {:?} in {:?}", p.position, outline.bounds);
            }
        }
    }
}

#[test]
fn logos_get_a_free_place() {
    let logo = |name: &str, more: &str| format!(
        r#"(footprint "Symbol:LOGO" (layer "F.Cu") (at 100 100) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS") (hide yes)) {more}
        (fp_circle (center 0 0) (end 1 0) (stroke (width 0.1) (type solid)) (fill no) (layer "F.SilkS")))"#
    );
    let edge = r#"(gr_rect (start 5 5) (end 35 15) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))"#;
    let wanted = r#"(property "Placement" "at 26 7" (at 0 0) (layer "F.Fab") (hide yes))"#;
    let huge = r#"(footprint "Symbol:LOGO" (layer "F.Cu") (at 100 100) (property "Reference" "LOGO9" (at 0 0) (layer "F.SilkS") (hide yes))
        (fp_circle (center 0 0) (end 9 0) (stroke (width 0.1) (type solid)) (fill no) (layer "F.SilkS")))"#;
    let mut board = few(&[edge, &logo("LOGO1", ""), &logo("LOGO2", ""), &logo("LOGO3", wanted), huge].concat());
    let all = board.footprints.iter().map(|f| f.node).collect();
    let left = place_art(&mut board, &all).unwrap();
    assert_eq!(left, [node(&board, "LOGO9")]);
    assert_eq!(place(&board, "LOGO3").0, pt(31 * MM, 12 * MM));
    assert_eq!(place(&board, "LOGO9").0, pt(100 * MM, 100 * MM));
    assert_eq!(place(&board, "R1").0, pt(10 * MM, 10 * MM));
    let [a, b] = ["LOGO1", "LOGO2"].map(|n| place(&board, n).0);
    // Side by side, on the board and beside the parts.
    assert!((2 * MM..4 * MM).contains(&(a.distance(b) as i32)), "{a:?} {b:?}");
    for at in [a, b] {
        assert!((6 * MM..34 * MM).contains(&at.x) && (6 * MM..14 * MM).contains(&at.y), "{at:?}");
        assert!(["R1", "R2", "R3", "LOGO3"].iter().all(|n| place(&board, n).0.distance(at) > 1.9 * f64::from(MM)), "{at:?}");
    }
}
