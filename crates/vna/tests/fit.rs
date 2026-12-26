//! Parts that match, against what follows from formulas.

use ecad_vna::{Fit, Part, fit};
use ecad_wave::dense::Square;
use ecad_wave::touchstone::reflection;
use ecad_wave::{Complex, Touchstone};
use std::f64::consts::TAU;

const BAND: [f64; 2] = [2400e6, 2483.5e6];

/// An antenna of some impedance, with a coil or capacitor in it that makes it ring.
fn antenna(ohms: f64, henries: f64, farads: f64) -> Touchstone {
    let hertz: Vec<f64> = (0..=200).map(|i| 1.5e9 + 1e7 * f64::from(i)).collect();
    let one = |&f: &f64| {
        let z = Complex::new(ohms, TAU * f * henries - if farads > 0.0 { 1.0 / (TAU * f * farads) } else { 0.0 });
        Square { size: 1, values: vec![reflection(z, 50.0)] }
    };
    Touchstone { values: hertz.iter().map(one).collect(), hertz, ohms: vec![50.0] }
}

#[test]
fn a_perfect_antenna_needs_nothing() {
    let (on, spots) = Fit::beside(&antenna(50.0, 0.0, 0.0), BAND, 50.0);
    let best = fit(&on, &spots).unwrap();
    assert_eq!(best.parts, [Part::None; 3]);
    assert!(best.least > 0.99, "{best:?}");
}

#[test]
fn a_low_resistance_gets_a_coil_and_a_capacitor() {
    let (on, spots) = Fit::beside(&antenna(12.5, 0.0, 0.0), BAND, 50.0);
    let bare = on.judge(&spots, &[Part::None; 3]);
    // Of 12.5 ohms at 50, 64 % take part.
    assert!((bare.least - 0.64).abs() < 0.01, "{bare:?}");
    let best = fit(&on, &spots).unwrap();
    println!("{best:?}");
    // By the formulas for an L: 21.7 ohms in the line, which is 1.41 nH, and 28.9 ohms to ground, 2.26 pF.
    // The other way around, 21.7 ohms are 3.0 pF, and 28.9 ohms 1.88 nH.
    let is_near = |p: Part, henries: f64, farads: f64| match p {
        Part::Coil(l) => (l / henries - 1.0).abs() < 0.35,
        Part::Capacitor(c) => (c / farads - 1.0).abs() < 0.35,
        Part::None => false,
    };
    assert!(is_near(best.parts[1], 1.41e-9, 3.0e-12) && is_near(best.parts[2], 1.88e-9, 2.26e-12), "{best:?}");
    assert!(best.least > 0.9 && best.least_real > 0.88);
    // Followed from the antenna to the chip, it comes to about 50 ohms.
    let steps = on.steps(&spots, &best.parts);
    assert_eq!(steps.len(), 3);
    assert!((steps[0].re - 12.5).abs() < 0.01 && on.back_of(steps[2]).magnitude() < 0.2, "{steps:?}");
}

#[test]
fn a_coil_in_the_antenna_is_taken_away() {
    // Of 50 ohms, but with 60 ohms of a coil: 1 pF in the line takes that away.
    let (on, spots) = Fit::beside(&antenna(50.0, 3.9e-9, 0.0), BAND, 50.0);
    let best = fit(&on, &spots).unwrap();
    println!("{best:?}");
    let used: Vec<&Part> = best.parts.iter().filter(|p| **p != Part::None).collect();
    assert!(matches!(used[..], [Part::Capacitor(c)] if (0.9e-12..1.4e-12).contains(c)), "{best:?}");
    assert!(best.least > 0.97);
}
