//! Circuits that are changed while they run, against formulas.

use ecad_sim::{Live, Simulation};
use ecad_spice::{Dialect, Netlist};

fn live(text: &str, longest: f64) -> Live {
    let netlist = Netlist::parse(text, Dialect::LTSPICE_PSPICE).unwrap();
    Simulation::new(&netlist).unwrap().live(longest).unwrap()
}

/// A capacitor that is charged and discharged by a switch.
#[test]
fn a_switch_can_be_thrown() {
    let mut c = live("rc\nV1 in 0 10\nR1 in out 1k\nR2 out 0 1G\nC1 out 0 1u", 0.01);
    let (out, switch) = (c.node("out").unwrap(), c.element("r2").unwrap());
    c.run(1e-3, |_, _| None).unwrap();
    let wanted = 10.0 * (1.0 - (-1.0_f64).exp());
    assert!((c.volts(out) - wanted).abs() < 0.03, "{} {wanted}", c.volts(out));
    c.run(0.1, |_, _| None).unwrap();
    c.set(switch, 1.0);
    // It falls to 10 mV with 1 µs, however long the last step was.
    c.run(0.1 + 1e-6, |_, _| None).unwrap();
    let wanted = 0.01 + 9.99 * (-1.0_f64).exp();
    assert!((c.volts(out) - wanted).abs() < 0.2, "{} {wanted}", c.volts(out));
    assert!((c.time() - 0.100001).abs() < 1e-12);
}

/// An inverter with hysteresis that swings by itself. Its period follows from its two thresholds.
#[test]
fn a_crossing_is_found_in_time() {
    let mut c = live(
        "osc\nV1 vdd 0 5\nRh vdd y 50\nRl y 0 1G\nR1 y a 100k\nC1 a 0 10n\nR9 a 0 1G",
        1.0 / 60.0,
    );
    let a = c.node("a").unwrap();
    let (high, low) = (c.element("rh").unwrap(), c.element("rl").unwrap());
    let (up, down) = (2.7, 1.8);
    let mut is_high = true;
    let mut falls = Vec::new();
    while c.time() < 0.05 {
        c.run(0.05, |before, now| {
            let goal = if is_high { up } else { down };
            let is_over = |v: f64| if is_high { v >= goal } else { v <= goal };
            (is_over(now[a]) && !is_over(before[a]))
                .then(|| (goal - before[a]) / (now[a] - before[a]))
        })
        .unwrap();
        let v = c.volts(a);
        if is_high && v >= up || !is_high && v <= down {
            is_high = !is_high;
            c.set(high, if is_high { 50.0 } else { 1e9 });
            c.set(low, if is_high { 1e9 } else { 50.0 });
            if !is_high {
                falls.push(c.time());
            }
        }
    }
    let rc = 100_050.0 * 10e-9;
    let wanted = rc * ((5.0 - down) / (5.0 - up) * up / down).ln();
    let turns = falls.len() - 1;
    let period = (falls[turns] - falls[0]) / turns as f64;
    assert!((period / wanted - 1.0).abs() < 2e-3, "{period} {wanted}");
    // Some seventy rounds a turn are enough for that.
    assert!(c.rounds() < 70 * turns, "{} for {turns}", c.rounds());
}
