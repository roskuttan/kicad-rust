//! The meandered antenna of Cypress (AN91445, figures 10, 13, 15 and 25), of which measured curves are
//! published for three sizes of its ground and lengths for four thicknesses of the board.
//!
//!     cargo run --release -p ecad-fields --example mifa [STEP_MM]

use ecad_fields::{Area, Copper, Feed, Flat, Layer, Post, Run};
use std::time::Instant;

const MIL: f64 = 0.0254;

/// How the end of the wire is made: a tip along the top edge, or a last leg cut short.
#[derive(Clone, Copy)]
enum End {
    Tip(f64),
    Leg(f64),
}

struct Case {
    name: &'static str,
    /// Of the board, and from its left edge to the feeding line, and up to the ground's edge.
    size: [f64; 2],
    left: f64,
    ground: f64,
    thick: f64,
    end: End,
    measured: f64,
}

fn flat(c: &Case, step: f64) -> Flat {
    let r = |x0: f64, y0: f64, x1: f64, y1: f64| Area::rectangle([x0 * MIL, y0 * MIL], [x1 * MIL, y1 * MIL]);
    let mut top = vec![
        r(0.0, 0.0, 20.0, 280.0),
        r(0.0, 260.0, 65.0, 280.0),
        r(45.0, 110.0, 65.0, 280.0),
        r(45.0, 110.0, 110.0, 130.0),
        r(90.0, 110.0, 110.0, 280.0),
        r(90.0, 260.0, 155.0, 280.0),
        r(135.0, 110.0, 155.0, 280.0),
        r(135.0, 110.0, 200.0, 130.0),
        r(180.0, 110.0, 200.0, 280.0),
        r(180.0, 260.0, 245.0, 280.0),
        r(225.0, 110.0, 245.0, 280.0),
        r(225.0, 110.0, 290.0, 130.0),
        // The way to ground.
        r(20.0, 30.0, 293.0, 50.0),
    ];
    match c.end {
        End::Tip(long) => top.extend([r(270.0, 110.0, 290.0, 280.0), r(270.0, 260.0, 270.0 + long, 280.0)]),
        End::Leg(long) => top.push(r(270.0, 110.0, 290.0, 110.0 + long)),
    }
    // The feeding line: 50 ohms, with 12 mils to the ground on both sides, and a source at its end.
    let w = match c.thick {
        t if t > 1.4 => 65.0,
        t if t > 1.1 => 57.0,
        t if t > 0.6 => 45.0,
        _ => 28.0,
    };
    let (a, b) = (10.0 - w / 2.0, 10.0 + w / 2.0);
    let taper = vec![[a, -200.0], [b, -200.0], [b, -40.0], [20.0, 0.0], [0.0, 0.0], [a, -40.0]];
    top.push(Area { outline: taper.into_iter().map(|p| [p[0] * MIL, p[1] * MIL]).collect(), holes: vec![] });
    let (left, right) = (-c.left / MIL, (c.size[0] - c.left) / MIL);
    let (low, high) = (-c.ground / MIL, (c.size[1] - c.ground) / MIL);
    top.extend([
        r(left, -200.0, a - 12.0, 0.0), r(b + 12.0, -200.0, right, 0.0),
        r(left, low, right, -250.0),
    ]);
    // One area, or there would be edges in the middle of the ground.
    top.extend([r(left, -260.0, a - 12.0, -190.0), r(b + 12.0, -260.0, right, -190.0)]);
    let mut bottom = vec![r(left, low, right, 0.0), r(62.0, -10.0, right, 60.0)];
    // The cable to the analyzer, as wide as its shield.
    if let Some(long) = std::env::var("CABLE").ok().and_then(|v| v.parse::<f64>().ok()) {
        bottom.push(r(-10.0, low - long / MIL, 40.0, low + 40.0));
    }
    let mut posts = vec![Post { at: [283.0 * MIL, 40.0 * MIL], from: 0.0, to: c.thick }];
    for x in (0..60).map(|i| left + 20.0 + 40.0 * f64::from(i)).filter(|&x| x < right - 10.0) {
        if x < a - 25.0 || x > b + 25.0 {
            posts.push(Post { at: [x * MIL, -18.0 * MIL], from: 0.0, to: c.thick });
        }
        for y in (0..30).map(|i| -100.0 - 80.0 * f64::from(i)).filter(|&y| y > low + 20.0) {
            if x < a - 25.0 || x > b + 25.0 || y < -265.0 {
                posts.push(Post { at: [x * MIL, y * MIL], from: 0.0, to: c.thick });
            }
        }
    }
    let y = -190.0 * MIL;
    let feed = Feed { from: [10.0 * MIL, y, 0.0], to: [10.0 * MIL, y, c.thick], half: [w / 2.0 * MIL - step / 3.0, 0.0], ohms: 50.0 };
    let board = vec![r(left, low, right, high)];
    Flat {
        layers: vec![Layer { shape: board, from: 0.0, to: c.thick, permittivity: 4.3, loss: 0.02 }],
        copper: vec![Copper { height: 0.0, areas: bottom }, Copper { height: c.thick, areas: top }],
        posts,
        feeds: vec![feed],
        near: [[-10.0 * MIL, -20.0 * MIL], [440.0 * MIL, 285.0 * MIL]],
        steps: [step, 1.5],
        hertz: [1.5e9, 3.5e9],
        square: 0.013,
    }
}

fn main() {
    let step: f64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(0.3);
    let ghz = |f: f64| f / 1e9;
    let cases = [
        // Sizes taken off the photograph, by the 11.1 mm of the antenna.
        Case { name: "small ground", size: [20.0, 14.5], left: 6.0, ground: 7.0, thick: 1.57, end: End::Tip(165.0), measured: 2.45 },
        Case { name: "middle ground", size: [26.0, 20.0], left: 11.5, ground: 12.5, thick: 1.57, end: End::Tip(165.0), measured: 2.335 },
        Case { name: "large ground", size: [45.5, 32.0], left: 11.0, ground: 24.5, thick: 1.57, end: End::Tip(165.0), measured: 2.19 },
        Case { name: "0.4 mm board", size: [45.5, 32.0], left: 11.0, ground: 24.5, thick: 0.406, end: End::Tip(353.0), measured: 2.44 },
        Case { name: "0.8 mm board", size: [45.5, 32.0], left: 11.0, ground: 24.5, thick: 0.787, end: End::Tip(165.0), measured: 2.44 },
        Case { name: "1.2 mm board", size: [45.5, 32.0], left: 11.0, ground: 24.5, thick: 1.194, end: End::Tip(125.0), measured: 2.44 },
        Case { name: "1.6 mm board", size: [45.5, 32.0], left: 11.0, ground: 24.5, thick: 1.57, end: End::Leg(115.0), measured: 2.44 },
    ];
    let wanted = std::env::args().nth(2);
    for c in cases.iter().filter(|c| wanted.as_ref().is_none_or(|w| c.name.contains(w.as_str()))) {
        let start = Instant::now();
        let flat = flat(c, step);
        let scene = flat.scene();
        let size = [0, 1, 2].map(|d| scene.axes[d].len());
        let mut run = Run::new(&scene, 0, flat.hertz[0], flat.hertz[1]);
        run.settle(40.0, &mut |_| true);
        let hertz: Vec<f64> = (0..=300).map(|i| 1.8e9 + 5e6 * f64::from(i)).collect();
        let answer = run.answer(&hertz);
        let decibels: Vec<f64> = answer.out[0].iter().map(|r| 20.0 * r.magnitude().log10()).collect();
        if std::env::var("LOOK").is_ok() {
            use ecad_sim::Complex;
            let one = Complex::from(1.0);
            for i in (0..hertz.len()).step_by(20) {
                let z = (one + answer.out[0][i]) / (one - answer.out[0][i]) * Complex::from(50.0);
                println!("  {:.2} GHz {:7.1} {:+7.1}j  {:.2} dB", hertz[i] / 1e9, z.re, z.im, decibels[i]);
            }
            println!("  x {:.2?}\n  y {:.2?}\n  z {:.2?}", scene.axes[0].0, scene.axes[1].0, scene.axes[2].0);
        }
        let best = (0..hertz.len()).min_by(|&a, &b| decibels[a].total_cmp(&decibels[b])).unwrap();
        let good: Vec<f64> = hertz.iter().zip(&decibels).filter(|d| *d.1 <= -10.0).map(|d| *d.0).collect();
        let wide = good.first().zip(good.last()).map_or(0.0, |(a, b)| (b - a) / 1e6);
        println!(
            "{:<14} {:.3} GHz, measured {:.3} ({:+.1} %); {:.1} dB, {wide:.0} MHz wide; {size:?} {} steps {:.1} s",
            c.name, ghz(hertz[best]), c.measured, (ghz(hertz[best]) / c.measured - 1.0) * 100.0, decibels[best],
            answer.steps, start.elapsed().as_secs_f64(),
        );
    }
}
