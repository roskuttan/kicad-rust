//! A track on a small board, with and without cables, by two ways that have nothing in common: the board as an
//! antenna, and fields that go through a grid step by step. `cargo run --release --example judge -- 0` for a
//! board alone, 1 or 2 for so many cables; then the permittivity, how far the track is from the middle, its height,
//! which is its width, too, and how long each cable is. All in millimetres.

use ecad_fields::{Area, Copper, Feed, Flat, Layer, Run};
use ecad_noise::body::{Cable, Driver, Ground, LIGHT, Sheet, all_around};
use ecad_sim::Complex;
use std::f64::consts::TAU;

fn main() {
    let arg = |i: usize, or: f64| std::env::args().nth(i).and_then(|a| a.parse().ok()).unwrap_or(or);
    let (cables, permittivity, aside) = (arg(1, 0.0) as usize, arg(2, 1.0), arg(3, 0.0));
    let hertz: Vec<f64> = if cables == 0 { vec![300e6, 600e6, 1000e6, 1500e6] } else { [100e6, 139e6, 197e6, 233e6, 300e6, 500e6].map(|f| f * 1100.0 / (100.0 + 2.0 * arg(5, 500.0))).to_vec() };
    let (h, long) = (arg(4, 1.0), arg(5, 500.0));
    let w = h;
    let mut sheet = vec![Area::rectangle([-50.0, -20.0], [50.0, 20.0])];
    // Flat strips are like wires with a quarter of their width as radius.
    if cables > 0 {
        sheet.push(Area::rectangle([49.0, -1.0], [50.0 + long, 1.0]));
    }
    if cables > 1 {
        sheet.push(Area::rectangle([-50.0 - long, -1.0], [-49.0, 1.0]));
    }
    let step = 0.34 * w;
    let feed = |x: f64| Feed { from: [x, aside, 0.0], to: [x, aside, h], half: [0.0, w / 2.0 - step / 3.0], ohms: 50.0 };
    let board = Area::rectangle([-50.0, -20.0], [50.0, 20.0]);
    let flat = Flat {
        layers: vec![Layer { shape: vec![board], from: 0.0, to: h, permittivity, loss: 0.0 }],
        copper: vec![
            Copper { height: 0.0, areas: sheet },
            Copper { height: h, areas: vec![Area::rectangle([-25.0, aside - w / 2.0], [25.0, aside + w / 2.0])] },
        ],
        posts: vec![],
        feeds: vec![feed(-25.0 + step / 3.0), feed(25.0 - step / 3.0)],
        near: [[-25.0, aside - w / 2.0], [25.0, aside + w / 2.0]],
        steps: [step, 4.0],
        hertz: [hertz[0], hertz[hertz.len() - 1]],
        square: 0.0,
    };
    let mut run = Run::new(&flat.scene(), 0, hertz[0] * 0.5, hertz[hertz.len() - 1] * 1.3);
    run.listen(&hertz);
    if cables == 0 {
        run.settle(35.0, &mut |_| true);
    }
    // The feed does not hear how a cable rings on.
    let still = if cables > 0 { 45e-9 * (100.0 + 2.0 * long) / 1100.0 } else { 0.0 };
    let begun = std::time::Instant::now();
    while run.time() < still {
        run.go(2000);
        eprintln!("{:.1} of {:.1} ns after {:.0} s", run.time() * 1e9, still * 1e9, begun.elapsed().as_secs_f64());
    }
    let answer = run.answer(&hertz);
    println!("{} cells, {} steps", run.cells(), answer.steps);

    // What the line is, from its width and height, as the solver for cross-sections gives it.
    let (ohms, speed) = match permittivity {
        1.0 => (126.0, LIGHT),
        _ => (76.0, LIGHT / 3.08f64.sqrt()),
    };
    let right = Cable { from: [0.05, 0.0], to: [0.05 + long * 1e-3, 0.0, 0.0], radius: 5e-4 };
    let left = Cable { from: [-0.05, 0.0], to: [-0.05 - long * 1e-3, 0.0, 0.0], radius: 5e-4 };
    let sheet = Sheet::plain([-0.05, -0.02], [0.1, 0.04], [20, 8]);
    let directions = all_around(24);
    let one = Complex::from(1.0);
    for (i, far) in run.far().iter().enumerate() {
        let f = far.hertz;
        // 2 V behind 50 ohms can give 10 mW.
        let known = (60.0 * 0.01 * far.gain).sqrt();
        let k = TAU * f / speed;
        let cis = |a: f64| Complex::new(a.cos(), a.sin());
        let echo = Complex::from((50.0 - ohms) / (50.0 + ohms)) * cis(-2.0 * k * 0.05);
        let seen = Complex::from(ohms) * (one + echo) / (one - echo);
        let volts = Complex::from(2.0) * seen / (seen + Complex::from(50.0));
        let start = volts / (one + echo);
        const COUNT: usize = 20;
        let piece = 0.05 / COUNT as f64;
        let drivers: Vec<Driver> = (0..COUNT)
            .map(|i| {
                let x = (i as f64 + 0.5) * piece;
                let (to, back) = (start * cis(-k * x), start * echo * cis(k * x));
                Driver {
                    ends: [[x - piece / 2.0 - 0.025, aside * 1e-3], [x + piece / 2.0 - 0.025, aside * 1e-3]],
                    height: h * 1e-3,
                    permittivity,
                    is_front: true,
                    current: (to - back) * Complex::from(1.0 / ohms),
                    charge: (to + back) * Complex::from(piece / (ohms * speed)),
                }
            })
            .collect();
        let ground = Ground::new(&sheet, f, &directions);
        let push = [ground.push(&drivers)];
        let mut sent = ground.alone(&push);
        if cables > 0 {
            let wires: Vec<_> = [right, left][..cables].iter().filter_map(|c| ground.wire(c)).collect();
            let all: Vec<usize> = (0..wires.len()).collect();
            sent = ground.wired(&ground.harness(wires), &all, 0.0, &push, &sent);
        }
        let own = ground.most(&sent[0]);
        println!(
            "{:5.0} MHz: fields {:6.1} dB, board as antenna {:6.1} dB ({:+.1}); back {:.3} calculated {:.3}",
            f / 1e6,
            20.0 * (known / 3.0 * 1e6).log10(),
            20.0 * (own / 3.0 * 1e6).log10(),
            20.0 * (own / known).log10(),
            answer.out[0][i].magnitude(),
            ((seen - Complex::from(50.0)) / (seen + Complex::from(50.0))).magnitude(),
        );
    }
}
