//! Small boards of four layers, drawn with one thing to hear each.

use ecad_advice::Advisor;
use ecad_board::Board;
use ecad_noise::{Beat, Known, Loud, Noise, Setup, What};
use ecad_rules::{NoShapes, Rules};

const STACK: &str = r#"(stackup
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "prepreg") (thickness 0.2) (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "In1.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 2" (type "core") (thickness 1.1) (epsilon_r 4.4) (loss_tangent 0.02))
    (layer "In2.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 3" (type "prepreg") (thickness 0.2) (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "B.Cu" (type "copper") (thickness 0.035)))"#;

fn track(net: &str, layer: &str, from: (f64, f64), to: (f64, f64)) -> String {
    let ((a, b), (c, d)) = (from, to);
    format!(r#"(segment (start {a} {b}) (end {c} {d}) (width 0.2) (layer "{layer}") (net "{net}"))"#)
}

/// `pads` has where each is, its net and what the pin is called.
fn part(library: &str, name: &str, value: &str, at: (f64, f64), pads: &[(f64, f64, &str, &str)]) -> String {
    let pad = |(i, (dx, dy, net, pin)): (usize, &(f64, f64, &str, &str))| {
        format!(
            r#"(pad "{}" smd rect (at {dx} {dy}) (size 0.5 0.5) (layers "F.Cu") (net "{net}") (pinfunction "{pin}") (pintype "bidirectional"))"#,
            i + 1
        )
    };
    let (x, y) = at;
    let pads: String = pads.iter().enumerate().map(pad).collect();
    format!(
        r#"(footprint "{library}" (layer "F.Cu") (at {x} {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {pads})"#
    )
}

fn board(items: &[String]) -> Board {
    let zone = |layer: &str| {
        let whole = "(xy 0.5 0.5) (xy 59.5 0.5) (xy 59.5 29.5) (xy 0.5 29.5)";
        format!(
            r#"(zone (net "GND") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
            (fill yes) (polygon (pts {whole})) (filled_polygon (layer "{layer}") (pts {whole})))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
        (setup {STACK})
        (gr_rect (start 0 0) (end 60 30) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {}{}{})"#,
        items.concat(),
        zone("In1.Cu"),
        zone("B.Cu"),
    );
    Board::parse(text).unwrap()
}

/// Two chips with a clock between them.
fn chips(layer: &str) -> Vec<String> {
    let pads = [(0.0, 0.0, "/SPI_SCK", "SCK"), (0.0, 1.0, "GND", "GND")];
    let chip = |name, x| part("Package_DFN:QFN-56", name, "CHIP", (x, 15.0), &pads);
    vec![chip("U1", 15.0), chip("U2", 45.0), track("/SPI_SCK", layer, (15.0, 15.0), (45.0, 15.0))]
}

fn noise(board: &Board, told: Option<f64>) -> Vec<Loud> {
    let advisor = Advisor::new(board, &Rules::load(board, &NoShapes));
    let told = |n: ecad_board::NetId| told.filter(|_| board.nets[n.0 as usize].contains("SCK"));
    Noise::of(&advisor, board, told, &|_| true).unwrap().signals
}

#[test]
fn a_clock_is_louder_with_a_cable_and_silent_between_planes() {
    let alone = noise(&board(&chips("F.Cu")), Some(50e6));
    let [own] = alone.as_slice() else { panic!("{} signals", alone.len()) };
    assert_eq!((own.source.beat, own.source.known), (Beat::Clock(50e6), Known::Told));
    assert_eq!(own.worst.setup, Setup::Alone);
    // Only at its multiples.
    assert!(own.levels.iter().all(|l| (l.hertz / 50e6).fract() == 0.0));

    let mut items = chips("F.Cu");
    items.push(part("Connector_JST:JST_PH", "J1", "OUT", (2.0, 15.0), &[(0.0, 0.0, "GND", "1"), (0.0, 2.0, "/A", "2")]));
    let wired = noise(&board(&items), Some(50e6));
    assert_eq!(wired[0].worst.setup, Setup::Cable(2));
    let at = |all: &Loud, hertz: f64| all.levels.iter().find(|l| l.hertz == hertz).unwrap().field;
    assert!(at(&wired[0], 100e6) > at(own, 100e6) + 15.0, "{} {}", at(&wired[0], 100e6), at(own, 100e6));

    // The same track between the two planes, which nothing gets out of.
    let hidden = noise(&board(&chips("In2.Cu")), Some(50e6));
    assert!(hidden.is_empty(), "{:?}", hidden.first().map(|h| (&h.what, &h.worst)));
}

#[test]
fn half_the_speed_is_quieter() {
    let board = board(&chips("F.Cu"));
    let [fast, slow] = [100e6, 10e6].map(|f| noise(&board, Some(f)).remove(0));
    let at = |all: &Loud, hertz: f64| all.levels.iter().find(|l| (l.hertz - hertz).abs() < 1.0).unwrap().field;
    // The third multiple of 100 MHz is the thirtieth of 10 MHz: a tenth of it, and even ones are weak.
    let less = at(&fast, 300e6) - at(&slow, 300e6);
    assert!(less > 20.0, "{less}");
}

#[test]
fn a_regulator_is_heard_too() {
    let regulator = [
        (-1.0, 0.0, "+5V", "VIN"), (1.0, 0.0, "/SW", "SW"), (0.0, 1.0, "GND", "GND"), (1.0, 1.0, "/FB", "FB"),
    ];
    let coil = [(-1.5, 0.0, "/SW", ""), (1.5, 0.0, "+3V3", "")];
    let input = |x: f64| part("Capacitor_SMD:C_0603", "C1", "10u", (x, 15.0), &[(0.7, 0.0, "+5V", ""), (-0.7, 0.0, "GND", "")]);
    let output = part("Capacitor_SMD:C_0603", "C2", "22u", (28.0, 15.0), &[(-0.7, 0.0, "+3V3", ""), (0.7, 0.0, "GND", "")]);
    let all = |far: f64| {
        let items = [
            part("Package_TO_SOT_SMD:SOT-23-5", "U1", "TPS62203", (20.0, 15.0), &regulator),
            part("Inductor_SMD:L_Bourns_SRN4018", "L1", "4u7", (24.0, 15.0), &coil),
            input(far),
            output.clone(),
            track("/SW", "F.Cu", (21.0, 15.0), (22.5, 15.0)),
        ];
        let found = noise(&board(&items), None);
        let of = |l: &Loud| matches!(l.what, What::Regulator { with: Some(2), .. });
        found.into_iter().find(of).expect("the regulator with its capacitor")
    };
    let (near, far) = (all(17.5), all(8.0));
    // A capacitor far away makes a long loop.
    let around = |l: &Loud| if let What::Regulator { around, .. } = l.what { around } else { 0.0 };
    assert!(around(&far) > around(&near) + 15.0);
    assert!(far.worst.over() > near.worst.over() + 5.0, "{} {}", far.worst.over(), near.worst.over());
}
