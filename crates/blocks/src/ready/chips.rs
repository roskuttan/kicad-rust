//! What the datasheets say about the chips of the ready blocks. Nothing here is a guess: what a
//! datasheet leaves open is asked back to the person as something to check.

/// A linear regulator with a fixed output.
pub struct Linear {
    pub symbol: &'static str,
    pub volts: f64,
    pub source: &'static str,
    /// The input it works with.
    pub input: (f64, f64),
    pub amps: f64,
    /// Currents, and the most that is lost between input and output at each.
    pub dropout: &'static [(f64, f64)],
    /// From the output voltage, as a share of it.
    pub accuracy: f64,
    /// Kelvin per watt from the chip to the air.
    pub thermal: f64,
}

/// A switching regulator that makes a lower voltage. The switches are in the chip.
pub struct Buck {
    pub symbol: &'static str,
    /// The output, if it is fixed.
    pub volts: Option<f64>,
    pub source: &'static str,
    pub input: (f64, f64),
    pub amps: f64,
    pub hertz: f64,
    /// The shortest time that the upper switch can be on, typically.
    pub on_time: f64,
    /// What the upper switch lets through before the chip limits it, at least.
    pub peak: f64,
    pub upper_switch: f64,
    pub thermal: f64,
    /// Lowest, usual and highest voltage of the feedback pin.
    pub feedback: (f64, f64, f64),
    pub rows: &'static [Row],
}

/// A line of the table of recommended parts.
pub struct Row {
    pub volts: f64,
    pub henries: f64,
    /// The lower resistor of the divider. Zero if there is none.
    pub lower: f64,
    /// Beside the upper resistor. Zero if there is none.
    pub forward: f64,
}

const fn row(volts: f64, micro: f64, kilo: f64, pico: f64) -> Row {
    Row { volts, henries: micro * 1e-6, lower: kilo * 1e3, forward: pico * 1e-12 }
}

const AP2112: &str = "Diodes AP2112 datasheet, DS39724 Rev. 2";
const AP6320: &str = "Diodes AP63200/1/3/5 datasheet, DS41326 Rev. 2";

const fn ap2112(symbol: &'static str, volts: f64, dropout: &'static [(f64, f64)]) -> Linear {
    let input = (2.5, 6.0);
    Linear {
        symbol,
        volts,
        source: AP2112,
        input,
        amps: 0.6,
        dropout,
        accuracy: 0.015,
        thermal: 184.0,
    }
}

const LOW: &[(f64, f64)] = &[(0.01, 0.008), (0.3, 0.2), (0.6, 0.4)];

pub const LINEAR: &[Linear] = &[
    ap2112("Regulator_Linear:AP2112K-1.2", 1.2, &[(0.6, 1.3)]),
    ap2112("Regulator_Linear:AP2112K-1.8", 1.8, &[(0.6, 0.7)]),
    ap2112("Regulator_Linear:AP2112K-2.5", 2.5, LOW),
    ap2112("Regulator_Linear:AP2112K-2.6", 2.6, LOW),
    ap2112("Regulator_Linear:AP2112K-3.3", 3.3, LOW),
];

const fn ap6320(
    symbol: &'static str,
    volts: Option<f64>,
    hertz: f64,
    feedback: (f64, f64, f64),
    rows: &'static [Row],
) -> Buck {
    Buck {
        symbol,
        volts,
        source: AP6320,
        input: (3.8, 32.0),
        amps: 2.0,
        hertz,
        on_time: 80e-9,
        peak: 2.5,
        upper_switch: 0.125,
        thermal: 89.0,
        feedback,
        rows,
    }
}

pub const BUCK: &[Buck] = &[
    ap6320(
        "Regulator_Switching:AP63203WU",
        Some(3.3),
        1.1e6,
        (3.27, 3.3, 3.33),
        &[row(3.3, 3.9, 0.0, 0.0)],
    ),
    ap6320(
        "Regulator_Switching:AP63205WU",
        Some(5.0),
        1.1e6,
        (4.95, 5.0, 5.05),
        &[row(5.0, 4.7, 0.0, 0.0)],
    ),
    ap6320(
        "Regulator_Switching:AP63200WU",
        None,
        500e3,
        (0.792, 0.8, 0.808),
        &[
            row(1.2, 2.2, 62.0, 100.0),
            row(1.5, 2.2, 62.0, 100.0),
            row(1.8, 3.3, 62.0, 100.0),
            row(2.5, 3.3, 62.0, 100.0),
            row(3.3, 6.8, 62.0, 100.0),
            row(5.0, 10.0, 30.0, 100.0),
            row(12.0, 10.0, 18.0, 56.0),
        ],
    ),
];
