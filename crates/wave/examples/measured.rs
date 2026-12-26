//! Lines on a real board, measured with a network analyzer, against the calculation.
//!
//! `cargo run --release -p ecad-wave --example measured FOLDER`, with the folder
//! `doc/source/examples/networktheory` of the sources of scikit-rf 1.1.0 (on PyPI). Its authors milled
//! these lines into FR-4 and measured them up to 10 GHz. Nobody knows the permittivity and loss of
//! that FR-4, so they are found from the plain track of 3 mm. All the rest is then foretold with them.

use ecad_signal::field::{Section, Sheet, Strip};
use ecad_signal::loss::Surface;
use ecad_wave::line::DECIBELS;
use ecad_wave::{Complex, Line, Network, Node, Port, Touchstone};
use std::path::Path;

/// Rolled copper, as their notebook has it.
const SURFACE: Surface = Surface { resistivity: 1.712e-8, roughness: 0.15 };
const HERTZ: [f64; 9] = [0.1e9, 0.3e9, 0.5e9, 1e9, 2e9, 3e9, 5e9, 7e9, 9e9];

fn track(width: f64, beside: Option<f64>, height: f64, [permittivity, loss]: [f64; 2]) -> Line {
    let mut strips = vec![Strip { left: 0.0, right: width, is_ground: false }];
    if let Some(gap) = beside {
        strips.insert(0, Strip { left: -gap - 15.0, right: -gap, is_ground: true });
        strips.push(Strip { left: width + gap, right: width + gap + 15.0, is_ground: true });
    }
    let section = Section {
        below: vec![Sheet { height, permittivity, loss }],
        above: Vec::new(),
        is_covered: false,
        coat: None,
        copper: 0.05,
        strips,
    };
    Line::of_section(&section, SURFACE).expect("a line")
}

/// How a wave fades and turns on the difference of two lines, whatever their connectors do. In nepers
/// and radians for each metre.
fn turn(short: &Touchstone, long: &Touchstone, metres: f64, hertz: f64, near: Complex) -> Complex {
    let chain = |t: &Touchstone| {
        // Waves on the left side by those on the right side.
        let s = t.at(hertz).unwrap();
        let (a, b, c, d) = (s.at(0, 0), s.at(0, 1), s.at(1, 0), s.at(1, 1));
        let one = Complex::from(1.0) / c;
        [one, -d * one, a * one, b - a * d * one]
    };
    let [a, b, c, d] = chain(short);
    let long = chain(long);
    // The trace of long times the inverse of short is twice the cosine of what lies between.
    let by = a * d - b * c;
    let half = (long[0] * d - long[1] * c + long[3] * a - long[2] * b) / by / Complex::from(2.0);
    let root = ecad_wave::dense::sqrt(half * half - Complex::from(1.0));
    let up = if (half + root).magnitude() > (half - root).magnitude() { half + root } else { half - root };
    // Which turn it is tells the calculation, which is off by far less than one.
    let angle = up.phase().to_radians();
    let full = std::f64::consts::TAU;
    let turns = ((near.im * metres - angle) / full).round();
    Complex::new(up.magnitude().ln() / metres, (angle + turns * full) / metres)
}

fn compare(name: &str, line: &Line, files: [&Touchstone; 2]) -> [f64; 2] {
    println!("{name}\n   GHz   permittivity seen           loss, dB for 10 cm");
    let mut worst = [0.0f64; 2];
    for hertz in HERTZ {
        let made = line.at(hertz).single().1;
        let real = turn(files[0], files[1], 0.1, hertz, made);
        let seen = |t: Complex| (t.im * ecad_signal::field::LIGHT / (std::f64::consts::TAU * hertz)).powi(2);
        let off = 100.0 * (seen(made) / seen(real) - 1.0);
        let less = 100.0 * (made.re / real.re - 1.0);
        println!(
            "{:6.1}   {:.3} for {:.3} {off:+5.1} %   {:6.3} for {:6.3} {less:+5.0} %",
            hertz / 1e9, seen(made), seen(real), made.re * DECIBELS / 10.0, real.re * DECIBELS / 10.0
        );
        if hertz >= 0.3e9 && hertz <= 5e9 {
            worst = [worst[0].max(off.abs()), worst[1].max(less.abs())];
        }
    }
    println!("from 0.3 to 5 GHz at most {:.1} % and {:.0} % off\n", worst[0], worst[1]);
    worst
}

/// The permittivity and loss that suit a plain track the best.
fn fit(files: [&Touchstone; 2], height: f64) -> [f64; 2] {
    let hertz: Vec<f64> = (3..=30).map(|i| f64::from(i) * 0.1e9).collect();
    let off = |material: [f64; 2]| {
        let line = track(3.0, None, height, material);
        let each = hertz.iter().map(|&f| {
            let made = line.at(f).single().1;
            let real = turn(files[0], files[1], 0.1, f, made);
            [made.im / real.im - 1.0, made.re / real.re - 1.0]
        });
        let each: Vec<[f64; 2]> = each.collect();
        // The middle one, as connectors that are not quite alike disturb some frequencies.
        [0, 1].map(|i| {
            let mut all: Vec<f64> = each.iter().map(|e| e[i]).collect();
            all.sort_by(f64::total_cmp);
            all[all.len() / 2]
        })
    };
    let mut material = [4.4, 0.017];
    for _ in 0..6 {
        let [slow, lossy] = off(material);
        material = [material[0] * (1.0 - 2.2 * slow), material[1] * (1.0 - 1.1 * lossy)];
    }
    material
}

/// One connector as a short line, in picoseconds and ohms.
fn with_connectors(parts: &[(Line, f64)], [late, ohms]: [f64; 2], hertz: &[f64]) -> Vec<[Complex; 2]> {
    let mut net = Network::default();
    let ends: [Node; 2] = [net.point(), net.point()];
    let connector = |net: &mut Network, from: Node| {
        // A ladder of coils and capacitors, far finer than any wavelength here.
        let mut here = from;
        for _ in 0..12 {
            let next = net.point();
            let time = late * 1e-12 / 12.0;
            net.branch(ecad_wave::Branch::coil(time * ohms), here, next);
            net.branch(ecad_wave::Branch::capacitor(time / ohms), next, ecad_wave::GROUND);
            here = next;
        }
        here
    };
    let mut here = connector(&mut net, ends[0]);
    for (line, millimetres) in parts {
        let next = net.point();
        let kind = net.line(line.clone());
        net.stretch(kind, millimetres * 1e-3, &[here], &[next]);
        here = next;
    }
    let last = connector(&mut net, ends[1]);
    net.branch(ecad_wave::Branch::resistor(1e-3), here, last);
    let s = net.scattering(&ends.map(|n| Port::new(n, 50.0)), hertz).expect("a solution");
    s.iter().map(|s| [s.at(0, 0), s.at(1, 0)]).collect()
}

fn main() {
    let folder = std::env::args().nth(1).expect("the folder with the measurements");
    let load = |name: &str| {
        let text = std::fs::read_to_string(Path::new(&folder).join(name)).expect(name);
        Touchstone::read(&text, ecad_wave::touchstone::ports_by_name(name)).expect(name)
    };
    let [msl100, msl200, cpw100, cpw200] = ["MSL100.s2p", "MSL200.s2p", "CPWG100.s2p", "CPWG200.s2p"].map(load);
    let material = fit([&msl100, &msl200], 1.55);
    println!("FR-4 of 2017: permittivity {:.3}, loss {:.4}, both at 1 GHz\n", material[0], material[1]);
    compare("Track of 3 mm, which the material comes from", &track(3.0, None, 1.55, material), [&msl100, &msl200]);
    compare(
        "Foretold: track of 1.7 mm with ground 0.5 mm beside it",
        &track(1.7, Some(0.5), 1.55, material),
        [&cpw100, &cpw200],
    );

    let more = "tdr_measurement_vs_simulation/measurement/P1-MSL_";
    let [thru, long, stepped] = ["Thru_100-P2.s2p", "Thru_200-P2.s2p", "Stepped_140-P2.s2p"].map(|n| load(&format!("{more}{n}")));
    let material = fit([&thru, &long], 1.55);
    println!("FR-4 of 2018: permittivity {:.3}, loss {:.4}\n", material[0], material[1]);
    let line = |width: f64| track(width, None, 1.55, material);
    // The connectors come from the plain track as well.
    let hertz: Vec<f64> = (1..=100).map(|i| f64::from(i) * 0.05e9).collect();
    let off = |made: &[[Complex; 2]], real: &Touchstone| -> [f64; 2] {
        let each = made.iter().zip(&hertz).map(|(m, &f)| {
            let r = real.at(f).unwrap();
            [(m[0] - r.at(0, 0)).magnitude(), (m[1] - r.at(1, 0)).magnitude()]
        });
        let sum = each.fold([0.0, 0.0], |s, e| [s[0] + e[0] * e[0], s[1] + e[1] * e[1]]);
        sum.map(|s| (s / hertz.len() as f64).sqrt())
    };
    let plain = [(line(3.0), 100.0)];
    let mut best = ([f64::MAX; 2], [0.0; 2]);
    for late in (20..=70).step_by(2) {
        for ohms in (40..=70).step_by(1) {
            let connector = [f64::from(late), f64::from(ohms)];
            let is = off(&with_connectors(&plain, connector, &hertz), &thru);
            if is[0] + is[1] < best.0[0] + best.0[1] {
                best = (is, connector);
            }
        }
    }
    println!("connectors: {} ps, {} ohms; plain track then off by {:.3} in S11, {:.3} in S21", best.1[0], best.1[1], best.0[0], best.0[1]);
    let steps = [(line(3.0), 50.0), (line(8.0), 20.0), (line(1.0), 20.0), (line(3.0), 50.0)];
    let made = with_connectors(&steps, best.1, &hertz);
    let is = off(&made, &stepped);
    println!("Foretold: 3 mm, 8 mm, 1 mm and 3 mm wide in a row, up to 5 GHz off by {:.3} in S11, {:.3} in S21", is[0], is[1]);
    println!("   GHz    S11 dB            S21 dB");
    for (m, &f) in made.iter().zip(&hertz).skip(4).step_by(5) {
        let r = stepped.at(f).unwrap();
        let db = |v: Complex| 20.0 * v.magnitude().log10();
        println!("{:6.2}   {:6.1} for {:6.1}   {:6.2} for {:6.2}", f / 1e9, db(m[0]), db(r.at(0, 0)), db(m[1]), db(r.at(1, 0)));
    }
}
