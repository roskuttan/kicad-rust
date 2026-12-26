//! What a device may send out by accident, as the standards say.

/// The most that a device for the home may send, 3 m away.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rule {
    /// 47 CFR 15.109 and 15.209, for the United States.
    Fcc,
    /// CISPR 32 class B, which EN 55032 took over, for Europe and most other countries.
    Cispr,
}

impl Rule {
    pub const ALL: [Rule; 2] = [Rule::Fcc, Rule::Cispr];

    pub fn name(self) -> &'static str {
        match self {
            Rule::Fcc => "FCC part 15, class B",
            Rule::Cispr => "CISPR 32 / EN 55032, class B",
        }
    }

    /// In decibels over a microvolt per metre, 3 m away. Up to 1 GHz for a quasi-peak detector that hears
    /// 120 kHz at once, above that for the average in 1 MHz.
    pub fn at(self, hertz: f64) -> Option<f64> {
        let mega = hertz / 1e6;
        if !(30.0..=40_000.0).contains(&mega) {
            return None;
        }
        match self {
            Rule::Fcc => {
                let microvolts: f64 = match mega {
                    m if m < 88.0 => 100.0,
                    m if m < 216.0 => 150.0,
                    m if m < 960.0 => 200.0,
                    _ => 500.0,
                };
                Some(20.0 * microvolts.log10())
            }
            // 30 and 37 dB at 10 m are 10 dB more at 3 m.
            Rule::Cispr if mega < 230.0 => Some(40.0),
            Rule::Cispr if mega < 1000.0 => Some(47.0),
            Rule::Cispr if mega < 3000.0 => Some(50.0),
            Rule::Cispr if mega <= 6000.0 => Some(54.0),
            Rule::Cispr => None,
        }
    }
}

/// The least of all rules.
pub fn strictest(hertz: f64) -> Option<f64> {
    Rule::ALL.iter().filter_map(|r| r.at(hertz)).reduce(f64::min)
}

/// Up to where a device has to be measured whose quickest clock is this, in hertz (15.33, CISPR 32 table A).
pub fn measured_up_to(clock: f64) -> f64 {
    match clock / 1e6 {
        c if c < 108.0 => 1e9,
        c if c < 500.0 => 2e9,
        c if c < 1000.0 => 5e9,
        _ => 6e9,
    }
}

/// Bands above 960 MHz where only the low general limit is allowed, even for radios (47 CFR 15.205), in MHz.
const KEPT_FREE: [[f64; 2]; 28] = [
    [960.0, 1240.0],
    [1300.0, 1427.0],
    [1435.0, 1626.5],
    [1645.5, 1646.5],
    [1660.0, 1710.0],
    [1718.8, 1722.2],
    [2200.0, 2300.0],
    [2310.0, 2390.0],
    [2483.5, 2500.0],
    [2690.0, 2900.0],
    [3260.0, 3267.0],
    [3332.0, 3339.0],
    [3345.8, 3358.0],
    [3600.0, 4400.0],
    [4500.0, 5150.0],
    [5350.0, 5460.0],
    [7250.0, 7750.0],
    [8025.0, 8500.0],
    [9000.0, 9200.0],
    [9300.0, 9500.0],
    [10_600.0, 12_700.0],
    [13_250.0, 13_400.0],
    [14_470.0, 14_500.0],
    [15_350.0, 16_200.0],
    [17_700.0, 21_400.0],
    [22_010.0, 23_120.0],
    [23_600.0, 24_000.0],
    [31_200.0, 31_800.0],
];

/// Whether one of the bands kept free lies between these two, in hertz.
pub fn is_kept_free(from: f64, to: f64) -> bool {
    KEPT_FREE.iter().any(|b| from / 1e6 < b[1] && to / 1e6 > b[0])
}

/// The power into all directions that makes this field 3 m away, in dBm, for a field in dB over a
/// microvolt per metre.
pub fn power(field: f64) -> f64 {
    // E = sqrt(30 P) / r
    let volts = 10f64.powf(field / 20.0) * 1e-6;
    10.0 * ((volts * 3.0).powi(2) / 30.0 * 1e3).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_as_in_the_standards() {
        let fcc = |mega: f64| Rule::Fcc.at(mega * 1e6).unwrap();
        assert!((fcc(50.0) - 40.0).abs() < 0.01);
        assert!((fcc(100.0) - 43.52).abs() < 0.01);
        assert!((fcc(500.0) - 46.02).abs() < 0.01);
        assert!((fcc(2000.0) - 53.98).abs() < 0.01);
        assert_eq!(Rule::Cispr.at(100e6), Some(40.0));
        assert_eq!(Rule::Cispr.at(20e6), None);
        assert_eq!(strictest(100e6), Some(40.0));
        // 500 microvolts per metre at 3 m are 75 nW.
        assert!((power(fcc(5000.0)) + 41.25).abs() < 0.02);
    }

    #[test]
    fn harmonics_of_wi_fi() {
        assert!(is_kept_free(4800e6, 4967e6));
        assert!(is_kept_free(7200e6, 7450.5e6));
        assert!(!is_kept_free(5200e6, 5300e6));
    }
}
