//! Eyes on small boards of four layers, drawn with one thing to see each.

use ecad_advice::Advisor;
use ecad_board::Board;
use ecad_channel::{Eyes, Sight};
use ecad_rules::{NoShapes, Rules};

const STACK: &str = r#"(stackup
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "prepreg") (thickness 0.2) (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "In1.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 2" (type "core") (thickness 1.1) (epsilon_r 4.4) (loss_tangent 0.02))
    (layer "In2.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 3" (type "prepreg") (thickness 0.2) (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "B.Cu" (type "copper") (thickness 0.035)))"#;
const WHOLE: &str = "(xy 1 1) (xy 119 1) (xy 119 59) (xy 1 59)";

fn track(net: &str, width: f64, points: &[(f64, f64)]) -> String {
    let one = |p: &[(f64, f64)]| {
        let ((a, b), (c, d)) = (p[0], p[1]);
        format!(r#"(segment (start {a} {b}) (end {c} {d}) (width {width}) (layer "F.Cu") (net "{net}"))"#)
    };
    points.windows(2).map(one).collect()
}

/// `pads` has where each is, its net and what the pin is called.
fn part(library: &str, name: &str, value: &str, x: f64, y: f64, pads: &[(f64, f64, &str, &str)]) -> String {
    let pad = |(i, (dx, dy, net, pin)): (usize, &(f64, f64, &str, &str))| {
        format!(
            r#"(pad "{}" smd rect (at {dx} {dy}) (size 0.3 0.2) (layers "F.Cu") (net "{net}") (pinfunction "{pin}") (pintype "bidirectional"))"#,
            i + 1
        )
    };
    let pads: String = pads.iter().enumerate().map(pad).collect();
    format!(
        r#"(footprint "{library}" (layer "F.Cu") (at {x} {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {pads})"#
    )
}

const USB: [(f64, f64, &str, &str); 3] =
    [(0.0, 0.0, "/USB_D+", "USB_DP"), (0.0, 0.5, "/USB_D-", "USB_DM"), (0.0, 5.0, "GND", "GND")];

fn chip(name: &str, x: f64, pads: &[(f64, f64, &str, &str)]) -> String {
    part("Package_DFN:QFN-56", name, "CHIP", x, 20.0, pads)
}

/// A pair of about 90 ohms.
fn pair(from: f64, to: f64) -> String {
    let line = |net, y| track(net, 0.3, &[(from, y), (to, y)]);
    line("/USB_D+", 20.0) + &line("/USB_D-", 20.5)
}

fn board(items: &[String]) -> Board {
    let zone = |layer: &str| {
        format!(
            r#"(zone (net "GND") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
            (fill yes) (polygon (pts {WHOLE})) (filled_polygon (layer "{layer}") (pts {WHOLE})))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
        (setup {STACK})
        (gr_rect (start 0 0) (end 120 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {}{}{})"#,
        items.concat(),
        zone("In1.Cu"),
        zone("In2.Cu"),
    );
    Board::parse(text).unwrap()
}

fn with<T>(board: &Board, speed: Option<f64>, of: impl Fn(&Eyes, Vec<Sight>) -> T) -> T {
    let advisor = Advisor::new(board, &Rules::load(board, &NoShapes));
    let eyes = Eyes::new(&advisor, board, |_| speed);
    let sights = eyes.sights(|nets| nets.iter().any(|n| board.nets[n.0 as usize].contains("USB")));
    of(&eyes, sights)
}

fn sights(board: &Board) -> Vec<Sight> {
    with(board, None, |_, sights| sights)
}

#[test]
fn a_short_pair_is_open_both_ways() {
    let board = board(&[chip("U1", 10.0, &USB), chip("U2", 60.0, &USB), pair(10.0, 60.0)]);
    let sights = sights(&board);
    assert_eq!(sights.len(), 2);
    for s in &sights {
        // 1.6 V behind 45 ohms, into 45 ohms.
        assert!((s.eye.full - 0.8).abs() < 0.02, "{}", s.eye.full);
        assert_eq!(s.is_open(), Some(true));
        assert!(s.noises.is_empty() && s.unknown == 0.0);
    }
    // The same the other way round, as both ends are alike.
    assert!((sights[0].height() - sights[1].height()).abs() < 1e-3);
}

/// The net between the two resistors has the lowest number here, and no partner.
#[test]
fn a_pair_stays_one_with_resistors_at_its_end() {
    let r = |name, y, net| {
        let pads = [(-1.0, 0.0, net, ""), (0.5, 0.0, "/MIDDLE", "")];
        part("Resistor_SMD:R_0402_1005Metric", name, "45", 61.0, y, &pads)
    };
    let pads = [(0.0, 0.0, "/MIDDLE", ""), (1.0, 0.0, "GND", "")];
    let c = part("Capacitor_SMD:C_0402_1005Metric", "C1", "10n", 61.5, 22.0, &pads);
    let middle = track("/MIDDLE", 0.2, &[(61.5, 20.0), (61.5, 20.5), (61.5, 22.0)]);
    let ends = [r("R1", 20.0, "/USB_D+"), r("R2", 20.5, "/USB_D-")].concat();
    let board = board(&[c, ends, middle, chip("U1", 10.0, &USB), chip("U2", 60.0, &USB), pair(10.0, 60.0)]);
    let number = |name: &str| board.nets.iter().position(|n| &**n == name).unwrap();
    assert!(number("/MIDDLE") < number("/USB_D+").min(number("/USB_D-")));
    let sights = sights(&board);
    assert_eq!(sights.len(), 2);
    for s in &sights {
        // Half as many ohms at the end that has the resistors, wherever the signal comes from.
        assert!((s.eye.full - 1.6 / 3.0).abs() < 0.03, "{}", s.eye.full);
        assert!(s.eye.echoes < 0.15 * s.eye.full, "{}", s.eye.echoes);
    }
}

/// A fast line beside the pair is heard, less from farther away, and not with ground between them.
#[test]
fn neighbours_are_heard_as_far_as_their_field_goes() {
    let noise = |gap: f64, more: &str| {
        let mut pads = USB.to_vec();
        pads.push((0.0, 0.5 + gap, "/SPI_CLK", "SPI_CLK"));
        let y = 20.5 + gap;
        let clock = track("/SPI_CLK", 0.2, &[(10.0, y), (60.0, y)]);
        let board = board(&[chip("U1", 10.0, &pads), chip("U2", 60.0, &pads), pair(10.0, 60.0), clock, more.into()]);
        sights(&board).iter().map(|s| s.eye.noise).fold(0.0, f64::max)
    };
    let (near, far) = (noise(0.45, ""), noise(0.9, ""));
    assert!(near > 0.005 && far < 0.4 * near, "{near} {far}");
    let guard = r#"(zone (net "GND") (layer "F.Cu") (hatch edge 0.5) (connect_pads (clearance 0.1)) (min_thickness 0.1) (fill yes)
        (polygon (pts (xy 9 20.85) (xy 61 20.85) (xy 61 21.1) (xy 9 21.1)))
        (filled_polygon (layer "F.Cu") (pts (xy 9 20.85) (xy 61 20.85) (xy 61 21.1) (xy 9 21.1))))"#;
    let guarded = noise(0.9, guard);
    assert!(guarded < 0.5 * far, "{guarded} {far}");
}

/// Two plugs on one line: the way to the other one throws the signal back, and that is what is told.
#[test]
fn a_second_plug_on_the_line_is_named() {
    let plug = |name, x, nets: [&'static str; 2]| {
        let pads = [(0.0, 0.0, nets[0], "D+"), (0.0, 0.5, nets[1], "D-"), (0.0, 5.0, "GND", "GND")];
        part("Connector_USB:USB_A", name, "USB_A", x, 20.0, &pads)
    };
    let c = |name, y, a, b| {
        let pads = [(0.0, 0.0, a, ""), (1.0, 0.0, b, "")];
        part("Capacitor_SMD:C_0402_1005Metric", name, "100n", 61.0, y, &pads)
    };
    let board = board(&[
        chip("U1", 10.0, &USB),
        plug("J1", 60.0, ["/USB_D+", "/USB_D-"]),
        pair(10.0, 61.0),
        c("C1", 20.0, "/USB_D+", "/USB_X+"),
        c("C2", 20.5, "/USB_D-", "/USB_X-"),
        track("/USB_X+", 0.3, &[(62.0, 20.0), (110.0, 20.0)]),
        track("/USB_X-", 0.3, &[(62.0, 20.5), (110.0, 20.5)]),
        plug("J2", 110.0, ["/USB_X+", "/USB_X-"]),
    ]);
    with(&board, Some(5e9), |eyes, sights| {
        let name = |p: u32| &*eyes.advisor().roles.parts[p as usize].reference;
        // From plug to plug past the chip is no way.
        assert!(sights.iter().all(|s| name(s.from) == "U1" || name(s.to) == "U1"), "{}", sights.len());
        let to_first = sights.iter().find(|s| name(s.to) == "J1").expect("a way to J1");
        let changes = eyes.changes(&board, to_first);
        let best = changes.first().expect("a change");
        assert_eq!(best.what, "without the way to J2 (not fitting C1, C2)");
        assert!(best.height > to_first.height() + 0.1, "{} {}", best.height, to_first.height());
    });
}

#[test]
fn a_board_without_fast_signals_has_none() {
    let pads = [(0.0, 0.0, "/LED", "PA1"), (0.0, 5.0, "GND", "GND")];
    let board = board(&[chip("U1", 10.0, &pads), chip("U2", 60.0, &pads)]);
    assert!(sights(&board).is_empty());
}
