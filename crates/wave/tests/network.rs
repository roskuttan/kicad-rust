//! Networks against what theory says of them.

use ecad_signal::field::{Section, Sheet, Strip};
use ecad_signal::loss::Surface;
use ecad_wave::line::DECIBELS;
use ecad_wave::{Branch, Complex, GROUND, Line, Network, Port, Touchstone};
use std::f64::consts::{PI, TAU};

const SMOOTH: Surface = Surface { resistivity: 1.724e-8, roughness: 0.0 };

/// Tracks between two planes, in millimetres.
fn strip(tracks: &[(f64, f64)], loss: f64) -> Line {
    let sheet = Sheet { height: 0.2, permittivity: 4.0, loss };
    let strips = tracks.iter().map(|&(left, right)| Strip { left, right, is_ground: false });
    let section = Section {
        below: vec![sheet],
        above: vec![sheet],
        is_covered: true,
        coat: None,
        copper: 0.0175,
        strips: strips.collect(),
    };
    Line::of_section(&section, SMOOTH).unwrap()
}

fn near(a: f64, b: f64, part: f64) {
    assert!((a - b).abs() <= part * b.abs().max(1e-9), "{a} is not {b}");
}

#[test]
fn a_line_throws_back_what_the_book_says() {
    let line = strip(&[(0.0, 0.1)], 0.0);
    let mut net = Network::default();
    let (a, b) = (net.point(), net.point());
    let kind = net.line(line.clone());
    net.stretch(kind, 0.05, &[a], &[b]);
    let ports = [Port::new(a, 50.0), Port::new(b, 50.0)];
    let hertz = [1e6, 0.4e9, 1e9, 3.3e9, 10e9];
    for (s, &f) in net.scattering(&ports, &hertz).unwrap().iter().zip(&hertz) {
        let (z, turn) = line.at(f).single();
        // Pozar, 2.6: a line of another impedance between two equal ones.
        let step = (z - Complex::from(50.0)) / (z + Complex::from(50.0));
        let way = ecad_wave::dense::exp(turn * Complex::from(-0.05));
        let one = Complex::from(1.0);
        let below = one - step * step * way * way;
        let back = step * (one - way * way) / below;
        let through = way * (one - step * step) / below;
        assert!((s.at(0, 0) - back).magnitude() < 1e-7);
        assert!((s.at(1, 0) - through).magnitude() < 1e-7);
        assert!((s.at(1, 0) - s.at(0, 1)).magnitude() < 1e-9);
    }
}

#[test]
fn many_short_stretches_are_one_long_one() {
    let line = strip(&[(0.0, 0.1), (0.22, 0.32)], 0.02);
    let solve = |count: usize| {
        let mut net = Network::default();
        let kind = net.line(line.clone());
        let mut here = [net.point(), net.point()];
        let start = here;
        for _ in 0..count {
            let next = [net.point(), net.point()];
            net.stretch(kind, 0.08 / count as f64, &here, &next);
            here = next;
        }
        let ports = [start[0], start[1], here[0], here[1]].map(|n| Port::new(n, 50.0));
        net.scattering(&ports, &[1e3, 1e8, 5e9, 20e9]).unwrap()
    };
    for (one, many) in solve(1).iter().zip(&solve(37)) {
        let off = one.minus(many).values.iter().map(|v| v.magnitude()).fold(0.0, f64::max);
        assert!(off < 1e-6, "{off}");
        // Nothing gives more than it gets.
        for j in 0..4 {
            assert!((0..4).map(|i| one.at(i, j).magnitude().powi(2)).sum::<f64>() < 1.0);
        }
    }
}

#[test]
fn a_filter() {
    // A low pass of the third order after Butterworth, 1 GHz at 50 ohms: 1, 2, 1.
    let mut net = Network::default();
    let (a, b) = (net.point(), net.point());
    let omega = TAU * 1e9;
    let c = Branch::capacitor(1.0 / (50.0 * omega));
    net.branch(c, a, GROUND);
    net.branch(Branch::coil(2.0 * 50.0 / omega), a, b);
    net.branch(c, b, GROUND);
    let ports = [Port::new(a, 50.0), Port::new(b, 50.0)];
    for f in [0.1e9f64, 1e9, 2e9, 5e9] {
        let s = &net.scattering(&ports, &[f]).unwrap()[0];
        near(s.at(1, 0).magnitude().powi(2), 1.0 / (1.0 + (f / 1e9).powi(6)), 1e-4);
    }
}

#[test]
fn a_stub_takes_out_its_frequency() {
    // An open end is a short a quarter of a wave away from it.
    let line = strip(&[(0.0, 0.15)], 0.0);
    let hertz = 5e9;
    let quarter = PI / 2.0 / line.at(hertz).single().1.im;
    let mut net = Network::default();
    let (a, end) = (net.point(), net.point());
    let kind = net.line(line);
    net.stretch(kind, quarter, &[a], &[end]);
    let ports = [Port::new(a, 50.0), Port::new(a, 50.0)];
    let s = net.scattering(&ports, &[hertz, hertz / 50.0]).unwrap();
    assert!(s[0].at(1, 0).magnitude() < 0.1);
    assert!(s[1].at(1, 0).magnitude() > 0.99);
}

#[test]
fn loss_is_the_same_both_ways() {
    let line = strip(&[(0.0, 0.17)], 0.02);
    let mut net = Network::default();
    let (a, b) = (net.point(), net.point());
    let kind = net.line(line.clone());
    net.stretch(kind, 0.1, &[a], &[b]);
    let f = 8e9;
    let ohms = line.at(f).single().0.re;
    let s = &net.scattering(&[Port::new(a, ohms), Port::new(b, ohms)], &[f]).unwrap()[0];
    let decibels = -DECIBELS * s.at(1, 0).magnitude().ln();
    near(decibels, line.loss(f) * 0.1, 0.01);
}

#[test]
fn files_come_back_as_they_were() {
    for ports in 1..=6 {
        let value = |f: usize| {
            ecad_wave::dense::Square::from_fn(ports, |i, j| {
                Complex::new((i * 7 + j + f) as f64 * 0.01, (j * 5 + i) as f64 * -0.012)
            })
        };
        let made = Touchstone {
            hertz: vec![1e9, 2e9, 3.5e9],
            values: (0..3).map(value).collect(),
            ohms: vec![50.0; ports],
        };
        let text = made.write(&["made by a test"]);
        let read = Touchstone::read(&text, Some(ports)).unwrap();
        assert_eq!(read.hertz, made.hertz);
        for (a, b) in read.values.iter().zip(&made.values) {
            assert!(a.minus(b).values.iter().all(|v| v.magnitude() < 1e-9));
        }
    }
}

#[test]
fn reads_what_the_standard_shows() {
    // The examples of version 1.1 of the standard: one port in magnitude and angle, two ports.
    let one = "!1-port S-parameter file, single frequency point\n# MHz S MA R 50\n!freq magS11 angS11\n2.000 0.894 -12.136\n";
    let one = Touchstone::read(one, Some(1)).unwrap();
    assert_eq!(one.hertz, [2e6]);
    near(one.values[0].at(0, 0).phase(), -12.136, 1e-9);
    let two = "# GHZ S RI R 50.0\n1.0000 0.3926 -0.1211 -0.0003 -0.0021 -0.0003 -0.0021 0.3926 -0.1211\n2.0000 0.3517 -0.3054 -0.0096 -0.0298 -0.0096 -0.0298 0.3517 -0.3054\n";
    let two = Touchstone::read(two, None).unwrap();
    assert_eq!((two.ports(), two.hertz.len()), (2, 2));
    // Version 2 with the lower half and an impedance for each port.
    let new = "[Version] 2.0\n# GHz S MA R 50\n[Number of Ports] 4\n[Reference]\n50 75 0.01 0.01\n[Matrix Format] Lower\n[Number of Frequencies] 1\n[Network Data]\n5.00000 0.60 161.24 !row 1\n0.40 -42.20 0.60 161.20 !row 2\n0.42 -66.58 0.53 -79.34 0.60 161.24 !row 3\n0.53 -79.34 0.42 -66.58 0.40 -42.20 0.60 161.24 !row 4\n[End]\n";
    let new = Touchstone::read(new, None).unwrap();
    assert_eq!(new.ohms, [50.0, 75.0, 0.01, 0.01]);
    near(new.values[0].at(0, 3).magnitude(), 0.53, 1e-9);
    near(new.values[0].at(3, 2).phase(), -42.2, 1e-9);
}

#[test]
fn a_measured_part_acts_as_the_part_itself() {
    let line = strip(&[(0.0, 0.1)], 0.02);
    let hertz: Vec<f64> = (1..=40).map(|i| f64::from(i) * 0.25e9).collect();
    let mut alone = Network::default();
    let (a, b) = (alone.point(), alone.point());
    let kind = alone.line(line);
    alone.stretch(kind, 0.03, &[a], &[b]);
    let ports = [Port::new(a, 50.0), Port::new(b, 50.0)];
    let values = alone.scattering(&ports, &hertz).unwrap();
    let file = Touchstone { hertz: hertz.clone(), values, ohms: vec![50.0; 2] };
    let part = Touchstone::read(&file.write(&[]), Some(2)).unwrap();
    let mut net = Network::default();
    let (a, b) = (net.point(), net.point());
    net.measured(part.into(), &[a, b], GROUND);
    let ports = [Port::new(a, 40.0), Port::new(b, 70.0)];
    let again = net.scattering(&ports, &hertz).unwrap();
    let mut alone_ports = ports;
    alone_ports[0].at = 1;
    alone_ports[1].at = 2;
    for (x, y) in again.iter().zip(alone.scattering(&alone_ports, &hertz).unwrap()) {
        assert!(x.minus(&y).values.iter().all(|v| v.magnitude() < 1e-4));
    }
}
