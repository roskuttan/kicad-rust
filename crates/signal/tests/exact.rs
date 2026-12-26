//! The field solver against results that are exact or published, and against a second solver that
//! works in another way.

mod grid;

use ecad_signal::field::*;
use std::f64::consts::PI;

const ETA: f64 = 376.730_313_668;

/// One over the other of the complete elliptic integrals of the first kind for `k'` and `k`.
fn ratio(k: f64) -> f64 {
    let mean = |mut a: f64, mut b: f64| {
        while (a - b).abs() > 1e-14 {
            (a, b) = ((a + b) / 2.0, (a * b).sqrt());
        }
        a
    };
    mean(1.0, (1.0 - k * k).sqrt()) / mean(1.0, k)
}

fn track(left: f64, width: f64) -> Strip {
    Strip { left, right: left + width, is_ground: false }
}

/// In the middle between two planes that are 1 apart.
fn between_planes(permittivity: f64, copper: f64, strips: Vec<Strip>) -> Section {
    let sheet = Sheet { permittivity, loss: 0.0, height: (1.0 - copper) / 2.0 };
    Section {
        below: vec![sheet],
        above: vec![Sheet { height: 1.0 - sheet.height, ..sheet }],
        is_covered: true,
        coat: None,
        copper,
        strips,
    }
}

fn over_plane(height: f64, permittivity: f64, copper: f64, strips: Vec<Strip>) -> Section {
    Section {
        below: vec![Sheet { permittivity, loss: 0.0, height }],
        above: Vec::new(),
        is_covered: false,
        coat: None,
        copper,
        strips,
    }
}

/// The impedance and the permittivity that a signal on a single track sees.
fn single(s: &Section) -> (f64, f64) {
    let p = s.solve().unwrap();
    let (l, c) = (p.inductance[0][0], p.capacitance[0][0]);
    ((l / c).sqrt(), l * c * LIGHT * LIGHT)
}

/// Two tracks driven against each other, and together.
fn odd_and_even(s: &Section) -> (f64, f64) {
    let p = s.solve().unwrap();
    let (c, l) = (&p.capacitance, &p.inductance);
    let z = |sign: f64| ((l[0][0] + sign * l[0][1]) / (c[0][0] + sign * c[0][1])).sqrt();
    (z(-1.0), z(1.0))
}

#[track_caller]
fn near(got: f64, wanted: f64, percent: f64) {
    let off = (got / wanted - 1.0) * 100.0;
    assert!(off.abs() <= percent, "{got:.3} instead of {wanted:.3}, {off:+.2}%");
}

/// Cohn 1954, exact for copper without thickness.
#[test]
fn track_between_planes() {
    for width in [0.1, 0.5, 1.0, 3.0] {
        let (ohms, permittivity) = single(&between_planes(4.0, 1e-4, vec![track(0.0, width)]));
        near(ohms, ETA / 8.0 * ratio((PI * width / 2.0).tanh()), 0.2);
        near(permittivity, 4.0, 0.01);
    }
}

/// Cohn 1955, exact for copper without thickness.
#[test]
fn pair_between_planes() {
    for (width, gap) in [(0.2, 0.1), (0.4, 0.2), (0.5, 0.05), (0.3, 1.0)] {
        let strips = vec![track(0.0, width), track(width + gap, width)];
        let (odd, even) = odd_and_even(&between_planes(4.0, 1e-4, strips));
        let (a, b) = ((PI * width / 2.0).tanh(), (PI * (width + gap) / 2.0).tanh());
        near(odd, ETA / 8.0 * ratio(a / b), 0.4);
        near(even, ETA / 8.0 * ratio(a * b), 0.1);
    }
}

/// Hammerstad and Jensen 1980. They give 0.01% for the impedance and 0.2% for the permittivity as
/// the error of their formulas.
#[test]
fn track_over_plane() {
    for u in [0.2f64, 0.5, 1.0, 2.0, 5.0, 10.0] {
        for er in [1.0f64, 4.4, 10.0] {
            let f = 6.0 + (2.0 * PI - 6.0) * (-(30.666 / u).powf(0.7528)).exp();
            let empty = ETA / (2.0 * PI) * (f / u + (1.0 + 4.0 / (u * u)).sqrt()).ln();
            let a = 1.0
                + ((u.powi(4) + (u / 52.0).powi(2)) / (u.powi(4) + 0.432)).ln() / 49.0
                + (1.0 + (u / 18.1).powi(3)).ln() / 18.7;
            let b = 0.564 * ((er - 0.9) / (er + 3.0)).powf(0.053);
            let wanted = (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / u).powf(-a * b);
            let (ohms, permittivity) = single(&over_plane(1.0, er, 1e-4, vec![track(0.0, u)]));
            near(ohms, empty / wanted.sqrt(), 0.3);
            near(permittivity, wanted, 0.4);
        }
    }
}

/// Real copper is thick, and there is no exact result for that. Solved on a grid instead.
#[test]
fn thick_pairs() {
    for (ground, mask) in
        [(None, None), (Some(0.16), None), (Some(0.16), Some(0.02)), (None, Some(0.02))]
    {
        let (width, gap, copper) = (0.1, 0.16, 0.04);
        let mut strips = vec![track(0.0, width), track(width + gap, width)];
        if let Some(g) = ground {
            strips.insert(0, Strip { left: -g - 2.0, right: -g, is_ground: true });
            let right = 2.0 * width + gap + g;
            strips.push(Strip { left: right, right: right + 2.0, is_ground: true });
        }
        let mut section = over_plane(0.1, 4.2, copper, strips);
        section.coat = mask.map(|height| Coat { permittivity: 3.5, loss: 0.0, height });
        let on_grid = |cell: f64| {
            let n = |v: f64| (v / cell).round() as usize;
            let pair = grid::Pair {
                width: n(width),
                gap: n(gap),
                height: n(0.1),
                copper: n(copper),
                permittivity: 4.2,
                ground: ground.map(n),
                mask: mask.map(|m| (3.5, n(m))),
            };
            pair.odd()
        };
        // The error of a grid halves with its cells.
        let wanted = 2.0 * on_grid(0.005) - on_grid(0.01);
        near(odd_and_even(&section).0, wanted, 1.0);
    }
}

#[test]
fn turned_around_and_scaled() {
    let strips = vec![track(0.0, 0.2), track(0.35, 0.3)];
    let a = over_plane(0.2, 4.4, 0.035, strips);
    let b = over_plane(0.4, 4.4, 0.07, vec![track(1.0, 0.6), track(1.9, 0.4)]);
    let (a, b) = (a.solve().unwrap(), b.solve().unwrap());
    near(a.capacitance[0][0], b.capacitance[1][1], 0.01);
    near(a.inductance[0][1], b.inductance[1][0], 0.01);
}

#[test]
fn nonsense_has_no_answer() {
    let good = over_plane(0.2, 4.4, 0.035, vec![track(0.0, 0.2)]);
    assert!(good.solve().is_some());
    assert!(Section { strips: vec![track(0.0, 0.0)], ..good.clone() }.solve().is_none());
    assert!(
        Section { strips: vec![track(0.0, 0.2), track(0.1, 0.2)], ..good.clone() }
            .solve()
            .is_none()
    );
    assert!(Section { below: Vec::new(), ..good }.solve().is_none());
}
