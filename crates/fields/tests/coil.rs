//! Flat coils against measurements and formulas.

use ecad_fields::{Area, Bar, Coil, Near};
use std::f64::consts::PI;

/// A spiral on a board. The outer sides, turns, width of the track and gap, all in millimetres.
fn spiral(sides: [f64; 2], turns: usize, width: f64, gap: f64) -> Coil {
    let step = width + gap;
    let [w, h] = sides.map(|s| s - width);
    let mut points = vec![[0.0, 0.0]];
    for i in 0..turns {
        let t = i as f64 * step;
        points.extend([[w - t, t], [w - t, h - t], [t, h - t], [t, t + step]]);
    }
    for (i, p) in points.iter_mut().enumerate().skip(1) {
        // The first side of each turn goes in from the last side of the turn before.
        if i % 4 == 1 {
            p[1] = ((i - 1) / 4) as f64 * step;
        }
    }
    let bars = points.windows(2).map(|p| Bar { from: p[0], to: p[1], height: 0.0, width }).collect();
    Coil { bars, thickness: 0.035, near: vec![] }
}

fn henries(coil: &Coil, hertz: f64) -> f64 {
    coil.impedance(hertz).im / (2.0 * PI * hertz)
}

/// Five windings on boards, measured at 50 kHz: arXiv 2507.16982, tables IV and V.
#[test]
fn windings_that_were_measured() {
    let all = [
        ([100.0, 150.0], 6, 4.0, 0.1, 6.174e-6),
        ([100.0, 163.0], 8, 4.0, 0.5, 8.402e-6),
        ([100.0, 163.0], 10, 3.0, 0.5, 13.478e-6),
        ([210.0, 266.0], 6, 5.0, 1.0, 14.396e-6),
        ([210.0, 297.0], 10, 5.0, 0.5, 32.015e-6),
    ];
    for (sides, turns, width, gap, measured) in all {
        let coil = spiral(sides, turns, width, gap);
        let off = henries(&coil, 50e3) / measured - 1.0;
        println!("{sides:?} {turns}: {:.3} uH, {:+.2} %", henries(&coil, 50e3) * 1e6, off * 100.0);
        assert!(off.abs() < 0.03, "{off}");
    }
}

#[test]
fn a_round_loop() {
    let (radius, width) = (20.0, 0.4);
    let at = |i: usize| {
        let a = 2.0 * PI * i as f64 / 72.0;
        [radius * a.cos(), radius * a.sin()]
    };
    let bars = (0..72).map(|i| Bar { from: at(i), to: at(i + 1), height: 0.0, width }).collect();
    let coil = Coil { bars, thickness: 0.035, near: vec![] };
    // At high frequency a flat strip is like a round wire of a quarter of its width and thickness.
    let formula = 4e-7 * PI * radius * 1e-3 * ((8.0 * radius / (0.25 * (width + 0.035))).ln() - 2.0);
    let off = henries(&coil, 1e9) / formula - 1.0;
    println!("{off}");
    assert!(off.abs() < 0.01);
    // At low frequency the losses are those of a wire.
    let ohms = 1.72e-5 * coil.length() / (width * 0.035);
    assert!((coil.impedance(1e3).re / ohms - 1.0).abs() < 1e-3);
}

/// A whole plane under a coil works like the coil mirrored in it.
#[test]
fn a_plane_under_a_coil() {
    let alone = spiral([30.0, 30.0], 4, 0.5, 0.5);
    let plane = Area::rectangle([-40.0, -40.0], [70.0, 70.0]);
    for deep in [1.6, 5.0] {
        let over = Coil { near: vec![Near { height: -deep, areas: vec![plane.clone()] }], ..alone.clone() };
        let mirrored = alone.bars.iter().rev().map(|b| Bar { from: b.to, to: b.from, height: -2.0 * deep, ..*b });
        let both = Coil { bars: alone.bars.iter().copied().chain(mirrored).collect(), ..alone.clone() };
        let [one, over, both] = [&alone, &over, &both].map(|c| henries(c, 13.56e6));
        println!("alone {one:e}, over a plane {over:e}, with its picture {:e}", 0.5 * both);
        assert!((over / (0.5 * both) - 1.0).abs() < 0.08);
    }
}

/// A ring of copper around a coil lets a current go around, one with a cut does not.
#[test]
fn a_ring_around_a_coil() {
    let alone = spiral([30.0, 30.0], 4, 0.5, 0.5);
    let ring = Area {
        outline: Area::rectangle([-5.0, -5.0], [35.0, 35.0]).outline,
        holes: vec![Area::rectangle([-2.0, -2.0], [32.0, 32.0]).outline],
    };
    let mut open = ring.clone();
    open.holes.push(Area::rectangle([31.5, 10.0], [35.5, 14.0]).outline);
    let with = |a: &Area| Coil { near: vec![Near { height: 0.0, areas: vec![a.clone()] }], ..alone.clone() };
    let [one, closed, open] = [&alone, &with(&ring), &with(&open)].map(|c| henries(c, 13.56e6));
    println!("alone {one:e}, in a ring {closed:e}, in an open ring {open:e}");
    assert!(closed < 0.9 * one && open > 0.97 * one);
}
