//! Plated holes against cases with an exact answer.

use ecad_board::Layer;
use ecad_signal::field::{EPSILON_0, Sheet};
use ecad_signal::hole::{AtLayer, capacitance, capacitance_in, inductance};
use ecad_signal::{Copper, Insulation, Known, Stack};
use std::f64::consts::PI;

const NOTHING: AtLayer = AtLayer { ring: None, opening: None };

fn stack(copper: &[f64], gaps: &[f64], permittivity: f64) -> Stack {
    // Which layers these are makes no difference.
    let layers = std::iter::once(Layer::F_CU).chain((1..).map_while(Layer::inner));
    let copper = copper.iter().zip(layers).map(|(&thickness, layer)| Copper { layer, thickness }).collect();
    let gap = |&height: &f64| Insulation { sheets: vec![Sheet { permittivity, loss: 0.02, height }], flows: true };
    Stack { copper, between: gaps.iter().map(gap).collect(), masks: [None, None], known: Known::Described }
}

/// A plane as thick as a wall makes a coaxial line of the hole. What the ends add is the same for each
/// thickness, so the difference of two is exact.
#[test]
fn a_hole_in_a_thick_plane_is_a_coaxial_line() {
    let layers = [NOTHING, AtLayer { ring: None, opening: Some(0.85) }, NOTHING];
    let of = |thick: f64| {
        capacitance(&stack(&[0.02, thick, 0.02], &[0.2, 0.2], 4.2), 0.35, 0, &layers).iter().sum::<f64>()
    };
    let each = (of(3.0) - of(2.0)) / 1.0;
    let exact = 2.0 * PI * EPSILON_0 * 4.2 / (0.85f64 / 0.35).ln() * 1e9;
    println!("{each:.4} pF/mm, exact {exact:.4}");
    assert!((each / exact - 1.0).abs() < 0.01);
}

/// A round plate over a plane, after Love (1949), whose equation is exact. In air and without thickness.
fn round_plate(radius: f64, height: f64) -> f64 {
    let k = 2.0 * height / radius;
    let count = 400;
    let step = 2.0 / count as f64;
    let at = |i: usize| -1.0 + (i as f64 + 0.5) * step;
    let mut f = vec![1.0; count];
    // It settles by itself, as the plates only see each other in part.
    for _ in 0..300 {
        f = (0..count)
            .map(|i| {
                let seen = |j: usize| f[j] * k / (k * k + (at(i) - at(j)).powi(2));
                1.0 + (0..count).map(seen).sum::<f64>() * step / PI
            })
            .collect();
    }
    4.0 * EPSILON_0 * radius * 1e9 * f.iter().sum::<f64>() * step
}

#[test]
fn a_wide_pad_is_a_round_plate() {
    // Of smaller plates, what the thin hole itself holds would be a part of the result.
    for (ring, height) in [(2.0, 0.2), (1.0, 0.2)] {
        let layers = [AtLayer { ring: Some(ring), opening: None }, AtLayer { ring: None, opening: Some(0.0) }];
        // Hardly any hole, and only air.
        let stack = stack(&[0.0005, 0.0005], &[height], 1.0);
        let ours: f64 = capacitance(&stack, 0.01, 0, &layers).iter().sum();
        let exact = round_plate(ring / 2.0, height);
        println!("ring {ring} height {height}: {ours:.4} pF, exact {exact:.4}");
        assert!((ours / exact - 1.0).abs() < 0.02, "{ours} {exact}");
    }
}

/// Twice as fine gives the same.
#[test]
fn the_field_is_looked_at_finely_enough() {
    let stack = stack(&[0.035, 0.018, 0.018, 0.018, 0.018, 0.035], &[0.12, 0.2, 0.7, 0.2, 0.12], 4.2);
    let pad = |opening| AtLayer { ring: Some(0.6), opening };
    let bare = |opening| AtLayer { ring: None, opening };
    let layers = [pad(None), bare(Some(0.85)), pad(None), bare(None), bare(Some(0.85)), pad(None)];
    let of = |pieces| capacitance_in(&stack, 0.35, 0, &layers, pieces).iter().sum::<f64>();
    let start = std::time::Instant::now();
    let usual = of(6);
    let time = start.elapsed();
    let fine = of(20);
    println!("{usual:.4} {fine:.4} pF, {time:?}");
    assert!((usual / fine - 1.0).abs() < 0.015);
}

#[test]
fn current_goes_back_by_all_ground_holes() {
    // Thin holes far apart, for which the plain formula of round wires holds.
    let (wall, d) = (0.02, 1.0);
    let ratio: f64 = d / (wall / 2.0);
    let close = |a: f64, b: f64| assert!((a / b - 1.0).abs() < 1e-3, "{a} {b}");
    close(inductance(wall, &[([d, 0.0], wall)], None), 0.4 * ratio.ln());
    // Two holes on both sides carry half each.
    let two = [([d, 0.0], wall), ([-d, 0.0], wall)];
    close(inductance(wall, &two, None), 0.2 * (1.5 * ratio.ln() - 0.5 * 2f64.ln()));
    // The two lines of a pair carry each other's current back, whatever is around.
    close(inductance(wall, &[], Some([d, 0.0])), 0.2 * ratio.ln());
    let aside = [([0.5, 5.0], wall), ([0.5, -5.0], wall)];
    close(inductance(wall, &aside, Some([d, 0.0])), 0.2 * ratio.ln());
    // Two thick ones side by side are known exactly as well.
    close(inductance(0.7, &[], Some([1.5, 0.0])), 0.2 * (1.5f64 / 0.7).acosh());
}

/// The pair of holes of Simonovich, Bogatin and Cao, "Method of Modeling Differential Vias" (2011): drilled
/// 28 mil, 59 mil apart, with pads of 43 mil at both ends, in a board of many planes. A stub of it takes
/// out the frequency at which it is a quarter of a wave long. That was measured on a real board, and
/// worked out with HFSS for a board of air.
///
/// How many planes there are is not told. For a stub of 6.8 mm this takes 20 to 30.
fn notch(opening: f64, permittivity: f64, length: f64, planes: usize) -> f64 {
    const MIL: f64 = 0.0254;
    let copper = 0.03;
    let gap = (length - copper * planes as f64) / (planes - 1) as f64;
    let stack = stack(&vec![copper; planes], &vec![gap; planes - 1], permittivity);
    let plane = AtLayer { ring: None, opening: Some(opening * MIL) };
    let mut layers = vec![plane; planes];
    // The far end is on the outside, where there is a pad and no plane.
    layers[planes - 1] = AtLayer { ring: Some(43.0 * MIL), opening: None };
    layers[0] = layers[planes - 1];
    let farads = capacitance(&stack, 28.0 * MIL, 0, &layers);
    let henries = inductance(28.0 * MIL, &[], Some([59.0 * MIL, 0.0])) * (gap + copper) * 1e-9;
    // From the open end: how much of its voltage is left at the start.
    let left = |hertz: f64| {
        let omega = 2.0 * PI * hertz;
        let (mut volts, mut amps) = (1.0, 0.0);
        for c in farads.iter().rev() {
            amps += omega * c * 0.5e-12 * volts;
            volts -= omega * henries * amps;
            amps += omega * c * 0.5e-12 * volts;
        }
        volts
    };
    (1..4000).map(|i| i as f64 * 5e6).find(|&f| left(f) <= 0.0).expect("a notch")
}

#[test]
fn a_stub_takes_out_what_was_measured() {
    // Openings of 52 by 73 mil in planes and round ones of 66 mil in between. Those that are longer than
    // wide count as round ones of the mean, as the paper shows.
    let measured = [20, 25, 30].map(|planes| notch((62.5 + 66.0) / 2.0, 3.96, 6.84, planes) / 1e9);
    println!("{measured:.2?} GHz, measured 4.3");
    let solver = [20, 25, 30].map(|planes| notch(53.0, 1.0, 6.71, planes) / 1e9);
    println!("{solver:.2?} GHz, HFSS 7.63");
    assert!(measured.iter().all(|f| (f / 4.3 - 1.0).abs() < 0.05));
    assert!(solver.iter().all(|f| (f / 7.63 - 1.0).abs() < 0.05));
}
