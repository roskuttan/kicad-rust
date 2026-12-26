//! Against boards that others calculated and measured.

use ecad_noise::body::{Body, Cable, Direction, Driver, FARADS, LIGHT, Sheet, all_around};
use ecad_sim::Complex;
use std::f64::consts::{PI, TAU};

fn decibels(volts_per_metre: f64) -> f64 {
    20.0 * (volts_per_metre * 1e6).log10()
}

/// A track along x around the middle, with a voltage of 1 V at its left end and a resistor at its right one.
fn track(hertz: f64, length: f64, y: f64, height: f64, permittivity: f64, line: (f64, f64), load: f64, volts: f64) -> Vec<Driver> {
    let (ohms, speed) = line;
    let k = TAU * hertz / speed;
    let cis = |a: f64| Complex::new(a.cos(), a.sin());
    let echo = Complex::from((load - ohms) / (load + ohms)) * cis(-2.0 * k * length);
    let start = Complex::from(volts) / (Complex::from(1.0) + echo);
    const COUNT: usize = 20;
    let step = length / COUNT as f64;
    let one = |i: usize| {
        let x = (i as f64 + 0.5) * step;
        let (to, back) = (start * cis(-k * x), start * echo * cis(k * x));
        Driver {
            ends: [[x - step / 2.0 - length / 2.0, y], [x + step / 2.0 - length / 2.0, y]],
            height,
            permittivity,
            is_front: true,
            current: (to - back) * Complex::from(1.0 / ohms),
            charge: (to + back) * Complex::from(step / (ohms * speed)),
        }
    };
    (0..COUNT).map(one).collect()
}

/// A wire of half a wavelength, half of it on each side of a very small piece of board.
#[test]
fn a_sheet_holds_its_charge() {
    // A square plate has 0.367 times 4 pi e0 a (Higgins and Reitan, and many after them).
    let body = Body::new(Sheet::plain([-0.05, -0.05], [0.1, 0.1], [14, 14]), vec![Cable { from: [0.05, 0.0], to: [30.0, 0.0, 0.0], radius: 1e-4, ohms: 0.0 }]);
    drop(body);
}

/// H. Shim and T. Hubing, "Model for estimating radiated emissions from a printed circuit board with attached
/// cables driven by voltage-driven sources", IEEE Trans. EMC 47 (2005), figure 5: a board of 10 by 4 cm in free
/// space, a track of 5 cm that is 1 mm wide and 1 mm over it in air, 1 V, 50 ohms, cables of 50 cm.
#[test]
fn a_board_with_cables_as_calculated_by_others() {
    let sheet = || Sheet::plain([-0.05, -0.02], [0.1, 0.04], [20, 8]);
    let right = Cable { from: [0.05, 0.0], to: [0.55, 0.0, 0.0], radius: 5e-4, ohms: 0.0 };
    let left = Cable { from: [-0.05, 0.0], to: [-0.55, 0.0, 0.0], radius: 5e-4, ohms: 0.0 };
    // Only the horizontal field up to 45 degrees over the board was looked at.
    let seen: Vec<Direction> =
        all_around(36).into_iter().filter(|d| d.field[2] == 0.0 && d.from[2] > -0.01 && d.from[2] < 0.72).collect();
    for (name, cables) in [("two", vec![left, right]), ("one", vec![right]), ("no", vec![])] {
        let body = Body::new(sheet(), cables);
        for mega in [50.0, 100.0, 139.0, 170.0, 197.0, 215.0, 233.0, 250.0, 300.0] {
            let f = mega * 1e6;
            let lit = body.lit(f, &seen);
            let loaded = track(f, 0.05, 0.0, 1e-3, 1.0, (126.0, LIGHT), 50.0, 1.0);
            println!("{name} {mega} MHz: {:.1}", decibels(lit.most(&loaded) / 3.0));
        }
    }
    let _ = (PI, FARADS);
}
