//! What a track does to another one, against the exact solution of both together.

use ecad_signal::field::{Section, Sheet, Strip};
use ecad_signal::loss::Surface;
use ecad_wave::beside::{between, silence};
use ecad_wave::{Beside, Complex, Line, Network, Port};

/// Tracks 0.12 mm wide, 0.1 mm over a plane.
fn section(tracks: &[f64], is_covered: bool) -> Section {
    let sheet = |height| Sheet { permittivity: 4.2, loss: 0.015, height };
    let above = if is_covered { vec![sheet(0.018), sheet(0.2)] } else { Vec::new() };
    let strips = tracks.iter().map(|&left| Strip { left, right: left + 0.12, is_ground: false }).collect();
    Section { below: vec![sheet(0.1)], above, is_covered, coat: None, copper: 0.018, strips }
}

/// Compares the noise at one end of a quiet track. Gives the largest exact value and the largest error.
fn compare(gap: f64, is_covered: bool, at_far_end: bool, loads: [f64; 2]) -> (f64, f64) {
    const LENGTH: f64 = 0.04;
    const PIECES: usize = 40;
    let surface = Surface { resistivity: 1.8e-8, roughness: 0.5 };
    let hertz: Vec<f64> = (1..=60).map(|i| i as f64 * 1e8).collect();
    let both = section(&[0.0, 0.12 + gap], is_covered);

    let mut exact = Network::default();
    let coupled = Line::of_section(&both, surface).expect("a line");
    let line = exact.line(coupled.clone());
    let points: Vec<usize> = (0..4).map(|_| exact.point()).collect();
    exact.stretch(line, LENGTH, &points[..2], &points[2..]);
    let ports: Vec<Port> = [0, 2, 1, 3].iter().map(|&i| Port::new(points[i], loads[i % 2])).collect();
    let ear = if at_far_end { points[3] } else { points[1] };
    let one = |s: &mut ecad_wave::Solved| s.fed(&[(points[0], 1.0 / loads[0])])[ear];
    let exact = exact.with(&ports).each(&hertz, one).expect("a solution");

    // The same with each track alone, in short pieces.
    let alone = |ohms: f64, fed: usize, amps: f64| {
        let mut n = Network::default();
        let line = n.line(Line::of_section(&section(&[0.0], is_covered), surface).expect("a line"));
        let points: Vec<usize> = (0..=PIECES).map(|_| n.point()).collect();
        let each = LENGTH / PIECES as f64;
        let stretches: Vec<usize> = points.windows(2).map(|p| n.stretch(line, each, &p[..1], &p[1..])).collect();
        let ports = [Port::new(points[0], ohms), Port::new(points[PIECES], ohms)];
        let of = |s: &mut ecad_wave::Solved| {
            let volts = s.fed(&[(points[fed], amps)]);
            stretches.iter().map(|&i| s.along(i, &volts)[0]).collect::<Vec<_>>()
        };
        let all = n.with(&ports).each(&hertz, of).expect("a solution");
        (0..PIECES).map(|i| all.iter().map(|w| w[i]).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let sent = alone(loads[0], 0, 1.0 / loads[0]);
    let heard = alone(loads[1], if at_far_end { PIECES } else { 0 }, 1.0);
    let beside = Beside { metres: LENGTH / PIECES as f64, is_along: true };
    let between = between(&coupled, 0, 1, &hertz);
    let mut out = silence(&hertz);
    sent.iter().zip(&heard).for_each(|(s, h)| beside.add(&between, s, h, &mut out));
    let most = |v: &mut dyn Iterator<Item = Complex>| v.map(|c| c.magnitude()).fold(0.0, f64::max);
    (most(&mut exact.iter().copied()), most(&mut exact.iter().zip(&out).map(|(a, b)| *a - *b)))
}

/// What the disturbed track gives back is left out, so tracks close to each other are off by more: by
/// about the square of what comes over.
#[test]
fn noise_of_a_neighbour_is_that_of_both_together() {
    for is_covered in [false, true] {
        for at_far_end in [false, true] {
            for loads in [[50.0, 50.0], [34.0, 48.0]] {
                // Gaps as wide as a track, twice as wide and four times: allowed parts of the noise.
                for (gap, allowed) in [(0.12, 0.14), (0.25, 0.06), (0.5, 0.06)] {
                    let (most, error) = compare(gap, is_covered, at_far_end, loads);
                    println!("gap {gap} covered {is_covered} far {at_far_end} {loads:?}: {most:.4} off by {error:.5}");
                    // Next to nothing arrives at the far end between planes, so that is held against the signal.
                    let error_of_signal = 0.008;
                    assert!(error < (allowed * most).max(error_of_signal), "{error} of {most}");
                }
            }
        }
    }
}
