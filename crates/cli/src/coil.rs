//! Coils of `ecad vna`: what they are, and the capacitor that tunes them.

use ecad_advice::Advisor;
use ecad_antenna::{Band, Coil};
use ecad_board::{Board, NetId};
use ecad_roles::{Kind, NetKind};
use ecad_sim::Complex;
use ecad_wave::Touchstone;
use ecad_wave::dense::Square;
use ecad_wave::touchstone::reflection;
use std::f64::consts::PI;

/// How far the inductance was off from published, measured windings.
const OFF: &str = "0.6 to 1.3 %";

/// What of the inductance the copper nearby may take before a reader notices.
const FEW: f64 = 0.1;
const MUCH: f64 = 0.35;

/// Capacitors that are fitted between the ends of a coil, in farads, also those over ground.
fn fitted(advisor: &Advisor, board: &Board, [a, b]: [NetId; 2]) -> f64 {
    let (mut between, mut to_ground) = (0.0, [0.0; 2]);
    for (part, f) in advisor.roles.parts.iter().zip(&board.footprints) {
        let value = f.field("Value").and_then(ecad_roles::value::farads);
        let (Kind::Capacitor, [p, q], Some(value)) = (part.kind, &part.pads[..], value) else { continue };
        let is_ground = |n: NetId| advisor.roles.kind(n) == NetKind::Ground;
        for (x, y) in [(p.net, q.net), (q.net, p.net)] {
            match (x == a, x == b) {
                (true, false) if y == b => between += value,
                (true, false) if is_ground(y) => to_ground[0] += value,
                (false, true) if is_ground(y) => to_ground[1] += value,
                _ => {}
            }
        }
    }
    let [x, y] = to_ground;
    between + if x + y > 0.0 { x * y / (x + y) } else { 0.0 }
}

fn pico(farads: f64) -> String {
    let v = farads * 1e12;
    if v < 10.0 { format!("{v:.1} pF") } else { format!("{v:.0} pF") }
}

/// Says what a coil is and what it needs. Gives what an analyzer would see of it, with and without the capacitor.
pub fn tell(advisor: &Advisor, board: &Board, coil: &Coil, band: Option<[f64; 2]>, chip: Option<f64>) -> [Touchstone; 2] {
    let name = |net: NetId| board.nets.get(net.0 as usize).map_or("no net", |n| n.trim_start_matches('/'));
    let hertz = band.or(coil.band.map(|b: Band| [b.from, b.to])).map_or(ecad_antenna::NFC.middle(), |b| (b[0] * b[1]).sqrt());
    let ([alone, _], [henries, ohms]) = (Coil::of(&coil.alone, hertz), Coil::of(&coil.on_board, hertz));
    let turn = 2.0 * PI * hertz;
    let ends = coil.ends.map(|e| {
        let f = &board.footprints[e.part as usize];
        format!("{}.{}", f.reference(), f.pads[e.pad as usize].number)
    });
    let is_one = coil.nets[0] == coil.nets[1];
    let nets = if is_one { name(coil.nets[0]).to_owned() } else { coil.nets.map(name).join(" and ") };
    println!("Coil from {} to {} on {nets}: {:.1} turns, {:.0} by {:.0} mm", ends[0], ends[1], coil.turns, coil.size[0], coil.size[1]);
    println!(
        "  {:.3} uH and {ohms:.1} ohms at {:.2} MHz, so its Q is {:.0}",
        henries * 1e6,
        hertz / 1e6,
        turn * henries / ohms
    );
    let taken = 1.0 - henries / alone;
    if taken > FEW {
        println!("  Copper near it takes {:.0} % of its inductance: whirls of current in it work against the coil.", taken * 100.0);
        let how = if taken > MUCH { "So a phone or card reader will hardly reach it" } else { "So it is read from less far away" };
        println!("  {how}. Keep its inside and a few mm around it free of copper, on all layers.");
    }
    let wanted = 1.0 / (turn * turn * henries);
    println!(
        "  To ring at {:.2} MHz it wants {} between its ends. Its own turns bring about {}",
        hertz / 1e6,
        pico(wanted),
        pico(coil.capacitance)
    );
    let there = if is_one { 0.0 } else { fitted(advisor, board, coil.nets) };
    let known = coil.capacitance + there + chip.unwrap_or(0.0);
    if there > 0.0 {
        println!("  and the capacitors on the board {}", pico(there));
    }
    let missing = wanted - known;
    match chip {
        Some(c) if missing < -0.03 * wanted => {
            let fewer = coil.turns * (wanted / known).sqrt();
            println!("  With {} in the chip it rings too low, at {:.2} MHz, and no capacitor can help.", pico(c), hertz * (wanted / known).sqrt() / 1e6);
            println!("  Why: too many turns. About {fewer:.1} would be right.");
        }
        Some(c) if missing.abs() <= 0.03 * wanted => println!("  With {} in the chip it is tuned.", pico(c)),
        Some(c) => println!("  With {} in the chip, fit {} more between its ends, or {} from each end to ground.", pico(c), pico(missing), pico(2.0 * missing)),
        None => {
            println!("  Its chip has a capacitor inside: give it with --chip PF (see its data sheet), and the rest is told.");
        }
    }
    println!("  How sure: five windings on boards that others built and measured were off by {OFF}. A phone or metal held");
    println!("  to it changes it by much more, so leave a place for a capacitor.");
    let at = |more: f64| {
        let all: Vec<f64> = (0..=400).map(|i| hertz * (0.4 + 1.2 * f64::from(i) / 400.0)).collect();
        let back = |&f: &f64| {
            let turn = 2.0 * PI * f;
            let track = Complex::new(ohms * (f / hertz).sqrt(), turn * henries);
            let all = Complex::from(1.0) / track + Complex::new(0.0, turn * (coil.capacitance + there + more));
            Square { size: 1, values: vec![reflection(Complex::from(1.0) / all, 50.0)] }
        };
        Touchstone { values: all.iter().map(back).collect(), hertz: all, ohms: vec![50.0] }
    };
    [at(0.0), at((wanted - coil.capacitance - there).max(0.0))]
}
