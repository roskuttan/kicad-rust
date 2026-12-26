//! Coils of copper over a plane, against formulas and measured ones.

use ecad_board::{Board, NetId};
use ecad_copper::{Loops, Picture};
use ecad_roles::PadRef;
use ecad_signal::current::loop_over_plane;

/// Four layers: ground is the second one, `height` below the front, and the third is close to it.
fn board(height: f64, gap: f64, content: &str) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "test") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal))
        (setup (stackup
            (layer "F.Cu" (type "copper") (thickness 0.035))
            (layer "dielectric 1" (type "prepreg") (thickness {height}) (material "FR4") (epsilon_r 4.5))
            (layer "In1.Cu" (type "copper") (thickness 0.035))
            (layer "dielectric 2" (type "core") (thickness {gap}) (material "FR4") (epsilon_r 4.5))
            (layer "In2.Cu" (type "copper") (thickness 0.035))
            (layer "dielectric 3" (type "prepreg") (thickness 1) (material "FR4") (epsilon_r 4.5))
            (layer "B.Cu" (type "copper") (thickness 0.035))))
        {content})"#
    );
    Board::parse(text).unwrap()
}

/// A part with a pad on `+5V`, and one on `GND` some way below it.
fn part(name: &str, x: f64, y: f64, size: (f64, f64), apart: f64) -> String {
    let pad = |number: &str, y: f64, net: &str| {
        format!(
            r#"(pad "{number}" smd rect (at 0 {y}) (size {} {}) (layers "F.Cu") (net "{net}"))"#,
            size.0, size.1
        )
    };
    format!(
        r#"(footprint "Part" (layer "F.Cu") (at {x} {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS")) {} {})"#,
        pad("1", 0.0, "+5V"),
        pad("2", apart, "GND")
    )
}

fn track(a: (f64, f64), b: (f64, f64), width: f64, net: &str) -> String {
    format!(
        r#"(segment (start {} {}) (end {} {}) (width {width}) (layer "F.Cu") (net "{net}"))"#,
        a.0, a.1, b.0, b.1
    )
}

fn via(x: f64, y: f64, drill: f64, net: &str) -> String {
    format!(
        r#"(via (at {x} {y}) (size {}) (drill {drill}) (layers "F.Cu" "B.Cu") (net "{net}"))"#,
        drill + 0.25
    )
}

/// A plane from -30 to 80 and from -30 to 30.
fn plane(layer: &str, net: &str) -> String {
    let points = "(xy -30 -30) (xy 80 -30) (xy 80 30) (xy -30 30)";
    format!(
        r#"(zone (net "{net}") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
        (fill yes (thermal_gap 0.2) (thermal_bridge_width 0.3))
        (polygon (pts {points})) (filled_polygon (layer "{layer}") (pts {points})))"#
    )
}

fn loops(board: &Board) -> Loops {
    let net = |name: &str| NetId(board.nets.iter().position(|n| n == name).unwrap() as u32);
    let picture = Picture::new(board);
    let grounds = picture.grounds(&[net("GND")]);
    let place = |part: u32| (vec![PadRef { part, pad: 0 }], vec![PadRef { part, pad: 1 }]);
    let places: Vec<_> = (0..board.footprints.len() as u32).map(place).collect();
    picture.loops(&grounds, net("+5V"), &places).unwrap()
}

/// In nanohenries, from the first place to the second.
fn nano(loops: &Loops) -> f64 {
    1e9 / loops.growth[0]
}

fn near(a: f64, b: f64, part: f64) {
    assert!((a - b).abs() <= part * b.abs(), "{a} is not near {b}");
}

/// A long track is so much longer than all around its ends that those don't matter.
#[test]
fn tracks_over_a_plane() {
    for (width, height) in [(0.2, 0.2), (0.5, 0.2), (1.0, 0.4), (3.0, 0.2)] {
        let content = [
            part("J1", 0.0, 0.0, (1.0, 1.0), 2.0),
            part("J2", 50.0, 0.0, (1.0, 1.0), 2.0),
            track((0.0, 0.0), (50.0, 0.0), width, "+5V"),
            via(0.0, 2.0, 0.3, "GND"),
            via(50.0, 2.0, 0.3, "GND"),
            plane("In1.Cu", "GND"),
        ];
        let found = nano(&loops(&board(height, 0.5, &content.concat())));
        near(found, 50.0 * loop_over_plane(width, height), 0.08);
    }
}

/// Between two vias in a pair of planes: `mu0 h / pi ln(s / r)`.
#[test]
fn planes() {
    let gap = 0.2;
    let content = |x: f64| {
        [
            part("J1", 0.0, 0.0, (1.0, 1.0), 2.0),
            part("J2", x, 0.0, (1.0, 1.0), 2.0),
            via(0.0, 0.0, 0.3, "+5V"),
            via(x, 0.0, 0.3, "+5V"),
            via(0.0, 2.0, 0.3, "GND"),
            via(x, 2.0, 0.3, "GND"),
            plane("In1.Cu", "GND"),
            plane("In2.Cu", "+5V"),
        ]
        .concat()
    };
    let [close, far] = [3.0, 10.0].map(|x| nano(&loops(&board(0.1, gap, &content(x)))));
    // The mesh is right to 6 % of the whole, which is more of the difference.
    near(far - close, 0.4 * gap * (10.0_f64 / 3.0).ln(), 0.25);
}

/// Capacitors with a via at the end of each pad, measured on solid models a hundred times as large
/// (H. Johnson, <https://www.sigcon.com/Pubs/news/6_09.htm>), in nanohenries. Where the vias were
/// isn't told there, so this puts them next to the usual pads, and comes out higher. The formulas
/// that Intel gives for the same (<https://www.intel.com/content/www/us/en/docs/programmable/683073/current/mounting-inductance.html>)
/// come out higher still, from 0.86 to 2.17 for 0603.
#[test]
fn capacitors_with_their_vias() {
    let sizes = [("0603", 1.6, 0.8, 0.8), ("0402", 1.0, 0.5, 0.5)];
    let measured = [[0.50, 0.59, 0.77, 1.16], [0.42, 0.50, 0.67, 1.01]];
    for ((name, length, width, pad), measured) in sizes.into_iter().zip(measured) {
        for (height, measured) in [0.102, 0.152, 0.254, 0.508].into_iter().zip(measured) {
            let end = length + pad / 2.0 + 0.2;
            let content = [
                part("C1", 0.0, 0.0, (width, pad), length),
                part("J1", 40.0, 0.0, (4.0, 4.0), 5.0),
                via(0.0, -pad / 2.0 - 0.2, 0.25, "+5V"),
                track((0.0, -pad / 2.0 - 0.2), (0.0, 0.0), width, "+5V"),
                via(0.0, end, 0.25, "GND"),
                track((0.0, end), (0.0, length), width, "GND"),
                (0..9)
                    .map(|i| via(39.0 + f64::from(i % 3), f64::from(i / 3) - 1.0, 0.25, "+5V"))
                    .collect(),
                (0..9)
                    .map(|i| via(39.0 + f64::from(i % 3), f64::from(i / 3) + 4.0, 0.25, "GND"))
                    .collect(),
                plane("In1.Cu", "GND"),
                plane("In2.Cu", "+5V"),
            ];
            let found = nano(&loops(&board(height, 0.01, &content.concat())));
            let all = found + loop_over_plane(width, height) * length;
            assert!(
                (1.0..1.5).contains(&(all / measured)),
                "{name} {height}: {all} for {measured}"
            );
        }
    }
}
