//! Operational amplifiers over time: they need a moment to follow, and can't leave their supplies.

use std::f64::consts::TAU;
use std::fmt::Write;
use std::sync::LazyLock;

/// How an amplifier behaves.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Amplifier {
    /// The frequency at which it no longer amplifies, in hertz.
    speed: f64,
    /// The fastest that its output moves, in volts a second.
    slew: f64,
    /// How near its output gets to the upper and to the lower supply, in volts.
    above: f64,
    below: f64,
    /// The most that it gives, in amperes.
    most: f64,
}

/// One of which nothing is known.
const USUAL: Amplifier = Amplifier { speed: 1e6, slew: 1e6, above: 0.05, below: 0.05, most: 0.03 };

/// How much it amplifies at rest.
const GAIN: f64 = 1e5;
/// What its output resists, in ohms.
const OHMS: f64 = 50.0;
/// It gets this much past the ends of its range inside, in volts.
const SOFT: f64 = 0.01;

static AMPLIFIERS: LazyLock<Vec<(&'static str, Amplifier)>> = LazyLock::new(|| {
    let lines = include_str!("amps.txt").lines().filter(|l| !l.starts_with('#'));
    let read = |line: &'static str| {
        let (name, rest) = line.split_once(' ')?;
        let numbers: Vec<f64> = rest.split(' ').map(str::parse).collect::<Result<_, _>>().ok()?;
        let [speed, slew, above, below, most] = numbers[..] else { return None };
        let (speed, slew, most) = (speed * 1e6, slew * 1e6, most * 1e-3);
        Some((name, Amplifier { speed, slew, above, below, most }))
    };
    lines.filter_map(read).collect()
});

fn find(names: &str) -> Option<Amplifier> {
    // `MCP6002` fits `MCP600` better than `MCP60`.
    let fits = AMPLIFIERS.iter().filter(|a| names.contains(a.0));
    fits.max_by_key(|a| a.0.len()).map(|a| a.1)
}

/// Whether figures of its data sheet are here.
pub(super) fn is_known(names: &str) -> bool {
    find(names).is_some()
}

/// Writes one between plus, minus, output, upper and lower supply.
pub(crate) fn amplifier(i: usize, names: &str, n: &[String], out: &mut String) {
    let [plus, minus, output, high, low] = n else { return };
    let Amplifier { speed, slew, above, below, most } = find(names).unwrap_or(USUAL);
    // Inside, a current charges 1 µF. It is in proportion to the inputs until it is at its most.
    let gain = TAU * speed;
    let leak = GAIN / gain * 1e6;
    let holds = slew / SOFT;
    let _ = writeln!(
        out,
        "Ba{i} 0 a{i} I=1e-6*({slew:e}*tanh({gain:e}/{slew:e}*v({plus},{minus}))\
         -{holds:e}*max(0,v(a{i},{high})+{above})+{holds:e}*max(0,v({low},a{i})+{below}))\n\
         Ca{i} a{i} 0 1u\nRa{i} a{i} 0 {leak:e}\n\
         Bo{i} 0 y{i} I={most:e}*tanh((max(v({low}),min(v({high}),v(a{i})))-v({output}))/{:e})\n\
         V{i} y{i} {output} 0\nBh{i} {high} 0 I=max(0,i(V{i}))\nBl{i} 0 {low} I=max(0,-i(V{i}))",
        most * OHMS
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_that_fits_best_counts() {
        let lines = include_str!("amps.txt").lines().filter(|l| !l.starts_with('#')).count();
        assert_eq!(AMPLIFIERS.len(), lines);
        assert_eq!(find("MCP6002-I/SN").unwrap().speed, 1e6);
        assert_eq!(find("MCP602").unwrap().speed, 2.8e6);
        assert_eq!(find("SOMETHING"), None);
    }
}
