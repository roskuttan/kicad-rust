//! The field of a pair in the plainest way there is, on a grid. Slow and rough, but it shares
//! nothing with the solver that it checks.

use ecad_signal::field::{EPSILON_0, LIGHT};

/// Two tracks over a plane, seen from the middle between them. Lengths are in cells.
pub struct Pair {
    pub width: usize,
    pub gap: usize,
    pub height: usize,
    pub copper: usize,
    pub permittivity: f64,
    /// The gap to ground copper beside the pair.
    pub ground: Option<usize>,
    /// Permittivity and thickness.
    pub mask: Option<(f64, usize)>,
}

impl Pair {
    /// The impedance of one track when both are driven against each other.
    pub fn odd(&self) -> f64 {
        1.0 / (LIGHT * (self.capacitance(true) * self.capacitance(false)).sqrt())
    }

    fn size(&self) -> (usize, usize) {
        (self.gap / 2 + self.width + 10 * self.height, 7 * self.height)
    }

    /// The voltage where it is given: on copper, in the middle and far away.
    fn voltage(&self, x: usize, y: usize) -> Option<f64> {
        let (left, right) = (self.gap / 2, self.gap / 2 + self.width);
        let is_level = (self.height..=self.height + self.copper).contains(&y);
        match (x, y) {
            (0, _) | (_, 0) => Some(0.0),
            _ if (x, y).0 == self.size().0 || y == self.size().1 => Some(0.0),
            _ if is_level && (left..=right).contains(&x) => Some(1.0),
            _ if is_level && self.ground.is_some_and(|g| x >= right + g) => Some(0.0),
            _ => None,
        }
    }

    /// Of the cell above and to the right of a point.
    fn material(&self, x: usize, y: usize) -> f64 {
        if y < self.height {
            return self.permittivity;
        }
        let Some((permittivity, thick)) = self.mask else { return 1.0 };
        let (left, right) = (self.gap / 2, self.gap / 2 + self.width);
        let over_track = x + thick >= left && x < right + thick;
        let over_ground = self.ground.is_some_and(|g| x + thick >= right + g);
        let bump = if over_track || over_ground { self.copper } else { 0 };
        if y < self.height + bump + thick { permittivity } else { 1.0 }
    }

    fn capacitance(&self, filled: bool) -> f64 {
        let (columns, rows) = self.size();
        let line = columns + 1;
        let material = |x, y| if filled { self.material(x, y) } else { 1.0 };
        let mut volts = vec![0.0; line * (rows + 1)];
        let mut weights: Vec<Option<[f64; 4]>> = vec![None; volts.len()];
        for y in 0..=rows {
            for x in 0..=columns {
                let at = y * line + x;
                match self.voltage(x, y) {
                    Some(v) => volts[at] = v,
                    None => {
                        let (a, b) = (material(x, y), material(x - 1, y));
                        let (c, d) = (material(x, y - 1), material(x - 1, y - 1));
                        weights[at] = Some([a + c, b + d, a + b, c + d]);
                    }
                }
            }
        }
        let short = columns.min(rows);
        let speed = 2.0 / (1.0 + std::f64::consts::PI / short as f64);
        for _ in 0..5 * short {
            for at in line..volts.len() - line {
                let Some([right, left, up, down]) = weights[at] else { continue };
                let sum = right * volts[at + 1]
                    + left * volts[at - 1]
                    + up * volts[at + line]
                    + down * volts[at - line];
                volts[at] += speed * (sum / (right + left + up + down) - volts[at]);
            }
        }
        // Twice the energy at one volt.
        let mut energy = 0.0;
        for y in 0..rows {
            for x in 0..columns {
                let at = y * line + x;
                let [a, b, c, d] =
                    [volts[at], volts[at + 1], volts[at + line], volts[at + line + 1]];
                let steps = [b - a, d - c, c - a, d - b].map(|v| v * v);
                energy += material(x, y) * steps.iter().sum::<f64>() / 2.0;
            }
        }
        energy * EPSILON_0
    }
}
