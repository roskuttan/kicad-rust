//! A small project on its way from the first part to a board that is ready to check.

use ecad_board::Board;
use ecad_guide::{Act, Change, Level, Path, Stage, State, course};
use ecad_schematic::{Design, Nets, Page};

const SYMBOLS: &str = r##"
(symbol "Device:R" (property "Reference" "R" (at 0 0 0)) (property "Value" "R" (at 0 0 0))
  (symbol "R_1_1"
    (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
    (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))))
(symbol "Device:LED" (property "Reference" "D" (at 0 0 0)) (property "Value" "LED" (at 0 0 0))
  (symbol "LED_1_1"
    (pin passive line (at -3.81 0 0) (length 2.54) (name "K") (number "1"))
    (pin passive line (at 3.81 0 180) (length 2.54) (name "A") (number "2"))))
(symbol "Test:Chip" (property "Reference" "U" (at 0 0 0))
  (symbol "Chip_1_1" (pin power_in line (at 0 0 0) (length 0) (name "VCC") (number "1"))))
(symbol "power:+BATT" (power) (property "Reference" "#PWR" (at 0 0 0)) (property "Value" "+BATT" (at 0 0 0))
  (symbol "+BATT_1_1" (pin power_in line (at 0 0 90) (length 0) (hide yes) (name "+BATT") (number "1"))))
(symbol "power:PWR_FLAG" (power) (property "Reference" "#FLG" (at 0 0 0)) (property "Value" "PWR_FLAG" (at 0 0 0))
  (symbol "PWR_FLAG_1_1" (pin power_out line (at 0 0 90) (length 0) (name "") (number "1"))))
(symbol "Connector:Conn_01x02_Pin" (property "Reference" "J" (at 0 0 0))
  (symbol "Conn_01x02_Pin_1_1"
    (pin passive line (at 5.08 0 180) (length 3.81) (name "Pin_1") (number "1"))
    (pin passive line (at 5.08 -2.54 180) (length 3.81) (name "Pin_2") (number "2"))))
"##;

/// A part whose pin 1 is at a place in millimetres.
fn part(id: &str, name: &str, value: &str, at: (f64, f64), footprint: &str) -> String {
    format!(
        r#"(symbol (lib_id "{id}") (at {} {} 0) (unit 1) (uuid "{name}")
  (property "Reference" "{name}" (at 0 0 0)) (property "Value" "{value}" (at 0 0 0))
  (property "Footprint" "{footprint}" (at 0 0 0))
  (instances (project "t" (path "/top" (reference "{name}") (unit 1)))))"#,
        at.0, at.1
    )
}

fn wire(points: [(f64, f64); 2]) -> String {
    let [a, b] = points;
    format!("(wire (pts (xy {} {}) (xy {} {})))", a.0, a.1, b.0, b.1)
}

fn design(items: &[String]) -> Design {
    let text = format!(
        "(kicad_sch (version 20231120) (generator \"t\") (uuid \"top\") (paper \"A4\")
         (lib_symbols {SYMBOLS}) {} (sheet_instances (path \"/\" (page \"1\"))))",
        items.join("\n")
    );
    Design::new("t.kicad_sch".as_ref(), Page::parse(text).unwrap())
}

const CONNECTOR: &str = "Connector:Conn_01x02_Pin";

/// Pins: J1 at 45.08/50 and 45.08/52.54, R1 at 60/46.19 and 60/53.81, D1 at 76.19/50 (K) and
/// 83.81/50 (A).
fn parts(footprint: &str) -> Vec<String> {
    vec![
        part(CONNECTOR, "J1", "5V", (40.0, 50.0), footprint),
        part("Device:R", "R1", "330", (60.0, 50.0), footprint),
        part("Device:LED", "D1", "red", (80.0, 50.0), footprint),
    ]
}

fn wires() -> Vec<String> {
    vec![
        wire([(45.08, 50.0), (60.0, 46.19)]),
        wire([(60.0, 53.81), (83.81, 50.0)]),
        wire([(76.19, 50.0), (45.08, 52.54)]),
    ]
}

fn path(design: &Design, board: Option<&Board>) -> Path {
    Path::of(Some((design, &Nets::new(design))), board)
}

#[test]
fn an_empty_project_starts_with_a_part() {
    let p = path(&design(&[]), None);
    assert_eq!((p.stage(), p.next().unwrap().act), (Some(Stage::Schematic), Act::PlacePart));
    assert_eq!(p.step(Stage::Parts).state, State::Ahead);
}

#[test]
fn open_pins_are_told_and_can_be_marked_with_one_click() {
    let mut d = design(&parts(""));
    let p = path(&d, None);
    let step = p.step(Stage::Schematic);
    assert_eq!((step.done, step.total, step.note()), (0, 6, "6 pins open".into()));
    let tip = step.tips.iter().find(|t| t.title == "Pin 1 (K) of D1 is open").unwrap();
    let Some(Change::Page(page, change)) = tip.fix.as_ref().map(|f| f.change.clone()) else {
        panic!("{tip:?}")
    };
    d.edit(page, "Mark as unused", |e| change(e)).unwrap();
    assert_eq!(path(&d, None).step(Stage::Schematic).done, 1);
}

#[test]
fn two_parts_of_one_name_and_missing_values_are_told() {
    let twice = |value| part("Device:R", "R1", value, (60.0, 50.0), "");
    let other = part("Device:R", "R1", "R", (90.0, 50.0), "");
    let d = design(&[twice("330"), other]);
    let p = path(&d, None);
    let tips = &p.step(Stage::Schematic).tips;
    let has = |key| tips.iter().any(|t| t.key == key);
    assert!(has("same-reference") && has("no-value"), "{tips:?}");
}

#[test]
fn a_course_follows_the_design() {
    let light = course("light").unwrap();
    let done = |items: &[String]| {
        let d = design(items);
        let nets = Nets::new(&d);
        let p = Path::of(Some((&d, &nets)), None);
        light.done(Some((&d, &nets)), &p)
    };
    assert!(done(&[]).iter().all(|d| !d));
    let mut all = parts("");
    assert_eq!(done(&all[1..2])[..3], [false, true, false]);
    assert_eq!(done(&all)[..6], [true, true, true, false, false, false]);
    all.push(wires()[0].clone());
    assert_eq!(done(&all)[3..6], [true, false, false]);
    all.extend_from_slice(&wires()[1..]);
    assert_eq!(done(&all)[..9], [true, true, true, true, true, true, true, true, false]);

    // The resistor may just as well be behind the LED.
    let mut other = parts("");
    other.push(wire([(45.08, 50.0), (83.81, 40.0)]));
    other.push(wire([(83.81, 40.0), (83.81, 50.0)]));
    other.push(wire([(76.19, 50.0), (60.0, 46.19)]));
    other.push(wire([(60.0, 53.81), (45.08, 52.54)]));
    assert!(done(&other)[..8].iter().all(|d| *d));

    // A wire that runs over the other pin of the LED closes no loop.
    let mut bridged = all;
    bridged.push(wire([(76.19, 50.0), (83.81, 50.0)]));
    assert_eq!(done(&bridged)[3..6], [true, true, false]);
    let p = path(&design(&bridged), None);
    let tips = &p.step(Stage::Schematic).tips;
    assert!(tips.iter().any(|t| t.title == "D1 is bridged"), "{tips:?}");
}

/// Three parts of two pads each, with the nets of the schematic.
fn board(places: [(f64, f64); 3], more: &str) -> Board {
    let nets = [
        ["Net-(J1-Pin_1)", "Net-(D1-K)"],
        ["Net-(J1-Pin_1)", "Net-(D1-A)"],
        ["Net-(D1-K)", "Net-(D1-A)"],
    ];
    let one = |(i, name): (usize, &str)| {
        let (x, y) = places[i];
        let pad = |n: usize| {
            let dx = if n == 0 { -1.0 } else { 1.0 };
            format!(
                r#"(pad "{}" smd rect (at {dx} 0) (size 1 1) (layers "F.Cu") (net "{}"))"#,
                n + 1,
                nets[i][n]
            )
        };
        format!(
            r#"(footprint "t:t" (layer "F.Cu") (uuid "f{name}") (at {x} {y}) (path "/{name}")
  (property "Reference" "{name}" (at 0 0 0) (layer "F.SilkS"))
  (fp_rect (start -2 -1) (end 2 1) (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd"))
  {} {})"#,
            pad(0),
            pad(1)
        )
    };
    let parts: Vec<String> = ["J1", "R1", "D1"].into_iter().enumerate().map(one).collect();
    let text = format!(
        r#"(kicad_pcb (version 20250101) (generator "t")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (31 "F.CrtYd" user))
  {} {more})"#,
        parts.join("\n")
    );
    Board::parse(text).unwrap()
}

const APART: [(f64, f64); 3] = [(10.0, 10.0), (20.0, 10.0), (30.0, 10.0)];

fn ready() -> Design {
    let mut all = parts("t:t");
    all.extend(wires());
    design(&all)
}

#[test]
fn a_board_gets_an_edge_and_tracks() {
    let d = ready();
    let mut b = board(APART, "");
    let p = path(&d, Some(&b));
    let states: Vec<State> = p.steps.iter().map(|s| s.state).collect();
    use State::*;
    assert_eq!(states, [Done, Done, Open, Open, Ahead, Ahead]);
    let edge = &p.step(Stage::Placement).tips[0];
    assert_eq!(edge.key, "no-edge");
    let Some(Change::Board(change)) = edge.fix.as_ref().map(|f| f.change.clone()) else {
        panic!("{edge:?}")
    };
    b.edit("Edge", |e| change(e)).unwrap();
    let p = path(&d, Some(&b));
    assert_eq!(p.step(Stage::Placement).state, Done, "{:?}", p.step(Stage::Placement));
    let tracks = p.step(Stage::Tracks);
    assert_eq!((tracks.done, tracks.total, tracks.note()), (0, 3, "3 to connect".into()));

    b.edit("Track", |e| {
        e.add(r#"(segment (start 9 10) (end 9 13) (width 0.2) (layer "F.Cu") (net "Net-(J1-Pin_1)"))"#)?;
        e.add(r#"(segment (start 9 13) (end 19 13) (width 0.2) (layer "F.Cu") (net "Net-(J1-Pin_1)"))"#)?;
        e.add(r#"(segment (start 19 13) (end 19 10) (width 0.2) (layer "F.Cu") (net "Net-(J1-Pin_1)"))"#)
    })
    .unwrap();
    assert_eq!(path(&d, Some(&b)).step(Stage::Tracks).done, 1);
}

#[test]
fn parts_that_overlap_or_lie_outside_are_told() {
    let edge = r#"(gr_rect (start 0 0) (end 25 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))"#;
    let placement = |places| {
        let p = path(&ready(), Some(&board(places, edge)));
        let s = p.step(Stage::Placement);
        let tips: Vec<_> = s.tips.iter().map(|t| (t.level, t.title.clone())).collect();
        (s.done, tips)
    };
    let (done, tips) = placement(APART);
    assert_eq!((done, tips), (2, vec![(Level::Problem, "D1 is not on the board yet".into())]));
    // Close is only advice, on top of each other is not.
    let (done, tips) = placement([(10.0, 10.0), (20.0, 10.0), (20.0, 11.5)]);
    assert_eq!((done, tips), (3, vec![(Level::Advice, "R1 and D1 overlap".into())]));
    let (done, tips) = placement([(10.0, 10.0), (20.0, 10.0), (20.0, 10.5)]);
    assert_eq!((done, tips), (1, vec![(Level::Problem, "R1 and D1 overlap".into())]));
}

#[test]
fn the_board_is_behind_once_wires_change() {
    let b = board(APART, "");
    assert_eq!(path(&ready(), Some(&b)).step(Stage::Parts).state, State::Done);
    let mut all = parts("t:t");
    // The LED is the other way round now.
    all.push(wire([(45.08, 50.0), (60.0, 46.19)]));
    all.push(wire([(60.0, 53.81), (76.19, 50.0)]));
    all.push(wire([(83.81, 50.0), (45.08, 52.54)]));
    let p = path(&design(&all), Some(&b));
    assert_eq!(p.step(Stage::Parts).tips[0].key, "behind");
    assert_eq!(p.next().unwrap().act, Act::UpdateBoard);
}

#[test]
fn checks_and_files_come_last() {
    let p = path(&design(&[]), None).checked(Vec::new(), 0);
    assert_eq!(p.step(Stage::Make).state, State::Ahead);
}

/// A chip with one supply pin at 110/50, and nothing else on its net but what the items add.
fn chip() -> String {
    part("Test:Chip", "U1", "guard", (110.0, 50.0), "")
}

#[test]
fn power_may_come_through_a_resistor_or_from_outside() {
    let feeds = |items: &[String]| {
        let tips = path(&design(items), None);
        !tips.steps.iter().flat_map(|s| &s.tips).any(|t| t.key == "no-supply")
    };
    // R1 from J1 to the chip. Its pins are at 60/46.19 and 60/53.81.
    let resistor = part("Device:R", "R1", "470", (60.0, 50.0), "");
    let jack = part(CONNECTOR, "J1", "Battery", (40.0, 50.0), "");
    let through = wire([(60.0, 53.81), (110.0, 50.0)]);
    let to_jack = wire([(45.08, 50.0), (60.0, 46.19)]);
    let named = part("power:+BATT", "#PWR1", "+BATT", (60.0, 46.19), "");
    let flag = part("power:PWR_FLAG", "#FLG1", "PWR_FLAG", (110.0, 50.0), "");
    let base = vec![chip(), resistor, through];
    let with = |more: &[&String]| {
        let more = more.iter().map(|&s| s.clone());
        base.iter().cloned().chain(more).collect::<Vec<_>>()
    };
    assert!(!feeds(&base));
    assert!(feeds(&with(&[&jack, &to_jack, &named])));
    // A line of a plug that is only pulled up feeds nobody.
    assert!(!feeds(&with(&[&jack, &to_jack])));
    assert!(feeds(&with(&[&flag])));
}
