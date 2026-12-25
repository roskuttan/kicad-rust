//! Values that parts are sold with, and how they are written.

const E24: [f64; 24] = [
    1.0, 1.1, 1.2, 1.3, 1.5, 1.6, 1.8, 2.0, 2.2, 2.4, 2.7, 3.0, 3.3, 3.6, 3.9, 4.3, 4.7, 5.1, 5.6,
    6.2, 6.8, 7.5, 8.2, 9.1,
];

/// The 96 steps of resistors with one percent, from 1 up to 10.
fn e96() -> impl Iterator<Item = f64> {
    (0..96).map(|i| (10f64.powf(f64::from(i) / 96.0) * 100.0).round() / 100.0)
}

/// The two resistors, upper and lower, that bring `ratio` = upper / lower closest. The lower one
/// is near `lower`. Usual values are taken if they are good to half a percent.
pub fn divider(ratio: f64, lower: f64) -> (f64, f64) {
    let best = |steps: &[f64]| {
        let all = |around: f64| {
            let decade = 10f64.powf(around.log10().floor());
            [decade / 10.0, decade, decade * 10.0]
                .into_iter()
                .flat_map(|d| steps.iter().map(move |s| s * d))
                .collect::<Vec<_>>()
        };
        let mut best = (f64::MAX, 0.0, 0.0);
        for low in all(lower).into_iter().filter(|r| (0.84..1.16).contains(&(r / lower))) {
            for up in all(ratio * low) {
                let off = (up / low / ratio - 1.0).abs();
                if off < best.0 - 1e-9 {
                    best = (off, up, low);
                }
            }
        }
        best
    };
    let usual = best(&E24);
    // The steps of 96 are so even that their ratios are few. With the others there are more.
    let (_, up, low) = match usual.0 <= 0.005 {
        true => usual,
        false => best(&e96().chain(E24).collect::<Vec<_>>()),
    };
    (up, low)
}

/// The lowest usual rating of a ceramic capacitor that is at least this.
pub fn rating(volts: f64) -> Option<f64> {
    [6.3, 10.0, 16.0, 25.0, 35.0, 50.0, 100.0].into_iter().find(|r| *r >= volts - 1e-9)
}

/// `4.7uH`, `62k`: at most three digits.
pub fn text(value: f64, unit: &str) -> String {
    let steps =
        [(1e6, "M"), (1e3, "k"), (1.0, ""), (1e-3, "m"), (1e-6, "u"), (1e-9, "n"), (1e-12, "p")];
    let step = steps.iter().find(|(s, _)| value.abs() >= s * 0.9995);
    let (step, letter) = step.copied().unwrap_or((1.0, ""));
    let number = value / step;
    let places = if number >= 99.95 {
        0
    } else if number >= 9.995 {
        1
    } else {
        2
    };
    let digits = format!("{number:.places$}");
    let digits = match digits.contains('.') {
        true => digits.trim_end_matches('0').trim_end_matches('.'),
        false => &digits,
    };
    format!("{digits}{letter}{unit}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_written_as_people_do() {
        assert_eq!(text(3.9e-6, "H"), "3.9uH");
        assert_eq!(text(100e-9, "F"), "100nF");
        assert_eq!(text(22e-6, "F"), "22uF");
        assert_eq!(text(182e3, ""), "182k");
        assert_eq!(text(5100.0, ""), "5.1k");
        assert_eq!(text(0.5, "A"), "500mA");
        assert_eq!(text(0.0, "W"), "0W");
    }

    #[test]
    fn dividers_are_close() {
        for volts in [1.2, 1.35, 1.8, 2.5, 3.0, 9.0, 12.0] {
            let ratio = volts / 0.8 - 1.0;
            let (up, low) = divider(ratio, 30e3);
            assert!((0.8 * (1.0 + up / low) / volts - 1.0).abs() < 0.005, "{volts}: {up} {low}");
        }
    }
}
