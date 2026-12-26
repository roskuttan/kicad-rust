//! A small board with four layers and two chips, once drawn well and then with one mistake each.

use ecad_advice::{Advisor, Because, Reason, Sizing, Verdict};
use ecad_board::{Board, Layer, NetId};
use ecad_guide::{Change, Tip};
use ecad_rules::{NoShapes, Rules};

const STACK: &str = r#"(stackup
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "prepreg") (thickness 0.2) (epsilon_r 4.3))
    (layer "In1.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 2" (type "core") (thickness 1.1) (epsilon_r 4.4))
    (layer "In2.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 3" (type "prepreg") (thickness 0.2) (epsilon_r 4.3))
    (layer "B.Cu" (type "copper") (thickness 0.035)))"#;

/// All of the inside of the board.
const WHOLE: &str = "(xy 1 1) (xy 99 1) (xy 99 59) (xy 1 59)";
/// With a slot from the top edge down to 45 mm, 2 mm wide.
const SLOT: &str =
    "(xy 1 1) (xy 49 1) (xy 49 45) (xy 51 45) (xy 51 1) (xy 99 1) (xy 99 59) (xy 1 59)";

struct Drawing {
    /// Takes the place of the clock.
    clock: &'static str,
    stack: &'static str,
    planes: Vec<(&'static str, &'static str, &'static str)>,
    copper: Vec<String>,
}

/// What `track` needs: net, layer, width, and points.
fn track(net: &str, layer: &str, width: f64, points: &[(f64, f64)]) -> String {
    let one = |p: &[(f64, f64)]| {
        let ((a, b), (c, d)) = (p[0], p[1]);
        format!(
            r#"(segment (start {a} {b}) (end {c} {d}) (width {width}) (layer "{layer}") (net "{net}"))"#
        )
    };
    points.windows(2).map(one).collect()
}

fn via(net: &str, x: f64, y: f64) -> String {
    format!(r#"(via (at {x} {y}) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "{net}"))"#)
}

fn chip(name: &str, x: f64, function: [&str; 4]) -> String {
    let nets = ["/USB_D+", "/USB_D-", "/CLK", "GND"];
    let at = [20.0, 20.6, 30.0, 35.0];
    let pads: String = (0..4).map(|i| format!(
        r#"(pad "{}" smd rect (at 0 {}) (size 0.3 0.2) (layers "F.Cu") (net "{}") (pinfunction "{}") (pintype "bidirectional"))"#,
        i + 1, at[i] - 20.0, nets[i], function[i]
    )).collect();
    format!(
        r#"(footprint "Package_DFN:QFN-56" (layer "F.Cu") (at {x} 20) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "CHIP" (at 0 0) (layer "F.Fab")) {pads})"#
    )
}

impl Drawing {
    /// A pair of 90 ohms and a clock, both over whole ground.
    fn good() -> Drawing {
        let line = |net, y| track(net, "F.Cu", 0.35, &[(10.0, y), (90.0, y)]);
        Drawing {
            clock: "/CLK",
            stack: STACK,
            planes: vec![("GND", "In1.Cu", WHOLE), ("GND", "In2.Cu", WHOLE)],
            copper: vec![
                line("/USB_D+", 20.0),
                line("/USB_D-", 20.6),
                track("/CLK", "F.Cu", 0.2, &[(10.0, 30.0), (90.0, 30.0)]),
                via("GND", 80.0, 50.0),
            ],
        }
    }

    fn board(&self) -> Board {
        let zone = |(net, layer, points): &(&str, &str, &str)| {
            format!(
                r#"(zone (net "{net}") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
            (fill yes) (polygon (pts {WHOLE})) (filled_polygon (layer "{layer}") (pts {points})))"#
            )
        };
        let text = format!(
            r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
            (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
            (setup {})
            (gr_rect (start 0 0) (end 100 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
            {}{}{}{})"#,
            self.stack,
            chip("U1", 10.0, ["USB_DP", "USB_DM", "CLK", "GND"]),
            chip("U2", 90.0, ["USB_DP", "USB_DM", "CLK", "GND"]),
            self.copper.concat(),
            self.planes.iter().map(zone).collect::<String>(),
        );
        Board::parse(text.replace("/CLK", self.clock)).unwrap()
    }
}

fn advisor(board: &Board) -> Advisor {
    Advisor::new(board, &Rules::load(board, &NoShapes))
}

fn tips(board: &Board) -> Vec<Tip> {
    advisor(board).tracks(board)
}

/// The only tip there is.
fn only(board: &Board) -> Tip {
    let mut tips = tips(board);
    assert_eq!(tips.len(), 1, "{tips:#?}");
    tips.remove(0)
}

fn fixed(board: &Board, tip: &Tip) -> Board {
    let mut board = board.clone();
    let fix = tip.fix.clone().expect("a fix");
    let Change::Board(change) = fix.change else { panic!("not of a board") };
    board.edit(&fix.label, |e| change(e)).unwrap();
    board
}

#[test]
fn says_nothing_about_a_good_board() {
    let tips = tips(&Drawing::good().board());
    assert!(tips.is_empty(), "{tips:#?}");
}

#[test]
fn sees_a_gap_in_the_ground() {
    let mut d = Drawing::good();
    d.planes[0].2 = SLOT;
    let tip = only(&d.board());
    // The pair does not mind much, as its two currents meet at the brim.
    assert_eq!((tip.key, &*tip.title), ("plane-gap", "CLK crosses a gap in GND"));
    assert!(tip.says.contains("CLK (clock) has to go 14 mm around"), "{}", tip.says);
    // Up to the end of the slot.
    let at = tip.at.unwrap();
    assert!((f64::from(at.x) * 1e-6 - 50.0).abs() < 1.1 && at.y == 30_000_000, "{at:?}");
}

#[test]
fn does_not_mind_a_gap_with_ground_right_behind_it() {
    let mut d = Drawing::good();
    d.planes[0].2 = SLOT;
    d.planes.push(("GND", "F.Cu", "(xy 40 30.3) (xy 60 30.3) (xy 60 35) (xy 40 35)"));
    let tips = tips(&d.board());
    assert!(tips.iter().all(|t| t.key != "plane-gap"), "{tips:#?}");
}

#[test]
fn wants_a_way_for_the_return_current() {
    let mut d = Drawing::good();
    d.copper[2] = track("/CLK", "F.Cu", 0.2, &[(10.0, 30.0), (50.0, 30.0)])
        + &via("/CLK", 50.0, 30.0)
        + &track("/CLK", "B.Cu", 0.2, &[(50.0, 30.0), (88.0, 30.0)])
        + &via("/CLK", 88.0, 30.0)
        + &track("/CLK", "F.Cu", 0.2, &[(88.0, 30.0), (90.0, 30.0)]);
    // An edge of 1.5 ns bears the 2 to 3 nH of a way that is some millimetres off. A quicker one
    // does not, so this is a memory's line.
    d.clock = "/DDR_A3";
    let board = d.board();
    let tip = only(&board);
    assert_eq!((tip.key, &*tip.title), ("return-via", "DDR_A3 needs a GND via beside it"));
    assert!(tip.says.contains("DDR_A3 (DDR memory) changes layers here"), "{}", tip.says);
    let better = fixed(&board, &tip);
    assert_eq!(better.vias.len(), board.vias.len() + 1);
    let left = tips(&better);
    assert!(left.is_empty(), "{left:#?}");
}

#[test]
fn covers_a_layer_with_ground() {
    let mut d = Drawing::good();
    d.planes.clear();
    let title = "CLK and 2 other fast signals have no ground";
    let board = d.board();
    let tip = only(&board);
    assert_eq!((tip.key, &*tip.title), ("no-ground", title));
    assert_eq!(tip.fix.as_ref().unwrap().label, "Cover In1.Cu with GND");
    let mut better = fixed(&board, &tip);
    // Until the copper has flowed in, nobody knows.
    assert!(tips(&better).iter().all(|t| t.key != "no-ground"));
    let copper = ecad_fill::refill(better.clone());
    better.edit("Fill", |e| copper.store(e)).unwrap();
    let left = tips(&better);
    assert!(left.is_empty(), "{left:#?}");

    // It is best to have it before the first track.
    d.copper.clear();
    let tip = only(&d.board());
    assert_eq!((tip.key, &*tip.title, tip.fix.is_some()), ("no-ground", title, true));
}

#[test]
fn sees_where_ground_ends() {
    let left = "(xy 1 1) (xy 60 1) (xy 60 59) (xy 1 59)";
    let mut d = Drawing::good();
    d.planes = vec![("GND", "In1.Cu", left), ("GND", "In2.Cu", left)];
    let board = d.board();
    let bare =
        |all: Vec<Tip>| -> Vec<Tip> { all.into_iter().filter(|t| t.key == "no-ground").collect() };
    let all = bare(tips(&board));
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].title, "CLK and 2 other fast signals have no ground");
    assert!(all[0].says.starts_with("For 30 mm there is neither"), "{}", all[0].says);
    // More of it is no way out here.
    assert!(all[0].fix.is_none());

    // The same while it is drawn.
    let clock = d.copper.remove(2);
    let drawn = board.tracks.iter().filter(|t| board.nets[t.net.0 as usize] == "/CLK");
    let drawn: Vec<_> = drawn.cloned().collect();
    assert_eq!(bare(advisor(&d.board()).drawn(&drawn, &[])).len(), 1);

    // A ground track beside it brings the current back as well.
    d.copper.push(clock + &track("GND", "F.Cu", 0.3, &[(55.0, 31.0), (90.0, 31.0)]));
    let all = bare(tips(&d.board()));
    assert_eq!(all[0].title, "USB_D+ and USB_D- have no ground under them");
}

#[test]
fn compares_impedances() {
    let mut d = Drawing::good();
    for (i, (net, y)) in [("/USB_D+", 20.0), ("/USB_D-", 20.6)].into_iter().enumerate() {
        d.copper[i] = track(net, "F.Cu", 0.1, &[(10.0, y), (90.0, y)]);
    }
    let board = d.board();
    let tip = only(&board);
    assert_eq!(tip.key, "impedance");
    assert!(tip.title.ends_with("Ω instead of 90 Ω"), "{}", tip.title);
    assert!(tip.says.starts_with("USB 2.0 wants 76 to 104 Ω."), "{}", tip.says);
    let left = tips(&fixed(&board, &tip));
    assert!(left.is_empty(), "{left:#?}");
}

#[test]
fn does_not_judge_impedances_without_a_stack() {
    let mut d = Drawing::good();
    d.stack = "";
    d.copper[0] = track("/USB_D+", "F.Cu", 0.1, &[(10.0, 20.0), (90.0, 20.0)]);
    let board = d.board();
    let tip = only(&board);
    assert_eq!(tip.key, "layer-stack");
    assert!(tip.says.starts_with("The right width of 2 fast tracks"), "{}", tip.says);
    let left = tips(&fixed(&board, &tip));
    assert!(left.iter().all(|t| t.key == "impedance"), "now they can be judged: {left:#?}");
}

#[test]
fn a_stack_of_a_maker_can_be_taken() {
    let mut d = Drawing::good();
    d.stack = "";
    let board = d.board();
    let fixed = fixed(&board, &only(&board));
    let stack = ecad_signal::Stack::of(&fixed);
    assert_eq!(stack.known, ecad_signal::Known::Described);
    assert!((stack.height() - 1.55).abs() < 0.06, "{}", stack.height());
}

#[test]
fn measures_pairs() {
    let mut d = Drawing::good();
    let detour =
        [(10.0, 20.6), (40.0, 20.6), (40.0, 26.6), (40.5, 26.6), (40.5, 20.6), (90.0, 20.6)];
    d.copper[1] = track("/USB_D-", "F.Cu", 0.35, &detour);
    let tip = only(&d.board());
    assert_eq!(tip.key, "pair-skew");
    assert!(
        tip.says.starts_with("USB_D- is 12 mm longer than USB_D+, so it arrives 72 ps later."),
        "{}",
        tip.says
    );
}

#[test]
fn speaks_up_while_a_track_is_drawn() {
    let mut d = Drawing::good();
    d.planes[0].2 = SLOT;
    let whole = d.board();
    let clock = whole.nets.iter().position(|n| n == "/CLK").unwrap();
    let drawn: Vec<_> =
        whole.tracks.iter().filter(|t| t.net.0 as usize == clock).cloned().collect();
    d.copper.remove(2);
    let board = d.board();
    let advisor = advisor(&board);
    assert!(advisor.tracks(&board).is_empty());
    let tips = advisor.drawn(&drawn, &[]);
    assert_eq!(tips.iter().map(|t| t.key).collect::<Vec<_>>(), ["plane-gap"]);
}

#[test]
fn knows_the_right_sizes() {
    let board = Drawing::good().board();
    let net =
        |name: &str| ecad_board::NetId(board.nets.iter().position(|n| n == name).unwrap() as u32);
    let advisor = advisor(&board);
    let pair = advisor.sizes(net("/USB_D+"), Layer::F_CU);
    assert_eq!(pair.reason, Reason::Ohms { ohms: 90.0, bus: "USB 2.0", over: Layer::inner(1) });
    let gap = pair.gap.unwrap();
    assert!((200_000..=350_000).contains(&pair.width) && gap >= 200_000, "{pair:?}");
    let plain = advisor.sizes(net("/CLK"), Layer::F_CU);
    assert_eq!((plain.width, plain.gap, plain.reason), (200_000, None, Reason::Class));
}

#[test]
fn rules_of_the_board_come_first() {
    let mut d = Drawing::good();
    for (i, (net, y)) in [("/USB_D+", 20.0), ("/USB_D-", 20.6)].into_iter().enumerate() {
        d.copper[i] = track(net, "F.Cu", 0.1, &[(10.0, y), (90.0, y)]);
    }
    let board = d.board();
    let with = |text: &str| {
        let settings = Rules::load(&board, &NoShapes).settings;
        Advisor::new(&board, &Rules::new(&board, settings, Some(text), &NoShapes))
    };
    let net = |name: &str| NetId(board.nets.iter().position(|n| n == name).unwrap() as u32);
    let (pair, clock) = (net("/USB_D+"), net("/CLK"));
    let of_maker = with(
        r#"(version 1) (rule usb (layer outer) (condition "A.NetName == '/USB*'")
        (constraint track_width (opt 0.1mm)) (constraint diff_pair_gap (opt 0.5mm)))"#,
    );
    // What the board maker says, even where the calculation says something else.
    let sizing = of_maker.sizes(pair, Layer::F_CU);
    let expected =
        Sizing { width: 100_000, gap: Some(500_000), reason: Reason::Rule("usb".into()) };
    assert_eq!(sizing, expected);
    assert!(matches!(of_maker.sizes(pair, Layer::inner(1).unwrap()).reason, Reason::Ohms { .. }));
    assert_eq!(of_maker.sizes(clock, Layer::F_CU).reason, Reason::Class);
    assert!(of_maker.tracks(&board).is_empty(), "{:#?}", of_maker.tracks(&board));
    // Limits only keep a size within them.
    let wide = with(r#"(version 1) (rule wide (constraint track_width (min 0.9mm)))"#);
    let sizing = wide.sizes(clock, Layer::F_CU);
    assert_eq!((sizing.width, sizing.reason), (900_000, Reason::Rule("wide".into())));
}

/// A chip and two capacitors that nothing is drawn to yet. `c` is where the first one is.
fn placing(layers: usize, c: (f64, f64), supply: &str, more: &str) -> Board {
    let inner = if layers > 2 { r#"(4 "In1.Cu" signal) (6 "In2.Cu" signal)"# } else { "" };
    let capacitor = |name: &str, (x, y): (f64, f64)| {
        format!(
            r#"(footprint "Capacitor_SMD:C_0603" (layer "F.Cu") (at {x} {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS")) (property "Value" "100n" (at 0 0) (layer "F.Fab"))
            (fp_rect (start -1.5 -0.7) (end 1.5 0.7) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
            (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu") (net "{supply}") (pintype "passive")) (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu") (net "GND") (pintype "passive")))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) {inner} (2 "B.Cu" signal) (25 "Edge.Cuts" user) (31 "F.CrtYd" user))
        (gr_rect (start 0 0) (end 100 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        (footprint "Package_SO:SOIC-8" (layer "F.Cu") (at 20 30) (property "Reference" "U1" (at 0 0) (layer "F.SilkS")) (property "Value" "CHIP" (at 0 0) (layer "F.Fab"))
            (fp_rect (start -3.7 -2.7) (end 3.7 2.7) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
            (pad "4" smd rect (at -2.7 1.9) (size 1.5 0.6) (layers "F.Cu") (net "GND") (pinfunction "GND") (pintype "power_in"))
            (pad "8" smd rect (at 2.7 -1.9) (size 1.5 0.6) (layers "F.Cu") (net "+3V3") (pinfunction "VDD") (pintype "power_in")))
        {} {more})"#,
        capacitor("C1", c)
    );
    Board::parse(text).unwrap()
}

#[test]
fn brings_capacitors_to_their_chip() {
    let places = |board: &Board| advisor(board).places(board);
    assert!(places(&placing(2, (28.0, 28.0), "+3V3", "")).is_empty());
    let board = placing(2, (60.0, 28.0), "+3V3", "");
    let tips = places(&board);
    assert_eq!(tips.len(), 1, "{tips:#?}");
    assert_eq!(tips[0].title, "U1 needs a capacitor closer to its supply pin");
    assert!(tips[0].says.starts_with("C1, the nearest on +3V3, is 37 mm away"), "{}", tips[0].says);
    assert_eq!(tips[0].fix.as_ref().unwrap().label, "Move C1 to U1");
    let better = fixed(&board, &tips[0]);
    assert!(places(&better).is_empty());
    let (c, u) = (&better.footprints[1], &better.footprints[0]);
    let away = c.pads[0].position.distance(u.pads[1].position) / 1e6;
    assert!(away < 4.0, "{away} mm");

    // Once a track leads to it, moving it would tear that off.
    let track = r#"(segment (start 59.2 28) (end 70 28) (width 0.2) (layer "F.Cu") (net "+3V3"))"#;
    let tips = places(&placing(2, (60.0, 28.0), "+3V3", track));
    assert!(tips.len() == 1 && tips[0].fix.is_none(), "{tips:#?}");
    // Not everything is on the board yet.
    assert!(places(&placing(2, (160.0, 28.0), "+3V3", "")).is_empty());
}

#[test]
fn knows_that_planes_reach_far() {
    let plane = |net: &str, layer: &str| {
        format!(
            r#"(zone (net "{net}") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
            (fill yes) (polygon (pts {WHOLE})) (filled_polygon (layer "{layer}") (pts {WHOLE})))"#
        )
    };
    let planes = plane("GND", "In1.Cu") + &plane("+3V3", "In2.Cu");
    let board = placing(4, (60.0, 28.0), "+3V3", &planes);
    assert!(advisor(&board).places(&board).is_empty());
    let board = placing(4, (60.0, 28.0), "+3V3", "");
    assert_eq!(advisor(&board).places(&board).len(), 1);
}

#[test]
fn misses_a_capacitor() {
    let connector = r#"(footprint "Connector:Pin" (layer "F.Cu") (at 50 50) (property "Reference" "J1" (at 0 0) (layer "F.SilkS")) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "+3V3")))"#;
    let board = placing(2, (28.0, 28.0), "+1V8", connector);
    let tips = advisor(&board).places(&board);
    assert_eq!(tips.len(), 1, "{tips:#?}");
    assert_eq!((tips[0].key, &*tips[0].title), ("no-capacitor", "U1 has no capacitor on +3V3"));
    assert!(tips[0].says.contains("right at pin 8"), "{}", tips[0].says);
}

/// All that is said about the place of a part.
fn why(board: &Board, name: &str) -> Vec<Because> {
    let i = board.footprints.iter().position(|f| f.reference() == name).unwrap();
    advisor(board).parts(board, None).why(i as u32)
}

fn settled(board: &Board, because: &[Because]) -> Board {
    let fix = because.iter().find_map(|b| b.fix.as_ref()).expect("there is a way to mend it");
    let Change::Board(change) = &fix.change else { panic!("{}", fix.label) };
    let mut board = board.clone();
    board.edit(&fix.label, |e| change(e)).unwrap();
    board
}

#[test]
fn a_capacitor_says_whether_it_is_near_enough() {
    let near = placing(2, (28.0, 28.0), "+3V3", "");
    let says = why(&near, "C1");
    assert_eq!((says.len(), says[0].verdict), (1, Verdict::Good), "{says:#?}");
    assert!(says[0].says.starts_with("4.5 mm from U1 on +3V3."), "{}", says[0].says);
    assert!(why(&near, "U1").iter().all(|b| b.verdict != Verdict::Flaw));

    let far = placing(2, (60.0, 28.0), "+3V3", "");
    for part in ["C1", "U1"] {
        let says = why(&far, part);
        assert_eq!(says[0].verdict, Verdict::Flaw, "{says:#?}");
        assert!(says[0].says.contains("37 mm are too far"), "{}", says[0].says);
        assert_eq!(why(&settled(&far, &says), part)[0].verdict, Verdict::Good);
    }
    // Both tell of the same thing, so the board has one flaw.
    let judged = advisor(&far).judge(&far, None, None, &|l| l.name());
    assert_eq!((judged.flawed, judged.flaws.len()), (2, 1));
    assert_eq!(judged.flaws[0].part, Some(0));

    // Beside the board nothing has a reason yet.
    assert_eq!(why(&placing(2, (160.0, 28.0), "+3V3", ""), "C1")[0].verdict, Verdict::Unknown);
}

#[test]
fn a_part_can_be_the_wrong_way_round() {
    let resistor = |name: &str, x: i32, a: &str, b: &str| {
        let pad = |number: u32, x: i32, net: &str| {
            format!(
                r#"(pad "{number}" smd rect (at {x} 0) (size 1 1) (layers "F.Cu") (net "{net}")
                (pintype "passive"))"#
            )
        };
        format!(
            r#"(footprint "Resistor_SMD:R" (layer "F.Cu") (at {x} 10)
            (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "1k" (at 0 0) (layer "F.Fab")) {} {})"#,
            pad(1, -2, a),
            pad(2, 2, b)
        )
    };
    let row = |a: &str, b: &str| {
        resistor("R1", 40, "/IN", "/A") + &resistor("R2", 50, a, b) + &resistor("R3", 60, "/B", "/OUT")
    };
    let good = placing(2, (28.0, 28.0), "+3V3", &row("/A", "/B"));
    assert_eq!(why(&good, "R2").len(), 1);
    let wrong = placing(2, (28.0, 28.0), "+3V3", &row("/B", "/A"));
    let says = why(&wrong, "R2");
    assert_eq!(says[1].says, "Turned round, its connections would be 8 mm shorter.");
    let better = settled(&wrong, &says);
    assert!(why(&better, "R2").iter().all(|b| b.verdict != Verdict::Flaw));
    // Once a track leads to it, turning it would tear that off.
    let track = r#"(segment (start 48 10) (end 44 14) (width 0.2) (layer "F.Cu") (net "/B"))"#;
    let tied = placing(2, (28.0, 28.0), "+3V3", &(row("/B", "/A") + track));
    assert_eq!(why(&tied, "R2").len(), 1);
}
