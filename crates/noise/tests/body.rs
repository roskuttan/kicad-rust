//! Against boards that others measured, and against our solver for fields in space.

use ecad_noise::body::{Cable, Direction, Driver, Ground, LIGHT, Sheet, all_around};
use ecad_sim::Complex;
use std::f64::consts::{PI, TAU};

/// What a sine of some volts does on a track along x around the middle, with 50 ohms at its right end.
fn track(hertz: f64, volts: f64, length: f64, height: f64, permittivity: f64, line: (f64, f64)) -> Vec<Driver> {
    let (ohms, speed) = line;
    let k = TAU * hertz / speed;
    let cis = |a: f64| Complex::new(a.cos(), a.sin());
    let echo = Complex::from((50.0 - ohms) / (50.0 + ohms)) * cis(-2.0 * k * length);
    let start = Complex::from(volts) / (Complex::from(1.0) + echo);
    const COUNT: usize = 20;
    let step = length / COUNT as f64;
    let one = |i: usize| {
        let x = (i as f64 + 0.5) * step;
        let (to, back) = (start * cis(-k * x), start * echo * cis(k * x));
        Driver {
            ends: [[x - (length + step) / 2.0, 0.0], [x - (length - step) / 2.0, 0.0]],
            height,
            permittivity,
            is_front: true,
            current: (to - back) * Complex::from(1.0 / ohms),
            charge: (to + back) * Complex::from(step / (ohms * speed)),
        }
    };
    (0..COUNT).map(one).collect()
}

/// On a board much smaller than a wave only the charges radiate: those of the track and the opposite ones
/// under it, as a dipole that stands on the board.
#[test]
fn a_small_board_is_a_dipole() {
    let sheet = Sheet::plain([-0.01, -0.01], [0.02, 0.02], [10, 10]);
    let hertz = 100e6;
    let (charge, height) = (1e-10, 1e-3);
    let driver = Driver {
        ends: [[-1e-3, 0.0], [1e-3, 0.0]],
        height,
        permittivity: 1.0,
        is_front: true,
        current: Complex::from(0.0),
        charge: Complex::from(charge),
    };
    let directions = all_around(24);
    let ground = Ground::new(&sheet, hertz, &directions);
    let sent = ground.alone(&[ground.push(&[driver])]);
    let own = ground.most(&sent[0]);
    let known = 1e-7 * (TAU * hertz).powi(2) * charge * height;
    assert!((own / known - 1.0).abs() < 0.05, "{own:e} {known:e}");
}

/// What the example `judge` got from the fields around a board of 100 by 40 mm with a track of 50 mm, 3 mm wide and
/// 3 mm over it in air, and a cable of 200 mm at each end: megahertz and dBuV/m, 3 m away, for 2 V behind 50 ohms.
#[test]
fn a_board_with_two_cables_as_its_fields_say() {
    const FIELDS: [(f64, f64); 6] = [(220.0, 65.7), (305.8, 82.7), (433.4, 78.4), (512.6, 86.0), (660.0, 79.5), (1100.0, 89.4)];
    let sheet = Sheet::plain([-0.05, -0.02], [0.1, 0.04], [20, 8]);
    let directions = all_around(24);
    for (mega, known) in FIELDS {
        let f = mega * 1e6;
        // What gets to the start of the line from behind 50 ohms.
        let (one, ohms) = (Complex::from(1.0), Complex::from(126.0));
        let turn = -2.0 * TAU * f / LIGHT * 0.05;
        let echo = Complex::from((50.0 - 126.0) / (50.0 + 126.0)) * Complex::new(turn.cos(), turn.sin());
        let seen = ohms * (one + echo) / (one - echo);
        let volts = 2.0 * (seen / (seen + Complex::from(50.0))).magnitude();
        let ground = Ground::new(&sheet, f, &directions);
        let push = [ground.push(&track(f, volts, 0.05, 3e-3, 1.0, (126.0, LIGHT)))];
        let cable = |side: f64| Cable { from: [side * 0.05, 0.0], to: [side * 0.25, 0.0, 0.0], radius: 5e-4 };
        let wires: Vec<_> = [1.0, -1.0].iter().filter_map(|s| ground.wire(&cable(*s))).collect();
        let sent = ground.wired(&ground.harness(wires), &[0, 1], 0.0, &push, &ground.alone(&push));
        let own = 20.0 * (ground.most(&sent[0]) / 3.0 * 1e6).log10();
        assert!((own - known).abs() < 1.2, "{mega} MHz: {own} instead of {known}");
    }
}

/// Megahertz, and what was read from the figure in dBuV/m with two cables and with one.
const SEEN: [(f64, f64, f64); 9] = [
    (110.0, 43.2, 26.8), (130.0, 42.4, 36.2), (150.0, 39.0, 41.8), (170.0, 43.0, 37.2), (190.0, 40.0, 33.0),
    (210.0, 39.5, 33.0), (230.0, 37.5, 35.3), (250.0, f64::NAN, 29.5), (270.0, f64::NAN, 27.8),
];

/// By how much the floor makes a horizontal field stronger than it is in free space 3 m away, with an antenna that
/// goes from 1 to 4 m.
fn floor(hertz: f64) -> f64 {
    let k = TAU * hertz / LIGHT;
    let at = |high: f64| {
        let (own, by) = (3f64.hypot(high - 0.8), 3f64.hypot(high + 0.8));
        let cis = |a: f64| Complex::new(a.cos(), a.sin());
        (cis(-k * own) * Complex::from(3.0 / own) - cis(-k * by) * Complex::from(3.0 / by)).magnitude()
    };
    (0..=60).map(|i| at(1.0 + 0.05 * f64::from(i))).fold(0.0, f64::max)
}

/// H. Shim and T. Hubing, "Model for estimating radiated emissions from a printed circuit board with attached cables
/// driven by voltage-driven sources", IEEE Trans. EMC 47 (2005), figure 3: a board of 178 by 102 mm, a track of
/// 102 mm that is 1 mm wide and 1.5 mm over its plane, an oscillator of 10 MHz, 50 ohms at its end, cables of 50
/// cm, 0.8 m over the floor, 3 m away, only the horizontal field. How strong and how steep the oscillator is they
/// don't say: 4 V and 3 ns are only what is usual, so the mean says less than what is up and down around it.
#[test]
fn a_board_with_cables_as_measured_in_a_test_chamber() {
    let (volts, edge) = (4.0, 3e-9);
    // By the formula of IPC for such a line.
    let line = (86.0, LIGHT / 2.95f64.sqrt());
    let sheet = Sheet::plain([-0.089, -0.051], [0.178, 0.102], [27, 15]);
    let right = Cable { from: [0.089, 0.0], to: [0.589, 0.0, 0.0], radius: 5e-4 };
    let left = Cable { from: [-0.089, 0.0], to: [-0.589, 0.0, 0.0], radius: 5e-4 };
    let seen: Vec<Direction> = all_around(36).into_iter().filter(|d| d.field[2] == 0.0 && d.from[2].abs() < 0.75).collect();
    let mut off = [Vec::new(), Vec::new()];
    for (mega, two, one) in SEEN {
        let f = mega * 1e6;
        let (n, slope) = ((mega / 10.0).round(), PI * f * edge);
        let start = 2f64.sqrt() * volts / (PI * n) * (slope.sin() / slope).abs();
        let ground = Ground::new(&sheet, f, &seen);
        let push = [ground.push(&track(f, start, 0.102, 1.5e-3, 4.3, line))];
        let alone = ground.alone(&push);
        for (i, (cables, known)) in [(vec![left, right], two), (vec![right], one)].into_iter().enumerate() {
            let wires: Vec<_> = cables.iter().filter_map(|c| ground.wire(c)).collect();
            let all: Vec<usize> = (0..wires.len()).collect();
            let sent = ground.wired(&ground.harness(wires), &all, 0.0, &push, &alone);
            let own = 20.0 * (ground.most(&sent[0]) / 3.0 * floor(f) * 1e6).log10();
            println!("{mega:4.0} MHz, {}: measured {known:5.1}, calculated {own:5.1} ({:+5.1})", ["two cables", "one"][i], own - known);
            if !known.is_nan() {
                off[i].push(own - known);
            }
        }
    }
    for (off, name) in off.iter().zip(["two cables", "one cable"]) {
        let mean = off.iter().sum::<f64>() / off.len() as f64;
        let spread = (off.iter().map(|o| (o - mean).powi(2)).sum::<f64>() / off.len() as f64).sqrt();
        println!("{name}: {mean:+.1} dB as a mean, {spread:.1} dB up and down around it");
        assert!(mean.abs() < 3.0 && spread < 5.0 && off.iter().all(|o| o.abs() < 10.0));
    }
}
