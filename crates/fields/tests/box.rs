//! Against what is known exactly.

use ecad_fields::{Area, Axis, Feed, Run, Scene, Solid};
use ecad_sim::Complex;

fn even(to: f64, count: usize) -> Axis {
    Axis((0..=count).map(|i| to * i as f64 / count as f64).collect())
}

/// Where the voltage at the feed is largest between two frequencies.
fn peak(run: &Run, from: f64, to: f64) -> f64 {
    let hertz: Vec<f64> = (0..=400).map(|i| from + (to - from) * f64::from(i) / 400.0).collect();
    let answer = run.answer(&hertz);
    // Without any loss all comes back, but only where the box rings with the full voltage.
    let lacks = |i: &usize| (Complex::from(1.0) - answer.out[0][*i]).magnitude();
    let best = (0..hertz.len()).min_by(|a, b| lacks(a).total_cmp(&lacks(b))).unwrap();
    hertz[best]
}

fn ringing(permittivity: f64) -> f64 {
    // 40 by 30 by 10 mm of copper: rings first with one wave half in each of the wide directions.
    let solids = vec![Solid { shape: vec![Area::rectangle([-1.0, -1.0], [99.0, 99.0])], from: 0.0, to: 10.0, permittivity, loss: 0.0 }];
    let feed = Feed { from: [15.0, 10.0, 0.0], to: [15.0, 10.0, 10.0], half: [0.0; 2], ohms: 5000.0 };
    let scene = Scene {
        axes: [even(40.0, 40), even(30.0, 30), even(10.0, 10)],
        solids, sheets: vec![], posts: vec![], feeds: vec![feed], hertz: 6e9, is_open: false,
    };
    let exact = 2.997_924_58e11 / 2.0 * (40f64.powi(-2) + 30f64.powi(-2)).sqrt() / permittivity.sqrt();
    let mut run = Run::new(&scene, 0, 0.6 * exact, 1.4 * exact);
    run.go(20_000);
    let found = peak(&run, 0.97 * exact, 1.03 * exact);
    println!("{exact:e} {found:e}");
    found / exact - 1.0
}

#[test]
fn a_box_of_copper_rings_where_it_should() {
    assert!(ringing(1.0).abs() < 0.003);
    assert!(ringing(4.0).abs() < 0.003);
}
