//! Lines on boards, and copper that carries current.

use ecad_board::{Board, Layer};
use ecad_signal::current::{Bar, Barrel, PLATING, loop_over_plane};
use ecad_signal::{FASTEST, Known, Lines, Place, Stack};

const STACK: &str = r#"(stackup
    (layer "F.Mask" (type "Top Solder Mask") (thickness 0.02) (epsilon_r 3.5))
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "prepreg") (thickness 0.2) (material "FR4") (epsilon_r 4.4))
    (layer "In1.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 2" (type "core") (thickness 0.6) (epsilon_r 4.6) addsublayer (thickness 0.4) (epsilon_r 4.6))
    (layer "In2.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 3" (type "prepreg") (thickness 0.2) (epsilon_r 4.4))
    (layer "B.Cu" (type "copper") (thickness 0.035))
    (layer "B.Mask" (type "Bottom Solder Mask") (thickness 0.02) (epsilon_r 3.5)))"#;

fn board(copper: &[&str], stack: &str) -> Board {
    let layers: String =
        copper.iter().enumerate().map(|(i, l)| format!("({i} \"{l}\" signal)")).collect();
    let layers = format!("{layers} (39 \"F.Mask\" user) (38 \"B.Mask\" user)");
    Board::parse(format!(
        "(kicad_pcb (version 20241229) (general (thickness 1.6)) (layers {layers}) (setup {stack}))"
    ))
    .unwrap()
}

const FOUR: [&str; 4] = ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"];

fn inner(n: u32) -> Option<Layer> {
    Layer::inner(n)
}

#[test]
fn reads_the_stack() {
    let stack = Stack::of(&board(&FOUR, STACK));
    assert_eq!(stack.known, Known::Described);
    assert_eq!(stack.copper.iter().map(|c| c.layer.name()).collect::<Vec<_>>(), FOUR);
    let mm = |a, b| (stack.distance(a, b).unwrap() * 1e4).round() / 1e4;
    assert_eq!(mm(Layer::F_CU, inner(1).unwrap()), 0.2);
    assert_eq!(mm(Layer::B_CU, inner(1).unwrap()), 1.2175);
    assert_eq!((stack.height() * 1e4).round() / 1e4, 1.505);
    assert_eq!(stack.masks.map(|m| m.unwrap().height), [0.02; 2]);
}

#[test]
fn says_when_it_has_to_guess() {
    let two = Stack::of(&board(&["F.Cu", "B.Cu"], ""));
    assert_eq!(two.known, Known::Assumed);
    assert!((two.distance(Layer::F_CU, Layer::B_CU).unwrap() - 1.53).abs() < 1e-9);
    let four = Stack::of(&board(&FOUR, ""));
    assert_eq!(four.known, Known::Assumed);
    assert!((four.distance(Layer::F_CU, inner(1).unwrap()).unwrap() - 0.2).abs() < 1e-9);
    assert!((four.height() - 1.6).abs() < 1e-9);
    // KiCad's own first proposal has all insulation equally thick.
    let even = STACK
        .replace("(thickness 0.2)", "(thickness 0.48)")
        .replace("(thickness 0.6)", "(thickness 0.08)");
    assert_eq!(Stack::of(&board(&FOUR, &even)).known, Known::Untouched);
    // A list about other layers is of no use.
    assert_eq!(Stack::of(&board(&["F.Cu", "B.Cu"], STACK)).known, Known::Assumed);
}

#[test]
fn front_and_back_are_alike() {
    let lines = Lines::new(Stack::of(&board(&FOUR, STACK)));
    let front = Place { layer: Layer::F_CU, front: None, back: inner(1), beside: None };
    let back = Place { layer: Layer::B_CU, front: inner(2), back: None, beside: None };
    let (a, b) = (lines.single(&front, 350_000).unwrap(), lines.single(&back, 350_000).unwrap());
    assert!((a.ohms - b.ohms).abs() < 0.01 && (a.delay - b.delay).abs() < 0.001, "{a:?} {b:?}");
    assert!((45.0..55.0).contains(&a.ohms), "{a:?}");
    let empty = FASTEST;
    assert!(a.delay > 1.6 * empty && a.delay < 2.1 * empty);
}

#[test]
fn planes_and_neighbours_lower_impedance() {
    let lines = Lines::new(Stack::of(&board(&FOUR, STACK)));
    let ohms = |layer, front, back, beside| {
        lines.single(&Place { layer, front, back, beside }, 200_000).unwrap().ohms
    };
    let near = ohms(Layer::F_CU, None, inner(1), None);
    let far = ohms(Layer::F_CU, None, inner(2), None);
    let none = ohms(Layer::F_CU, None, None, None);
    assert!(near < far && far < none, "{near} {far} {none}");
    let guarded = ohms(Layer::F_CU, None, inner(2), Some(150_000));
    assert!(guarded < 0.8 * far, "{guarded} {far}");
    let far_guard = ohms(Layer::F_CU, None, inner(1), Some(2_000_000));
    assert!((far_guard / near - 1.0).abs() < 0.01, "{far_guard} {near}");
    let one = ohms(inner(1).unwrap(), Some(Layer::F_CU), None, None);
    let both = ohms(inner(1).unwrap(), Some(Layer::F_CU), inner(2), None);
    assert!(both < one, "{both} {one}");
}

#[test]
fn finds_widths_and_gaps() {
    let lines = Lines::new(Stack::of(&board(&FOUR, STACK)));
    let place = Place { layer: Layer::F_CU, front: None, back: inner(1), beside: None };
    let width = lines.width_for(&place, 50.0, 100_000..=3_000_000).unwrap();
    assert!((lines.single(&place, width).unwrap().ohms - 50.0).abs() < 0.2);
    let width = lines.pair_width_for(&place, 90.0, 150_000, 100_000..=1_000_000).unwrap();
    assert!((lines.pair(&place, width, 150_000).unwrap().differential - 90.0).abs() < 0.3);
    let gap = lines.pair_gap_for(&place, 90.0, width, 80_000..=1_000_000).unwrap();
    assert!((gap - 150_000).abs() <= 3000, "{gap}");
    assert_eq!(lines.width_for(&place, 50.0, 100_000..=150_000), None);
    assert_eq!(lines.width_for(&place, 200.0, 100_000..=3_000_000), None);
}

#[test]
fn neighbours_disturb_each_other() {
    let lines = Lines::new(Stack::of(&board(&FOUR, STACK)));
    let front = Place { layer: Layer::F_CU, front: None, back: inner(1), beside: None };
    let near = lines.coupling(&front, 200_000, 150_000, 200_000).unwrap();
    let far = lines.coupling(&front, 200_000, 800_000, 200_000).unwrap();
    assert!(near.near > 5.0 * far.near, "{near:?} {far:?}");
    assert!(near.far < 0.0, "{near:?}");
    // Long enough or not.
    let (short, long) = (near.noise(1.0, 1000.0).0, near.noise(1000.0, 1000.0).0);
    assert!(short < 0.02 * long && long == near.near);
    // Between planes in one material nothing arrives at the far end.
    let even = STACK.replace("(epsilon_r 4.6)", "(epsilon_r 4.4)");
    let lines = Lines::new(Stack::of(&board(&FOUR, &even)));
    let inside =
        Place { layer: inner(1).unwrap(), front: Some(Layer::F_CU), back: inner(2), beside: None };
    let c = lines.coupling(&inside, 200_000, 150_000, 200_000).unwrap();
    assert!(c.far.abs() < 0.002 * c.delay, "{c:?}");
}

#[test]
fn warming_follows_ipc_2152() {
    let bar = |width, thickness, is_inner| Bar { width, thickness, is_inner };
    // Another published fit to the same measurements: A = (117.555 dT^-0.913 + 1.15) I^(0.84 dT^-0.108 + 1.159)
    // in square mils, for a track on its own.
    for (amps, degrees) in [(1.0f64, 10.0f64), (2.0, 10.0), (3.0, 20.0), (5.0, 20.0)] {
        let area = (117.555 * degrees.powf(-0.913) + 1.15)
            * amps.powf(0.84 * degrees.powf(-0.108) + 1.159);
        let width = bar(1.0, 0.035, false).width_for(amps, degrees);
        let ratio = width * 0.035 / 0.0254f64.powi(2) / area;
        assert!(
            (0.6..1.4).contains(&ratio),
            "{amps} A, {degrees} degrees: {width:.2} mm, {ratio:.2}"
        );
    }
    let b = bar(0.8, 0.035, false);
    assert!((b.warming(b.amps_for(15.0)) - 15.0).abs() < 1e-6);
    assert!(
        (b.warming(2.0) - bar(b.width_for(2.0, b.warming(2.0)), 0.035, false).warming(2.0)).abs()
            < 1e-6
    );
    // One ounce copper has about half a milliohm per square.
    assert!((bar(1.0, 0.035, false).ohms_per_mm(20.0) * 1e3 - 0.4926).abs() < 1e-3);
}

#[test]
fn short_necks_stay_cool() {
    let neck = Bar { width: 0.2, thickness: 0.035, is_inner: false };
    let long = neck.warming(1.5);
    assert!(neck.neck_warming(1.5, 1.0) < 0.05 * long);
    assert!(neck.neck_warming(1.5, 200.0) > 0.99 * long);
}

#[test]
fn holes() {
    let hole = Barrel { hole: 0.3, plating: PLATING, length: 1.6 };
    assert!((hole.ohms(20.0) * 1e3 - 1.372).abs() < 0.01, "{}", hole.ohms(20.0));
    assert!((1.0..3.0).contains(&hole.amps_for(20.0)), "{}", hole.amps_for(20.0));
    assert!((hole.loop_inductance(1.0) - 1.12).abs() < 0.05, "{}", hole.loop_inductance(1.0));
    // A 50 ohm line has about 0.3 nH/mm.
    assert!((loop_over_plane(0.35, 0.2) - 0.28).abs() < 0.04, "{}", loop_over_plane(0.35, 0.2));
}

/// Sizes that engineers worked out with other calculators for boards that were built, and the
/// impedance that they noted: a DDR5 tester with 12 layers (github.com/antmicro/ddr5-tester) and a
/// DDR4 board with 12 layers (KiCad's demo vme-wren). Each time the outer layer and the first inner
/// one with tracks, which has a plane on both sides.
#[test]
fn agrees_with_the_sizes_of_finished_boards() {
    let stack = |outer: f64, prepreg: (f64, f64), core: (f64, f64)| {
        format!(
            r#"(stackup (layer "F.Mask" (type "Top Solder Mask") (thickness 0.01))
            (layer "F.Cu" (type "copper") (thickness {outer}))
            (layer "dielectric 1" (type "prepreg") (thickness {0}) (epsilon_r {1}))
            (layer "In1.Cu" (type "copper") (thickness 0.018))
            (layer "dielectric 2" (type "core") (thickness {2}) (epsilon_r {3}))
            (layer "In2.Cu" (type "copper") (thickness 0.018))
            (layer "dielectric 3" (type "prepreg") (thickness {0}) (epsilon_r {1}))
            (layer "B.Cu" (type "copper") (thickness 0.018)))"#,
            prepreg.0, prepreg.1, core.0, core.1,
        )
    };
    let ddr5 = stack(0.035, (0.14, 3.92), (0.1, 4.04));
    let ddr4 = stack(0.018, (0.119, 4.1), (0.203, 4.4));
    for (stack, is_outer, width, gap, noted) in [
        (&ddr5, true, 256, None, 50.0),
        (&ddr5, true, 380, None, 40.0),
        (&ddr5, true, 220, Some(160), 85.0),
        (&ddr5, true, 260, Some(200), 80.0),
        (&ddr5, true, 160, Some(150), 100.0),
        (&ddr5, true, 200, Some(130), 90.0),
        (&ddr5, false, 100, None, 50.0),
        (&ddr5, false, 148, None, 40.0),
        (&ddr5, false, 130, Some(110), 80.0),
        (&ddr5, false, 100, Some(150), 95.0),
        (&ddr4, true, 200, None, 50.0),
        (&ddr4, true, 115, Some(100), 100.0),
        (&ddr4, false, 110, None, 50.0),
        (&ddr4, false, 100, Some(160), 100.0),
    ] {
        let lines = Lines::new(Stack::of(&board(&FOUR, stack)));
        let place = match is_outer {
            true => Place { layer: Layer::F_CU, front: None, back: inner(1), beside: None },
            false => Place { layer: inner(2).unwrap(), front: inner(1), back: Some(Layer::B_CU), beside: None },
        };
        let ohms = match gap {
            Some(gap) => lines.pair(&place, width * 1000, gap * 1000).unwrap().differential,
            None => lines.single(&place, width * 1000).unwrap().ohms,
        };
        // The formulas that people use for pairs are off by more than those for single tracks.
        let most = if gap.is_some() { 0.075 } else { 0.03 };
        assert!((ohms / noted - 1.0f64).abs() < most, "{is_outer} {width} {gap:?}: {noted}, not {ohms:.1}");
    }
}
