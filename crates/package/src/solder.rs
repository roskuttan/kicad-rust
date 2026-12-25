//! How large pads have to be, so that the solder holds and can be seen. The formulas and most of the
//! numbers are those of IPC-7351B, as KiCad's own footprints are made with them.

use crate::Size;

/// How much room there is for solder.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Density {
    /// Small pads, for boards that are very full.
    Least,
    #[default]
    Nominal,
    /// Large pads, for soldering by hand and rough use.
    Most,
}

/// What pads have beyond the lead, in millimetres.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Solder {
    pub toe: f64,
    pub heel: f64,
    pub side: f64,
    /// The free room around the part.
    pub courtyard: f64,
    /// Lengths are multiples of this.
    pub step: f64,
}

/// The kinds of leads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Lead {
    GullWing { is_fine: bool },
    Flat,
    None,
    NonePulledBack,
    Chip { is_small: bool },
}

impl Solder {
    pub fn of(lead: Lead, density: Density) -> Solder {
        let all = match lead {
            Lead::GullWing { is_fine: false } => {
                [(0.15, 0.25, 0.01, 0.1), (0.35, 0.35, 0.03, 0.25), (0.55, 0.45, 0.05, 0.5)]
            }
            Lead::GullWing { is_fine: true } => {
                [(0.15, 0.25, -0.04, 0.1), (0.35, 0.35, -0.02, 0.25), (0.55, 0.45, 0.01, 0.5)]
            }
            Lead::Flat => [(0.1, 0.0, 0.0, 0.1), (0.2, 0.0, 0.0, 0.15), (0.3, 0.0, 0.05, 0.2)],
            Lead::None => [(0.2, 0.0, -0.04, 0.1), (0.3, 0.0, -0.04, 0.25), (0.4, 0.0, -0.04, 0.5)],
            Lead::NonePulledBack => {
                [(-0.05, -0.05, -0.05, 0.1), (0.0, 0.0, 0.0, 0.25), (0.05, 0.05, 0.05, 0.5)]
            }
            Lead::Chip { is_small: true } => {
                [(0.1, 0.0, -0.05, 0.1), (0.2, 0.0, 0.0, 0.15), (0.3, 0.0, 0.05, 0.2)]
            }
            Lead::Chip { is_small: false } => {
                [(0.15, 0.0, -0.05, 0.1), (0.35, 0.0, 0.0, 0.25), (0.55, 0.0, 0.05, 0.5)]
            }
        };
        let (toe, heel, side, courtyard) = all[density as usize];
        let step = if lead == (Lead::Chip { is_small: true }) { 0.02 } else { 0.05 };
        Solder { toe, heel, side, courtyard, step }
    }
}

/// How exactly boards are made and parts are placed.
const MADE: f64 = 0.1;
const PLACED: f64 = 0.05;

/// Two rows of pads that face each other.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rows {
    /// From the inner end of one pad to that of the other.
    pub inside: f64,
    pub outside: f64,
    pub width: f64,
}

fn round(value: f64, step: f64) -> f64 {
    (value / step).round_ties_even() * step
}

impl Rows {
    /// `span` is from the tip of one lead to that of the other, `gap` between their inner ends.
    pub fn new(solder: &Solder, span: Size, gap: Size, width: Size) -> Rows {
        let spread = |varies: f64| (varies * varies + MADE * MADE + PLACED * PLACED).sqrt();
        let (_, gap_max, gap_varies) = gap.likely();
        let (span_min, _, span_varies) = span.likely();
        let (width_min, _, width_varies) = width.likely();
        Rows {
            inside: round(gap_max - 2.0 * solder.heel - spread(gap_varies), solder.step),
            outside: round(span_min + 2.0 * solder.toe + spread(span_varies), solder.step),
            width: round(width_min + 2.0 * solder.side + spread(width_varies), solder.step),
        }
    }

    /// Keeps clear of a pad in the middle.
    pub fn clear_of(mut self, middle: f64) -> Rows {
        if middle > 0.0 {
            self.inside = self.inside.max(middle + 2.0 * TO_MIDDLE);
        }
        self
    }

    /// The middle of the pads, from the middle of the part.
    pub fn at(&self) -> f64 {
        (self.outside + self.inside) / 4.0
    }

    pub fn length(&self) -> f64 {
        (self.outside - self.inside) / 2.0
    }
}

/// Between the pad in the middle and the others.
const TO_MIDDLE: f64 = 0.2;

/// The diameter of the pad for a ball that melts.
pub(crate) fn ball_pad(ball: f64, density: Density) -> f64 {
    let part = [0.75, 0.8, 0.85][density as usize];
    round(ball * part, 0.01)
}
