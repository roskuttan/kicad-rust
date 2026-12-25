//! Weak signals: a crystal and the feedback of a regulator.

use ecad_advice::Advisor;
use ecad_board::{Board, Layer, NetId, Track};
use ecad_guide::{Change, Tip};
use ecad_rules::{NoShapes, Rules};

/// A footprint from its library, name, value and place. Pads have a place, a net and a function.
fn part(
    library: &str,
    name: &str,
    value: &str,
    at: (f64, f64),
    pads: &[(f64, f64, &str, &str)],
) -> String {
    let reach = |f: fn(&(f64, f64, &str, &str)) -> f64| {
        pads.iter().map(|p| f(p).abs()).fold(0.0, f64::max) + 0.6
    };
    let (w, h) = (reach(|p| p.0), reach(|p| p.1));
    let pad = |(i, (x, y, net, function)): (usize, &(f64, f64, &str, &str))| {
        format!(
            r#"(pad "{}" smd rect (at {x} {y}) (size 0.8 0.5) (layers "F.Cu") (net "{net}") (pinfunction "{function}") (pintype "passive"))"#,
            i + 1
        )
    };
    let pads: String = pads.iter().enumerate().map(pad).collect();
    format!(
        r#"(footprint "{library}" (layer "F.Cu") (at {} {}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "{value}" (at 0 0) (layer "F.Fab"))
        (fp_rect (start -{w} -{h}) (end {w} {h}) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")) {pads})"#,
        at.0, at.1
    )
}

fn track(net: &str, width: f64, a: (f64, f64), b: (f64, f64)) -> String {
    format!(
        r#"(segment (start {} {}) (end {} {}) (width {width}) (layer "F.Cu") (net "{net}"))"#,
        a.0, a.1, b.0, b.1
    )
}

fn board(items: &[String]) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (31 "F.CrtYd" user))
        (gr_rect (start 0 0) (end 100 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {})"#,
        items.concat()
    );
    Board::parse(text).unwrap()
}

/// A chip at 20 mm with a crystal at `x`, and its two capacitors.
fn clocked(x: f64, more: &[String]) -> Board {
    let chip = [(-3.0, 0.0, "GND", "GND"), (3.0, -1.0, "/XIN", "XIN"), (3.0, 1.0, "/XOUT", "XOUT")];
    let cap = |name: &str, y: f64, net: &str| {
        part(
            "Capacitor_SMD:C_0402",
            name,
            "18p",
            (x + 5.0, y),
            &[(-0.6, 0.0, net, ""), (0.6, 0.0, "GND", "")],
        )
    };
    let mut items = vec![
        part("Package_QFP:LQFP-48", "U1", "CHIP", (20.0, 30.0), &chip),
        part(
            "Crystal:Crystal_SMD_3225",
            "Y1",
            "12MHz",
            (x, 30.0),
            &[(0.0, -1.0, "/XIN", ""), (0.0, 1.0, "/XOUT", "")],
        ),
        cap("C1", 27.0, "/XIN"),
        cap("C2", 33.0, "/XOUT"),
    ];
    items.extend_from_slice(more);
    board(&items)
}

fn advisor(board: &Board) -> Advisor {
    Advisor::new(board, &Rules::load(board, &NoShapes))
}

fn of_kind(key: &str, tips: Vec<Tip>) -> Vec<Tip> {
    tips.into_iter().filter(|t| t.key == key).collect()
}

#[test]
fn a_crystal_goes_to_its_chip_with_its_capacitors() {
    let far = |board: &Board| of_kind("far-crystal", advisor(board).places(board));
    assert!(far(&clocked(28.0, &[])).is_empty());
    let board = clocked(60.0, &[]);
    let tips = far(&board);
    assert_eq!(tips.len(), 1, "{tips:#?}");
    assert_eq!(tips[0].title, "Y1 is far from U1");
    assert!(tips[0].says.starts_with("The 37 mm between them"), "{}", tips[0].says);
    let fix = tips[0].fix.clone().unwrap();
    assert_eq!(fix.label, "Move Y1 to U1");
    let Change::Board(change) = fix.change else { panic!("not of a board") };
    let mut better = board.clone();
    better.edit(&fix.label, |e| change(e)).unwrap();
    assert!(far(&better).is_empty());
    let at = |name: &str, pad: usize| better.footprint(name).unwrap().pads[pad].position;
    let away = |a, b| at(a, 0).distance(at(b, 0)) / 1e6;
    assert!(at("Y1", 0).distance(at("U1", 1)) < 8e6);
    assert!(
        away("C1", "Y1") < 6.0 && away("C2", "Y1") < 6.0,
        "{} {}",
        away("C1", "Y1"),
        away("C2", "Y1")
    );

    // Tracks would tear off.
    let track = track("/XIN", 0.2, (60.0, 29.0), (50.0, 29.0));
    let tips = far(&clocked(60.0, &[track]));
    assert!(tips.len() == 1 && tips[0].fix.is_none(), "{tips:#?}");
}

#[test]
fn a_clock_disturbs_a_crystal_beside_it() {
    let clock = |y: f64| {
        [
            track("/XIN", 0.2, (23.0, 29.0), (43.0, 29.0)),
            track("/CLK", 0.2, (10.0, y), (60.0, y)),
            part(
                "Package_SO:SOIC-8",
                "U2",
                "CHIP",
                (60.0, y + 3.0),
                &[(0.0, -3.0, "/CLK", "CLK"), (0.0, 3.0, "GND", "GND")],
            ),
            part(
                "Package_SO:SOIC-8",
                "U3",
                "CHIP",
                (10.0, y + 3.0),
                &[(0.0, -3.0, "/CLK", "CLK"), (0.0, 3.0, "GND", "GND")],
            ),
        ]
    };
    let noise = |board: &Board| of_kind("noise", advisor(board).tracks(board));
    let tips = noise(&clocked(43.0, &clock(28.65)));
    assert_eq!(tips.len(), 1, "{tips:#?}");
    assert_eq!(tips[0].title, "XIN runs beside CLK");
    assert!(tips[0].says.starts_with("They are side by side for 20 mm"), "{}", tips[0].says);
    // With the gap that it asks for all is well.
    assert!(tips[0].says.ends_with("Keep 2 mm between them, or ground."), "{}", tips[0].says);
    assert!(noise(&clocked(43.0, &clock(26.8))).is_empty());

    // The same while the clock is still being drawn.
    let [crystal, clock, a, b] = clock(28.65);
    let board = clocked(43.0, &[crystal, a, b]);
    let net = NetId(board.nets.iter().position(|n| n == "/CLK").unwrap() as u32);
    let drawn = Board::parse(format!(
        "(kicad_pcb (version 20260206) (generator \"x\") (layers (0 \"F.Cu\" signal)) {clock})"
    ))
    .unwrap();
    let drawn: Vec<Track> =
        drawn.tracks.iter().map(|t| Track { net, layer: Layer::F_CU, ..t.clone() }).collect();
    assert_eq!(of_kind("noise", advisor(&board).drawn(&drawn, &[])).len(), 1);
}
