//! The loss of lines against published examples and against a second way to work it out.

use ecad_signal::field::*;
use ecad_signal::loss::Surface;
use std::f64::consts::PI;

const NEPER: f64 = 8.685_889_638;

fn section(below: f64, above: Option<f64>, copper: f64, width: f64, permittivity: f64, loss: f64) -> Section {
    let sheet = |height| Sheet { permittivity, loss, height };
    Section {
        below: vec![sheet(below)],
        above: above.map(|h| sheet(h)).into_iter().collect(),
        is_covered: above.is_some(),
        coat: None,
        copper,
        strips: vec![Strip { left: 0.0, right: width, is_ground: false }],
    }
}

/// What copper and insulation take from a signal, in decibels per metre, for a cut in millimetres.
fn loss(s: &Section, surface: Surface, hertz: f64) -> [f64; 2] {
    let (line, loss) = (s.solve().unwrap(), s.losses().unwrap());
    let (l, c) = (line.inductance[0][0], line.capacitance[0][0]);
    let ohms = (l / c).sqrt();
    let resistance = surface.square(hertz) * loss.narrow[0][0] * 1e3;
    let leaks: f64 = loss.shares.iter().map(|s| 2.0 * PI * hertz * s.loss * s.capacitance[0][0]).sum();
    [resistance / (2.0 * ohms) * NEPER, leaks * ohms / 2.0 * NEPER]
}

fn near(got: f64, wanted: f64, percent: f64) {
    let off = 100.0 * (got / wanted - 1.0);
    assert!(off.abs() < percent, "{got} instead of {wanted}, {off:.1} % off");
}

/// Pozar, Microwave Engineering, example 3.5: 3.2 mm of permittivity 2.2 between two planes, 50 ohms,
/// at 10 GHz. He gives 0.122 and 0.155 nepers per metre.
#[test]
fn between_planes() {
    let smooth = Surface { resistivity: 1.0 / 5.813e7, roughness: 0.0 };
    let s = section(1.595, Some(1.605), 0.01, 2.66, 2.2, 0.001);
    let [copper, insulation] = loss(&s, smooth, 1e10);
    println!("{copper} {insulation}");
    near(copper, 0.122 * NEPER, 3.0);
    near(insulation, 0.155 * NEPER, 1.0);
}

/// The same found in another way: the square of the current added up over all copper, also that in
/// the plane, with very fine pieces.
#[test]
fn as_the_current_says() {
    for (below, width, wanted) in [(0.2, 0.35, 2.652), (0.1, 0.15, 5.121), (1.5, 2.8, 0.430)] {
        let s = section(below, None, 0.035, width, 4.4, 0.02);
        near(s.losses().unwrap().narrow[0][0], wanted, 1.5);
    }
    // Far wider than high: half of the resistance in the track and half in the plane.
    let s = section(0.1, None, 0.035, 50.0, 4.4, 0.02);
    near(s.losses().unwrap().narrow[0][0], 2.0 / 50.0, 3.0);
}

/// Two tracks driven against each other lose more than each alone, as the current crowds between
/// them.
#[test]
fn pairs() {
    let mut s = section(0.2, None, 0.035, 0.2, 4.4, 0.02);
    let alone = s.losses().unwrap().narrow[0][0];
    s.strips.push(Strip { left: 0.3, right: 0.5, is_ground: false });
    let n = s.losses().unwrap().narrow;
    near(n[0][1], n[1][0], 0.1);
    near(n[0][0], n[1][1], 0.1);
    assert!(n[0][0] - n[0][1] > 1.02 * alone, "{n:?} {alone}");
}
