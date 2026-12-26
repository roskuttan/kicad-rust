//! The Smith chart: what comes back, drawn where its impedance is. The middle is a perfect match.

use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, text};
use ecad_wave::{Complex, Touchstone};
use std::f64::consts::TAU;

/// What comes back at each frequency.
pub(crate) struct Trace {
    pub hertz: Vec<f64>,
    pub back: Vec<Complex>,
}

impl Trace {
    /// From the first port to one of them.
    pub fn of(t: &Touchstone, port: usize) -> Trace {
        let back = t.values.iter().map(|s| s.at(port, 0)).collect();
        Trace { hertz: t.hertz.clone(), back }
    }

    /// Between the two points that are known.
    pub fn at(&self, hertz: f64) -> Option<Complex> {
        let next = self.hertz.partition_point(|f| *f < hertz);
        let (i, j) = (next.checked_sub(1)?, next);
        let (a, b) = (self.hertz[i], *self.hertz.get(j)?);
        let part = Complex::from((hertz - a) / (b - a));
        Some(self.back[i] + (self.back[j] - self.back[i]) * part)
    }
}

pub(crate) struct Shown<'a> {
    pub trace: &'a Trace,
    pub color: Color,
    /// Points instead of a line, for what was measured.
    pub is_dots: bool,
}

/// Lines of equal resistance and reactance, as parts of 50 ohms.
const OHMS: [f64; 3] = [0.3, 1.0, 3.0];

/// What a circle is drawn from.
const PIECES: u32 = 96;

pub(crate) fn smith(
    ui: &mut Ui,
    area: Area,
    shown: &[Shown],
    band: Option<[f64; 2]>,
    here: Option<f64>,
) {
    let r = area.w.min(area.h) / 2.0;
    let middle = [area.x + area.w / 2.0, area.y + area.h / 2.0];
    let at = |v: Complex| [middle[0] + r * v.re as f32, middle[1] - r * v.im as f32];
    ui.fill(Area::new(middle[0] - r, middle[1] - r, 2.0 * r, 2.0 * r), r, theme::GROUND);
    // A circle, as far as it lies in the chart.
    let ring = |ui: &mut Ui, x: f64, y: f64, radius: f64, color: Color| {
        // Of large circles only a short piece is seen.
        let count = if radius > 1.5 { 4 * PIECES } else { PIECES };
        let point = |i: u32| {
            let turn = f64::from(i) / f64::from(count) * TAU;
            Complex::new(x + radius * turn.cos(), y + radius * turn.sin())
        };
        for (a, b) in (0..count).map(|i| (point(i), point(i + 1))) {
            if a.magnitude().max(b.magnitude()) < 1.001 {
                ui.line(at(a), at(b), 1.0, color);
            }
        }
    };
    for ohms in OHMS {
        ring(ui, ohms / (1.0 + ohms), 0.0, 1.0 / (1.0 + ohms), theme::PANEL_EDGE);
        ring(ui, 1.0, 1.0 / ohms, 1.0 / ohms, theme::PANEL_EDGE);
        ring(ui, 1.0, -1.0 / ohms, 1.0 / ohms, theme::PANEL_EDGE);
    }
    ui.line([middle[0] - r, middle[1]], [middle[0] + r, middle[1]], 1.0, theme::PANEL_EDGE);
    ring(ui, 0.0, 0.0, 1.0, theme::CONTROL);
    for ohms in OHMS {
        let [x, y] = at(Complex::from((ohms - 1.0) / (ohms + 1.0)));
        let place = Area::new(x + 3.0, y - 15.0, 30.0, 14.0);
        let words = format!("{:.0}", 50.0 * ohms);
        ui.text(place, Side::Left, &words, text(theme::SMALL, theme::FAINT));
    }
    for s in shown {
        let all: Vec<(f64, [f32; 2])> =
            s.trace.hertz.iter().zip(&s.trace.back).map(|(&f, &v)| (f, at(v))).collect();
        let is_in = |f: f64| band.is_none_or(|[a, b]| (a..=b).contains(&f));
        // Far from the band the trace only runs around the chart.
        let near =
            |f: f64| band.is_none_or(|[a, b]| f > a - 4.0 * (b - a) && f < b + 4.0 * (b - a));
        if s.is_dots {
            for (_, [x, y]) in all.iter().filter(|p| near(p.0)) {
                ui.fill(Area::new(x - 1.5, y - 1.5, 3.0, 3.0), 1.5, s.color);
            }
            continue;
        }
        for pair in all.windows(2).filter(|p| near(p[0].0) && near(p[1].0)) {
            let is_wide = band.is_some() && is_in(pair[0].0) && is_in(pair[1].0);
            ui.line(pair[0].1, pair[1].1, if is_wide { 3.5 } else { 1.5 }, s.color);
        }
    }
    if let Some([x, y]) = here.and_then(|f| shown.first()?.trace.at(f)).map(at) {
        for (r, color) in [(5.5, theme::GROUND), (3.5, theme::TEXT)] {
            ui.fill(Area::new(x - r, y - r, 2.0 * r, 2.0 * r), r, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_between_two_frequencies() {
        let trace = Trace {
            hertz: vec![1.0, 3.0],
            back: vec![Complex::new(0.0, 0.0), Complex::new(1.0, -1.0)],
        };
        let v = trace.at(2.0).unwrap();
        assert_eq!((v.re, v.im), (0.5, -0.5));
        assert!(trace.at(4.0).is_none() && trace.at(0.5).is_none());
    }
}
