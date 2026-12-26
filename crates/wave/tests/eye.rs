//! Bits through networks for which the answer is known.

use ecad_wave::time::{STEPS, follow, random_bits};
use ecad_wave::{Branch, Clocking, Complex, Eye, GROUND, Network, Port};

/// What comes through a resistor into a capacitor.
fn slow(tau: f64, clocking: &Clocking) -> Vec<Complex> {
    let mut net = Network::default();
    let at = net.point();
    net.branch(Branch::capacitor(tau / 50.0), at, GROUND);
    net.with(&[Port::new(at, 50.0)]).each(&clocking.hertz(), |s| s.driven(0)[at]).unwrap()
}

#[test]
fn a_capacitor_charges_as_it_should() {
    let clocking = Clocking::new(1e-9, 20e-12, 30e-9);
    let tau = 0.4e-9;
    let pulse = clocking.pulse(&slow(tau, &clocking));
    for (i, &volts) in pulse.iter().enumerate().take(6 * STEPS) {
        let t = (i as f64 / STEPS as f64 - 1.0) * 1e-9;
        let step = |t: f64| if t > 0.0 { 1.0 - (-t / tau).exp() } else { 0.0 };
        // The edge is rounded where it begins and ends.
        if t.abs() > 40e-12 && (t - 1e-9).abs() > 40e-12 {
            assert!((volts - (step(t) - step(t - 1e-9))).abs() < 2e-3, "{volts} at {t}");
        }
    }
}

#[test]
fn no_row_of_bits_is_worse_than_the_eye() {
    let clocking = Clocking::new(0.4e-9, 20e-12, 10e-9);
    let pulse = clocking.pulse(&slow(0.25e-9, &clocking));
    let eye = Eye::of(&clocking, &pulse, &[], false);
    // A bit alone comes to 1 - e^-1.6 at its end, and what is missing is what others still have.
    let missing = (-0.4f64 / 0.25).exp();
    let best = eye.open.iter().copied().fold(f64::MIN, f64::max);
    assert!((best - (1.0 - 2.0 * missing)).abs() < 0.03, "{best} for {}", 1.0 - 2.0 * missing);

    let bits = random_bits(6000);
    let seen = follow(&clocking, &pulse, &bits);
    let shift = (eye.delay / clocking.bit * STEPS as f64).round() as usize + STEPS;
    let (mut ones, mut zeros) = (f64::MAX, f64::MIN);
    for k in clocking.bits..bits.len() - 4 {
        let at = (k - clocking.bits) * STEPS + shift;
        if bits[k] { ones = ones.min(seen[at]) } else { zeros = zeros.max(seen[at]) }
    }
    // Random bits come near to it, but not below.
    let height = ones - zeros;
    assert!(height >= eye.height() - 1e-9 && height < eye.height() + 0.02, "{height} for {}", eye.height());
}
