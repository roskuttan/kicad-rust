//! A small board with four layers and two chips, once drawn well and then with one mistake each.

use ecad_advice::{Advisor, Reason, Sizing};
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
    advisor(board).board()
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
    let tip = only(&d.board());
    assert_eq!((tip.key, tip.fix.is_none()), ("layer-stack", true));
    assert!(tip.says.starts_with("The right width of 2 fast tracks"), "{}", tip.says);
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
    let advisor = advisor(&d.board());
    assert!(advisor.board().is_empty());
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
    assert!(of_maker.board().is_empty(), "{:#?}", of_maker.board());
    // Limits only keep a size within them.
    let wide = with(r#"(version 1) (rule wide (constraint track_width (min 0.9mm)))"#);
    let sizing = wide.sizes(clock, Layer::F_CU);
    assert_eq!((sizing.width, sizing.reason), (900_000, Reason::Rule("wide".into())));
}
