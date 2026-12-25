//! How well air takes heat away from a board.

/// Stefan-Boltzmann, in watts for each square metre and kelvin to the fourth.
const RADIATION: f64 = 5.67e-8;
/// How much a board radiates, compared with a black body. Solder mask of any colour is near this.
const DARKNESS: f64 = 0.9;
/// What 0 °C is in kelvin.
const ZERO: f64 = 273.15;

/// The air around a board.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Air {
    pub celsius: f64,
    pub flow: Flow,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Flow {
    /// The board lies flat, and only its own warmth moves the air.
    Still,
    /// Wind along the board, in metres a second.
    Wind(f64),
    /// This many watts for each square metre and degree on each side, radiation included.
    Given(f64),
}

impl Air {
    pub fn still(celsius: f64) -> Air {
        Air { celsius, flow: Flow::Still }
    }

    /// What the flow of the air takes, in watts for each square metre and degree, on the front and
    /// on the back of a board of this size (four times its area by the length of its edge, in
    /// metres) that is so much warmer than the air. (J. P. Holman, Heat transfer: the simplified
    /// equations for air, and those for a plate along the wind.)
    pub(crate) fn flows(&self, size: f64, warmer: f64) -> [f64; 2] {
        let own = (warmer.max(0.1) / size.max(1e-3)).powf(0.25);
        match self.flow {
            Flow::Still => [1.32 * own, 0.59 * own],
            Flow::Wind(speed) => {
                let blown = 3.9 * (speed / size.max(1e-3)).sqrt();
                // The stronger of both leads.
                [1.32 * own, 0.59 * own].map(|own| (own.powi(3) + blown.powi(3)).cbrt())
            }
            Flow::Given(all) => [all; 2],
        }
    }

    /// What a place of this temperature radiates, in watts for each square metre and degree.
    pub(crate) fn radiates(&self, celsius: f64) -> f64 {
        if matches!(self.flow, Flow::Given(_)) {
            return 0.0;
        }
        let (warm, cold) = (celsius + ZERO, self.celsius + ZERO);
        DARKNESS * RADIATION * (warm * warm + cold * cold) * (warm + cold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_air_takes_about_ten_watts() {
        // Makers and handbooks use 8 to 12 W/m²K in all for boards in still air.
        let air = Air::still(25.0);
        for (size, warmer) in [(0.1, 20.0), (0.05, 40.0), (0.2, 40.0)] {
            let [front, back] = air.flows(size, warmer);
            let mean = (front + back) / 2.0 + air.radiates(25.0 + warmer);
            assert!((8.5..12.5).contains(&mean), "{size} {warmer}: {mean}");
        }
    }

    #[test]
    fn wind_cools() {
        let air = Air { celsius: 25.0, flow: Flow::Wind(2.0) };
        let [front, back] = air.flows(0.1, 30.0);
        assert!((17.0..19.5).contains(&front) && back < front && back > 17.0);
    }
}
