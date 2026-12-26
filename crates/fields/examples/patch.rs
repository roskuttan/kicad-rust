//! The rectangular patch that Sheen and others measured (IEEE Trans. MTT 38, 1990), which many have
//! calculated since: 12.45 by 16 mm on 0.794 mm of a permittivity of 2.2, fed beside its middle. It rings at
//! 7.6 and 18.3 GHz.  And the inverted F of Cypress (AN91445, figure 16), measured at 2.44 GHz.
//!
//!     cargo run --release -p ecad-fields --example patch [STEP_MM]

use ecad_fields::{Area, Copper, Feed, Flat, Layer, Post, Run};
use std::time::Instant;

fn patch(step: f64) -> Flat {
    let r = |a, b, c, d| Area::rectangle([a, b], [c, d]);
    let board = r(-12.0, -24.0, 24.5, 28.0);
    let line = [2.09, 2.09 + 2.46];
    // The line and the patch as one, or their common side would count as an edge.
    let top = Area {
        outline: vec![
            [0.0, 0.0], [line[0], 0.0], [line[0], -20.0], [line[1], -20.0], [line[1], 0.0],
            [12.45, 0.0], [12.45, 16.0], [0.0, 16.0],
        ],
        holes: vec![],
    };
    let middle = (line[0] + line[1]) / 2.0;
    let at = -20.0 + step / 3.0;
    Flat {
        layers: vec![Layer { shape: vec![board.clone()], from: 0.0, to: 0.794, permittivity: 2.2, loss: 0.0009 }],
        copper: vec![Copper { height: 0.0, areas: vec![board] }, Copper { height: 0.794, areas: vec![top] }],
        posts: vec![],
        feeds: vec![Feed { from: [middle, at, 0.0], to: [middle, at, 0.794], half: [1.23 - step / 3.0, 0.0], ohms: 50.0 }],
        near: [[-0.5, -20.0], [13.0, 16.5]],
        steps: [step, 1.0],
        hertz: [5e9, 20e9],
        square: 0.03,
    }
}

fn inverted_f(step: f64, size: [f64; 2]) -> Flat {
    const MIL: f64 = 0.0254;
    let area = |p: &[[f64; 2]]| Area { outline: p.iter().map(|p| [p[0] * MIL, p[1] * MIL]).collect(), holes: vec![] };
    let r = |a: f64, b: f64, c: f64, d: f64| area(&[[a, b], [c, b], [c, d], [a, d]]);
    // Left leg to ground, 20 mils beside it the feed, and an arm of 748 mils on top. Widths of the legs
    // are taken off the drawing.
    let (w, legs) = (65.0, 80.0);
    let (left, right) = (-70.0, size[0] / MIL - 70.0);
    let low = -size[1] / MIL;
    let feed = [legs + 20.0, 2.0 * legs + 20.0];
    let middle = (feed[0] + feed[1]) / 2.0;
    let (a, b) = (middle - w / 2.0, middle + w / 2.0);
    let top = area(&[
        [0.0, -10.0], [legs, -10.0], [legs, 95.0], [feed[0], 95.0], [feed[0], 0.0], [a, -60.0], [a, -250.0],
        [b, -250.0], [b, -60.0], [feed[1], 0.0], [feed[1], 95.0], [748.0, 95.0], [748.0, 160.0], [0.0, 160.0],
    ]);
    let ground = area(&[
        [left, low], [right, low], [right, 0.0], [feed[1] + 12.0, 0.0], [b + 12.0, -60.0], [b + 12.0, -310.0],
        [a - 12.0, -310.0], [a - 12.0, -60.0], [feed[0] - 12.0, 0.0], [left, 0.0],
    ]);
    let thick = 1.57;
    let mut posts = Vec::new();
    for x in (0..80).map(|i| left + 20.0 + 40.0 * f64::from(i)).filter(|&x| x < right - 10.0) {
        for y in (0..40).map(|i| -20.0 - 80.0 * f64::from(i)).filter(|&y| y > low + 20.0) {
            if x < a - 30.0 || x > b + 30.0 || y < -330.0 {
                posts.push(Post { at: [x * MIL, y * MIL], from: 0.0, to: thick });
            }
        }
    }
    let at = -250.0 * MIL + step / 3.0;
    Flat {
        layers: vec![Layer { shape: vec![r(left, low, right, 180.0)], from: 0.0, to: thick, permittivity: 4.3, loss: 0.02 }],
        copper: vec![Copper { height: 0.0, areas: vec![r(left, low, right, 0.0)] }, Copper { height: thick, areas: vec![top, ground] }],
        posts,
        feeds: vec![Feed { from: [middle * MIL, at, 0.0], to: [middle * MIL, at, thick], half: [w / 2.0 * MIL - step / 3.0, 0.0], ohms: 50.0 }],
        near: [[-10.0 * MIL, -20.0 * MIL], [760.0 * MIL, 165.0 * MIL]],
        steps: [step, 1.5],
        hertz: [1.5e9, 4e9],
        square: 0.013,
    }
}

fn show(name: &str, flat: &Flat, from: f64, to: f64) {
    let start = Instant::now();
    let scene = flat.scene();
    let mut run = Run::new(&scene, 0, flat.hertz[0], flat.hertz[1]);
    run.settle(40.0, &mut |_| true);
    let hertz: Vec<f64> = (0..=400).map(|i| from + (to - from) * f64::from(i) / 400.0).collect();
    let answer = run.answer(&hertz);
    let decibels: Vec<f64> = answer.out[0].iter().map(|r| 20.0 * r.magnitude().log10()).collect();
    println!("{name}: {} cells, {} steps, {:.1} s, unknown {:.0} dB", run.cells(), answer.steps, start.elapsed().as_secs_f64(), answer.left);
    for i in 1..hertz.len() - 1 {
        if decibels[i] < -4.0 && decibels[i] <= decibels[i - 1] && decibels[i] < decibels[i + 1] {
            let low = (0..i).rev().find(|&j| decibels[j] > -10.0).unwrap_or(0);
            let high = (i..hertz.len()).find(|&j| decibels[j] > -10.0).unwrap_or(hertz.len() - 1);
            let wide = if decibels[i] < -10.0 { (hertz[high] - hertz[low]) / 1e6 } else { 0.0 };
            println!("  dip at {:.3} GHz, {:.1} dB, {wide:.0} MHz wide at -10 dB", hertz[i] / 1e9, decibels[i]);
        }
    }
}

fn main() {
    let step: f64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(0.4);
    let what = std::env::args().nth(2).unwrap_or_default();
    if "patch".contains(&what) {
        show("patch, measured 7.6 and 18.3 GHz", &patch(step), 5e9, 20e9);
    }
    for size in [[25.0, 25.0], [35.0, 35.0], [50.0, 50.0]] {
        if "inverted f".contains(&what) {
            let name = format!("inverted F on {} by {} mm of ground, measured 2.44 GHz, 220 MHz wide", size[0], size[1]);
            show(&name, &inverted_f(step, size), 1.8e9, 3.4e9);
        }
    }
}
