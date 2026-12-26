//! Antennas whose behaviour is known from elsewhere.

use ecad_fields::{Area, Axis, Copper, Feed, Fine, Flat, Layer, Run, Scene, Sheet};
use ecad_sim::Complex;

const LIGHT: f64 = 2.997_924_58e11;

fn impedance(reflection: Complex, ohms: f64) -> Complex {
    let one = Complex::from(1.0);
    (one + reflection) / (one - reflection) * Complex::from(ohms)
}

/// A round wire with a source in its middle, by the equation of Hallén. This has nothing in common with
/// steps through time. Its pieces must not be shorter than the wire is thick. Lengths in millimetres.
fn hallen(long: f64, radius: f64, hertz: f64) -> Complex {
    const HALF: usize = 30;
    let k = std::f64::consts::TAU * hertz / LIGHT;
    let step = long / (2 * HALF + 1) as f64;
    let count = HALF + 1;
    // The unknown currents of one half, as the other one is the same, and a constant.
    let kernel = |z: f64| {
        // The steep part by hand, the rest by its middle and ends.
        let near = |z: f64| z.hypot(radius);
        let steep = ((z + step / 2.0) / radius).asinh() - ((z - step / 2.0) / radius).asinh();
        let rest = |z: f64| {
            let r = near(z);
            Complex::new(((k * r).cos() - 1.0) / r, -(k * r).sin() / r)
        };
        let smooth = (rest(z - step / 2.0) + rest(z) * Complex::from(4.0) + rest(z + step / 2.0)) * Complex::from(step / 6.0);
        (smooth + Complex::from(steep)) * Complex::from(1.0 / (4.0 * std::f64::consts::PI))
    };
    let size = count + 1;
    let mut rows: Vec<Vec<Complex>> = Vec::new();
    for m in 0..size {
        // One place more than currents, at the very end, says that nothing flows there.
        let z = m as f64 * step;
        let mut row: Vec<Complex> = (0..count).map(|n| {
            let there = n as f64 * step;
            if n == 0 { kernel(z) } else { kernel(z - there) + kernel(z + there) }
        }).collect();
        if m == count {
            row = vec![Complex::from(0.0); count];
            row[count - 1] = Complex::from(1.5);
            row[count - 2] = Complex::from(-0.5);
            row.extend([Complex::from(0.0), Complex::from(0.0)]);
        } else {
            // Of one volt, behind the 376.7 ohms of empty space.
            row.extend([Complex::from((k * z).cos()), Complex::new(0.0, -(k * z).sin() / (2.0 * 376.73))]);
        }
        rows.push(row);
    }
    let n = size;
    for c in 0..n {
        let best = (c..n).max_by(|&a, &b| rows[a][c].magnitude().total_cmp(&rows[b][c].magnitude())).unwrap();
        rows.swap(c, best);
        for r in c + 1..n {
            let by = rows[r][c] / rows[c][c];
            for i in c..=n {
                let take = by * rows[c][i];
                rows[r][i] = rows[r][i] - take;
            }
        }
    }
    let mut x = vec![Complex::from(0.0); n];
    for r in (0..n).rev() {
        let known = (r + 1..n).fold(Complex::from(0.0), |sum, i| sum + rows[r][i] * x[i]);
        x[r] = (rows[r][n] - known) / rows[r][r];
    }
    Complex::from(1.0) / x[0]
}

/// At which length in waves something first has no reactance, and its resistance there.
fn rings(long: f64, of: impl Fn(f64) -> Complex) -> (f64, f64) {
    let mut last: Option<(f64, Complex)> = None;
    for i in 0..=400 {
        let hertz = 2e9 + 2.5e6 * f64::from(i);
        let z = of(hertz);
        if let Some((f, before)) = last && before.im < 0.0 && z.im >= 0.0 {
            let part = -before.im / (z.im - before.im);
            return (long * (f + part * (hertz - f)) / LIGHT, before.re + part * (z.re - before.re));
        }
        last = Some((hertz, z));
    }
    panic!("does not ring");
}

/// A strip behaves as a round wire with a radius of a quarter of its width.
fn strip(long: f64, width: f64, step: f64) -> (f64, f64) {
    // Fields at an edge are as if the copper went on for a third of a step beyond its last line.
    let in_by = step / 3.0;
    let fine = |from: f64, to: f64| Fine { from, to, step };
    let (w, l) = (width / 2.0 - in_by, long / 2.0 - in_by);
    let x = Axis::new(-45.0, 45.0, 6.0, &[fine(-width, width)], &[-w - step, -w, w, w + step]);
    let y = Axis::new(-75.0, 75.0, 6.0, &[fine(-l, l)], &[-l - step, -l, -step / 2.0, step / 2.0, l, l + step]);
    let z = Axis::new(-45.0, 45.0, 6.0, &[fine(-step, step)], &[-step, 0.0, step]);
    let more = 1e-3;
    let arm = |from: f64, to: f64| Area::rectangle([-w - more, from - more], [w + more, to + more]);
    let sheet = Sheet { shape: vec![arm(-l, -step / 2.0), arm(step / 2.0, l)], height: 0.0, square: 0.0 };
    let feed = Feed { from: [0.0, -step / 2.0, 0.0], to: [0.0, step / 2.0, 0.0], half: [0.0, w], ohms: 73.0 };
    let scene = Scene {
        axes: [x, y, z], solids: vec![], sheets: vec![sheet], posts: vec![], feeds: vec![feed], hertz: 2.4e9, is_open: true,
    };
    let mut run = Run::new(&scene, 0, 1e9, 4e9);
    run.listen(&[2.3e9]);
    run.settle(50.0, &mut |_| true);
    let hertz: Vec<f64> = (0..=400).map(|i| 2e9 + 2.5e6 * f64::from(i)).collect();
    let answer = run.answer(&hertz);
    // It loses nothing, so all that goes in comes out again, 1.64 times stronger to its sides than all around.
    for f in run.far() {
        let i = ((f.hertz - 2e9) / 2.5e6).round() as usize;
        let into = 1.0 - answer.out[0][i].magnitude().powi(2);
        println!("{into:.4} in, {:.4} out, {:.3} times", f.out, f.gain / f.out);
        assert!((f.out / into - 1.0).abs() < 0.02 && (f.gain / f.out / 1.64 - 1.0).abs() < 0.03);
    }
    rings(long, |f| impedance(answer.out[0][((f - 2e9) / 2.5e6).round() as usize], 73.0))
}

#[test]
fn a_strip_of_half_a_wave() {
    let known = rings(60.0, |f| hallen(60.0, 0.5, f));
    println!("Hallén: {known:.4?}");
    for step in [1.0, 0.7] {
        let found = strip(60.0, 2.0, step);
        println!("step {step}: {found:.4?}");
        assert!((found.0 / known.0 - 1.0).abs() < 0.01 && (found.1 / known.1 - 1.0).abs() < 0.03);
    }
}

/// Sheen and others measured this one (IEEE Trans. MTT 38, 1990). It rings at 7.6 and 18.3 GHz.
#[test]
fn a_patch_on_a_board() {
    let board = Area::rectangle([-10.0, -18.0], [22.5, 26.0]);
    let outline = [
        [0.0, 0.0], [2.09, 0.0], [2.09, -14.0], [4.55, -14.0], [4.55, 0.0], [12.45, 0.0], [12.45, 16.0], [0.0, 16.0],
    ];
    let step = 0.6;
    let at = -14.0 + step / 3.0;
    let half = [1.23 - step / 3.0, 0.0];
    let flat = Flat {
        layers: vec![Layer { shape: vec![board.clone()], from: 0.0, to: 0.794, permittivity: 2.2, loss: 0.0009 }],
        copper: vec![
            Copper { height: 0.0, areas: vec![board] },
            Copper { height: 0.794, areas: vec![Area { outline: outline.to_vec(), holes: vec![] }] },
        ],
        posts: vec![],
        feeds: vec![Feed { from: [3.32, at, 0.0], to: [3.32, at, 0.794], half, ohms: 50.0 }],
        near: [[-0.5, -14.0], [13.0, 16.5]],
        steps: [step, 1.2],
        hertz: [5e9, 20e9],
        square: 0.03,
    };
    let mut run = Run::new(&flat.scene(), 0, 5e9, 20e9);
    run.settle(35.0, &mut |_| true);
    for measured in [7.6e9, 18.3e9] {
        let hertz: Vec<f64> = (0..=100).map(|i| measured * (0.95 + 0.001 * f64::from(i))).collect();
        let answer = run.answer(&hertz);
        let back = &answer.out[0];
        let best = (0..back.len()).min_by(|&a, &b| back[a].magnitude().total_cmp(&back[b].magnitude())).unwrap();
        println!("{:.3} GHz, {:.1} dB, {} steps", hertz[best] / 1e9, 20.0 * back[best].magnitude().log10(), answer.steps);
        assert!((hertz[best] / measured - 1.0).abs() < 0.015 && back[best].magnitude() < 0.2);
    }
}
