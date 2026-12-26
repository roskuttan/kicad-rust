//! Boards whose warmth can be written down, and boards that makers measure their parts on.

use ecad_board::{Board, Layer};
use ecad_geom::{MM, Nm, Pt, pt};
use ecad_heat::{Air, Body, Flow, Paths, Source, Spot, Warmth};

const COPPER: f64 = 0.39;
const FR4: f64 = 0.8e-3;

fn board(body: &str) -> Board {
    Board::parse(format!(
        r#"(kicad_pcb (version 20260206) (generator "test") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {body})"#
    ))
    .unwrap()
}

fn outline(w: f64, h: f64) -> String {
    format!(
        r#"(gr_rect (start 0 0) (end {w} {h}) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))"#
    )
}

fn round_outline(r: f64) -> String {
    format!(
        r#"(gr_circle (center 0 0) (end {r} 0) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))"#
    )
}

fn area(corners: &[(f64, f64)], layer: &str) -> String {
    let points: String = corners.iter().map(|p| format!("(xy {} {})", p.0, p.1)).collect();
    format!(
        r#"(zone (net "GND") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
        (fill yes (thermal_gap 0.2) (thermal_bridge_width 0.3))
        (polygon (pts {points})) (filled_polygon (layer "{layer}") (pts {points})))"#
    )
}

fn square(from: f64, to: f64, layer: &str) -> String {
    area(&[(from, from), (to, from), (to, to), (from, to)], layer)
}

fn at(x: f64, y: f64) -> Pt {
    pt((x * f64::from(MM)) as Nm, (y * f64::from(MM)) as Nm)
}

fn given(value: f64) -> Air {
    Air { celsius: 20.0, flow: Flow::Given(value) }
}

/// One watt, evenly over the front of a board.
fn evenly(side: f64) -> Vec<Spot> {
    const N: usize = 100;
    let place = |i: usize| (i as f64 + 0.5) * side / N as f64;
    let all = (0..N * N).map(|i| at(place(i % N), place(i / N)));
    all.map(|at| Spot { at, layer: Layer::F_CU, watts: 1.0 / (N * N) as f64 }).collect()
}

fn near(found: f64, wanted: f64, part: f64) {
    assert!((found / wanted - 1.0).abs() < part, "{found:.2} instead of {wanted:.2}");
}

#[test]
fn an_even_board_loses_all_to_the_air() {
    let board = board(&outline(50.0, 50.0));
    let body = Body::new(&board).unwrap();
    let warm = body.warmth(given(10.0), &[], &evenly(50.0));
    // Both sides and the edges.
    let faces = 2.0 * 2500.0 + 200.0 * 1.6;
    near(warm.mean() - 20.0, 1.0 / (10e-6 * faces), 0.005);
    near(warm.watts, 1.0, 1e-9);
}

/// The modified Bessel functions of order 0 and 1: `I0`, `I1`, `K0`, `K1`, by their integrals.
fn bessel(x: f64) -> [f64; 4] {
    const N: usize = 4000;
    let sum = |to: f64, f: &dyn Fn(f64) -> f64| {
        let step = to / N as f64;
        (0..N).map(|i| f((i as f64 + 0.5) * step)).sum::<f64>() * step
    };
    let pi = std::f64::consts::PI;
    [
        sum(pi, &|t| (x * t.cos()).exp()) / pi,
        sum(pi, &|t| (x * t.cos()).exp() * t.cos()) / pi,
        sum(12.0, &|t| (-x * t.cosh()).exp()),
        sum(12.0, &|t| (-x * t.cosh()).exp() * t.cosh()),
    ]
}

#[test]
fn warmth_spreads_from_a_round_pad() {
    // A round board with copper all over the front, and a round pad in its middle.
    let (radius, pad) = (25.0, 2.5);
    let ring: Vec<(f64, f64)> = (0..180)
        .map(|i| f64::from(i) * std::f64::consts::PI / 90.0)
        .map(|a| (radius * a.cos(), radius * a.sin()))
        .collect();
    let part = format!(
        r#"(footprint "Pad" (layer "F.Cu") (at 0 0)
        (pad "1" smd circle (at 0 0) (size {0} {0}) (layers "F.Cu") (net "GND")))"#,
        2.0 * pad
    );
    let board = board(&format!("{}{}{part}", round_outline(radius), area(&ring, "F.Cu")));
    let body = Body::new(&board).unwrap();
    let paths = Paths { leads: 1.0, bed: None, air: None };
    let warm = body.warmth(given(10.0), &[Source { part: 0, watts: 1.0, paths }], &[]);

    // What the board passes on in all directions, and loses to the air on both sides.
    let along = COPPER * 0.035 + FR4 * 1.6;
    let m = (20e-6 / along).sqrt();
    // Under the pad: even warmth and `c I0`. Outside: `a I0 + b K0`.
    let even = 1.0 / (std::f64::consts::PI * pad * pad) / 20e-6;
    let [i0, i1, k0, k1] = bessel(m * pad);
    let [j0, j1, l0, l1] = bessel(m * radius);
    // What reaches the rim leaves there: along * m * (a I1 - b K1) = -h * 1.6 * (a I0 + b K0).
    let rim = 10e-6 * 1.6 / (along * m);
    let ratio = (l1 - rim * l0) / (j1 + rim * j0);
    // Equal warmth and equal flow at the edge of the pad.
    let b = even / (ratio * i0 + k0 - (ratio * i1 - k1) / i1 * i0);
    let outside = |r: f64| {
        let [i0, _, k0, _] = bessel(m * r);
        b * (ratio * i0 + k0)
    };
    let found = |r: f64| {
        let half = r * std::f64::consts::FRAC_1_SQRT_2;
        let ways = [(r, 0.0), (0.0, r), (-r, 0.0), (half, half)];
        let front = ways.map(|(x, y)| warm.at(&body, at(x, y), Layer::F_CU).unwrap() - 20.0);
        front.iter().sum::<f64>() / 4.0
    };
    for r in [5.0, 10.0, 15.0, 20.0, 24.0] {
        println!("{r}: {:.2} {:.2}", found(r), outside(r));
        near(found(r), outside(r), 0.03);
    }
}

#[test]
fn vias_carry_warmth_through() {
    const SIDE: f64 = 40.0;
    let vias = |n: usize| -> String {
        let place = |i: usize| (i as f64 + 0.5) * SIDE / n as f64;
        let all = (0..n * n).map(|i| (place(i % n), place(i / n)));
        all.map(|(x, y)| {
            format!(
                r#"(via (at {x} {y}) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND"))"#
            )
        })
        .collect()
    };
    let through = |n: usize| {
        let copper = square(0.0, SIDE, "F.Cu") + &square(0.0, SIDE, "B.Cu");
        let board = board(&(outline(SIDE, SIDE) + &copper + &vias(n)));
        let body = Body::new(&board).unwrap();
        let warm = body.warmth(given(100.0), &[], &evenly(SIDE));
        let mean = |layer: Layer| {
            let cells: Vec<f64> = warm.cells(&body, layer).into_iter().flatten().collect();
            cells.iter().sum::<f64>() / cells.len() as f64
        };
        // What the back and half of the edges give to the air came through the board.
        let (front, back) = (mean(Layer::F_CU), mean(Layer::B_CU));
        let faces = (back - 20.0) * SIDE + (warm.mean() - 20.0) * 4.0 * 1.6 / 2.0;
        (front - back) / (faces * SIDE * 100e-6)
    };
    let insulation = 1.53 / (0.3e-3 * SIDE * SIDE);
    near(through(0), insulation, 0.05);
    let barrel = 1.53 / (COPPER * std::f64::consts::PI * 0.28 * 0.02);
    // In the copper of both sides it comes together from 2 x 2 mm around each via.
    let spread = ((1.128_f64 / 0.15).ln() - 0.75) / (std::f64::consts::TAU * COPPER * 0.035);
    near(through(20), 1.0 / (1.0 / insulation + 400.0 / (barrel + 2.0 * spread)), 0.1);
}

/// The warmth inside of a part for one watt, in still air.
fn inside(board: &Board, part: u32) -> f64 {
    let body = Body::new(board).unwrap();
    let source = Source::new(part, &board.footprints[part as usize], 1.0);
    let warm: Warmth = body.warmth(Air::still(25.0), &[source], &[]);
    warm.parts[&part] - 25.0
}

#[test]
fn resistors_get_as_warm_as_measured() {
    // The test board of EN 140400: 100 x 65 x 1.4 mm with 35 µm and tracks 2 mm wide.
    let measured = |name: &str, pads: (f64, f64, f64), wanted: f64| {
        let (x, w, h) = pads;
        let part = format!(
            r#"(footprint "Resistor_SMD:{name}" (layer "F.Cu") (at 50 32.5)
            (pad "1" smd rect (at -{x} 0) (size {w} {h}) (layers "F.Cu") (net "A"))
            (pad "2" smd rect (at {x} 0) (size {w} {h}) (layers "F.Cu") (net "B")))"#
        );
        let track = |from: f64, to: f64, net: &str| {
            format!(
                r#"(segment (start {from} 32.5) (end {to} 32.5) (width 2) (layer "F.Cu") (net "{net}"))"#
            )
        };
        let tracks = track(5.0, 50.0 - x, "A") + &track(50.0 + x, 95.0, "B");
        let found = inside(&board(&(outline(100.0, 65.0) + &part + &tracks)), 0);
        println!("{name}: {found:.0} K/W, measured {wanted}");
        near(found, wanted, 0.25);
    };
    measured("R_1206_3216Metric", (1.4625, 1.125, 1.75), 157.0);
    measured("R_0603_1608Metric", (0.825, 0.8, 0.95), 250.0);
}

/// The board that makers measure their chips on (JESD51-7, and JESD51-5 for pads under the chip):
/// 114.3 x 76.2 x 1.6 mm, two planes inside, tracks of 25 mm and 70 µm at all pins.
fn on_jedec_board(
    name: &str,
    rows: &[(f64, f64, f64, f64)],
    bed: Option<(f64, f64)>,
) -> (f64, Paths) {
    let (x, y) = (57.0, 38.0);
    let mut pads = String::new();
    let mut tracks = String::new();
    for (i, &(px, py, w, h)) in rows.iter().enumerate() {
        let number = i + 1;
        pads += &format!(
            r#"(pad "{number}" smd rect (at {px} {py}) (size {w} {h}) (layers "F.Cu") (net "N{number}"))"#
        );
        let far = |along: f64, across: f64| (along + 25.0 * along.signum(), across * 5.0);
        let (tx, ty) = if w >= h {
            far(px, py)
        } else {
            let (ty, tx) = far(py, px);
            (tx, ty)
        };
        tracks += &format!(
            r#"(segment (start {} {}) (end {} {}) (width 0.25) (layer "F.Cu") (net "N{number}"))"#,
            x + px,
            y + py,
            x + tx,
            y + ty
        );
    }
    if let Some((w, h)) = bed {
        pads +=
            &format!(r#"(pad "99" smd rect (at 0 0) (size {w} {h}) (layers "F.Cu") (net "GND"))"#);
        let count = |size: f64| (size / 1.2).floor().max(1.0) as i32;
        for i in 0..count(w) {
            for j in 0..count(h) {
                let at = |i: i32, n: i32| (f64::from(i) - f64::from(n - 1) / 2.0) * 1.2;
                let (vx, vy) = (x + at(i, count(w)), y + at(j, count(h)));
                tracks += &format!(
                    r#"(via (at {vx} {vy}) (size 0.5) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND"))"#
                );
            }
        }
    }
    let plane = |layer: &str| area(&[(20.0, 1.0), (94.2, 1.0), (94.2, 75.2), (20.0, 75.2)], layer);
    let copper =
        |name: &str, thick: f64| format!(r#"(layer "{name}" (type "copper") (thickness {thick}))"#);
    let core = |name: &str, thick: f64| {
        format!(
            r#"(layer "{name}" (type "core") (thickness {thick}) (material "FR4") (epsilon_r 4.5))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "test") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (setup (stackup {}{}{}{}{}{}{}))
        {}(footprint "Package:{name}" (layer "F.Cu") (at {x} {y}) {pads}){tracks}{}{})"#,
        copper("F.Cu", 0.07),
        core("dielectric 1", 0.3),
        copper("In1.Cu", 0.035),
        core("dielectric 2", 0.79),
        copper("In2.Cu", 0.035),
        core("dielectric 3", 0.3),
        copper("B.Cu", 0.07),
        outline(114.3, 76.2),
        plane("In1.Cu"),
        plane("In2.Cu"),
    );
    let board = Board::parse(text).unwrap();
    (inside(&board, 0), Paths::of(&board.footprints[0]))
}

#[test]
fn chips_get_as_warm_as_their_data_sheets_say() {
    let rows = |n: usize, pitch: f64, x: f64, w: f64, h: f64| -> Vec<(f64, f64, f64, f64)> {
        let y = move |i: usize| (i as f64 - (n as f64 - 1.0) / 2.0) * pitch;
        [-x, x].iter().flat_map(|&x| (0..n).map(move |i| (x, y(i), w, h))).collect()
    };
    let around = |n: usize, pitch: f64, x: f64, w: f64, h: f64| {
        let mut all = rows(n, pitch, x, w, h);
        let turned: Vec<_> = all.iter().map(|&(x, y, w, h)| (y, x, h, w)).collect();
        all.extend(turned);
        all
    };
    let without = |mut all: Vec<(f64, f64, f64, f64)>, i: usize| {
        all.remove(i);
        all
    };
    let cases = [
        ("SOT-23", without(without(rows(3, 0.95, 1.0, 1.3, 0.6), 4), 1), None, 220.0),
        ("SOT-23-5", without(rows(3, 0.95, 1.14, 1.33, 0.6), 4), None, 205.0),
        ("SOT-23-6", rows(3, 0.95, 1.14, 1.33, 0.6), None, 190.0),
        ("SOT-353_SC-70-5", without(rows(3, 0.65, 0.95, 0.85, 0.4), 4), None, 240.0),
        ("SOIC-8_3.9x4.9mm_P1.27mm", rows(4, 1.27, 2.475, 1.95, 0.6), None, 119.0),
        ("SOIC-16_3.9x9.9mm_P1.27mm", rows(8, 1.27, 2.475, 1.95, 0.6), None, 82.0),
        ("MSOP-8_3x3mm_P0.65mm", rows(4, 0.65, 2.15, 1.4, 0.4), None, 163.0),
        ("TSSOP-16_4.4x5mm_P0.65mm", rows(8, 0.65, 2.86, 1.475, 0.4), None, 100.0),
        ("LQFP-48_7x7mm_P0.5mm", around(12, 0.5, 4.16, 1.475, 0.3), None, 53.0),
        ("LQFP-64_10x10mm_P0.5mm", around(16, 0.5, 5.675, 1.5, 0.3), None, 42.0),
        ("HVSSOP-8-1EP_3x3mm", rows(4, 0.65, 2.15, 1.4, 0.4), Some((1.7, 2.0)), 54.0),
        ("SON-8-1EP_3x3mm", rows(4, 0.65, 1.4, 0.6, 0.31), Some((1.5, 2.4)), 47.5),
        ("QFN-16-1EP_3x3mm_P0.5mm", around(4, 0.5, 1.45, 0.8, 0.25), Some((1.65, 1.65)), 68.0),
        ("QFN-16-1EP_4x4mm_P0.65mm", around(4, 0.65, 1.95, 0.8, 0.3), Some((2.1, 2.1)), 47.0),
        ("QFN-20-1EP_5x5mm_P0.65mm", around(5, 0.65, 2.45, 0.8, 0.3), Some((3.1, 3.1)), 44.0),
        ("QFN-40-1EP_6x6mm_P0.5mm", around(10, 0.5, 2.95, 0.8, 0.25), Some((4.5, 4.5)), 33.0),
    ];
    let mut off = Vec::new();
    for (name, pads, bed, wanted) in cases {
        let (found, paths) = on_jedec_board(name, &pads, bed);
        let own = paths.bed.map_or(paths.leads, |b| 1.0 / (1.0 / b.0 + 1.0 / paths.leads));
        println!("{name}: {found:.0} K/W, data sheet {wanted}, {own:.0} of it inside");
        if (found / wanted - 1.0).abs() > 0.25 {
            off.push(name);
        }
    }
    assert!(off.is_empty(), "{off:?}");
}

#[test]
fn a_map_tells_what_its_cells_do_and_is_clear_beside_the_board() {
    let board = board(&round_outline(10.0));
    let body = Body::new(&board).unwrap();
    let spot = Spot { at: at(4.0, 0.0), layer: Layer::F_CU, watts: 0.5 };
    let warm = body.warmth(given(10.0), &[], &[spot]);
    let high = warm.warmest(&body, Layer::F_CU).unwrap().1;
    let [front, back] = warm.maps(&body, 20.0, high);
    for (map, layer) in [(&front, Layer::F_CU), (&back, Layer::B_CU)] {
        let (place, warmest) = map.warmest.unwrap();
        near(map.at(place).unwrap(), warmest, 1e-3);
        for p in [at(0.0, 0.0), at(-6.0, 3.0), at(4.0, 5.0)] {
            near(map.at(p).unwrap(), warm.at(&body, p, layer).unwrap(), 0.02);
        }
        let picture = &map.picture;
        assert_eq!(picture.dots.len(), picture.width * picture.height * 4);
        let (wide, tall) = map.area.size();
        let dot = |p: Pt| {
            let part = |v: Nm, from: Nm, all: i64, n: usize| {
                (f64::from(v - from) / all as f64 * n as f64) as usize
            };
            let x = part(p.x, map.area.min.x, wide, picture.width);
            let y = part(p.y, map.area.min.y, tall, picture.height);
            let first = (y * picture.width + x) * 4;
            picture.dots[first..first + 4].to_vec()
        };
        assert_eq!(dot(at(-9.0, -9.0))[3], 0);
        assert_eq!(dot(at(0.0, 0.0))[3], 255);
        let light = |p: Pt| dot(p)[..3].iter().map(|v| u32::from(*v)).sum::<u32>();
        assert!(
            light(at(4.0, 0.0)) > light(at(0.0, 0.0)) && light(at(0.0, 0.0)) > light(at(-8.0, 0.0))
        );
    }
    assert!(front.warmest.unwrap().1 > back.warmest.unwrap().1);
}

/// A converter of 1 W in a case of 19.5 by 6 mm: sheets give about 130 degrees for each watt.
#[test]
fn a_potted_module_loses_warmth_over_its_case() {
    let b = board(
        r#"(footprint "Converter_DCDC:Module_SIP-7" (layer "F.Cu") (at 0 0)
        (fp_rect (start -10 -3.25) (end 10 3.25) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
        (pad "1" thru_hole circle (at -7 0) (size 1.5 1.5) (drill 0.8) (layers "*.Cu"))
        (pad "2" thru_hole circle (at -5 0) (size 1.5 1.5) (drill 0.8) (layers "*.Cu")))"#,
    );
    near(Paths::of(&b.footprints[0]).air.unwrap(), 133.0, 0.03);
}
