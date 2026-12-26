//! How the window is divided. The panels sit at its edges and the design has all the rest. Nothing
//! lies over the design but what belongs to a place on it, and windows that ask for something.

use crate::app::App;
use crate::theme;
use crate::ui::Area;

pub(crate) const BAR: f32 = 40.0;
/// The jobs in their order.
pub(crate) const JOBS: f32 = 36.0;
pub(crate) const FOOT: f32 = 30.0;
pub(crate) const SIDE: f32 = 272.0;
const CHECKS: f32 = 300.0;
/// The tools with their names, and without.
const TOOLS: f32 = 136.0;
const FEW_TOOLS: f32 = 40.0;
/// Below this width the names of the tools are left out.
const WIDE: f32 = 1100.0;
/// Between panels, where the ground is seen.
pub(crate) const SEAM: f32 = 1.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rooms {
    pub bar: Area,
    /// The jobs from the schematic to the files, below it.
    pub jobs: Area,
    pub tools: Area,
    /// The list of mistakes, or what the board does under power, or while it runs.
    pub checks: Area,
    pub side: Area,
    /// What to do next, above the foot.
    pub prompt: Area,
    pub foot: Area,
    /// What is left for the design.
    pub design: Area,
}

impl App {
    pub(crate) fn rooms(&self, window: Area) -> Rooms {
        let mut rest = window;
        let bar = rest.cut_top(BAR);
        rest.cut_top(SEAM);
        let mut jobs = Area::default();
        if self.panels {
            jobs = rest.cut_top(JOBS);
            rest.cut_top(SEAM);
        }
        let foot = rest.cut_bottom(FOOT);
        rest.cut_bottom(SEAM);
        let (mut tools, mut side, mut prompt) = <(Area, Area, Area)>::default();
        if self.panels {
            side = rest.cut_right(SIDE);
            rest.cut_right(SEAM);
            if !self.in_space() && !self.looks_only() {
                tools = rest.cut_left(if window.w >= WIDE { TOOLS } else { FEW_TOOLS });
                rest.cut_left(SEAM);
            }
            // Beside other boards the next step is to pick one. A course goes on.
            let is_said = !self.is_comparing() || self.guide.run().is_some();
            if self.guide.is_open() && !self.looks_only() && is_said {
                prompt = rest.cut_bottom(self.guide.height);
                rest.cut_bottom(SEAM);
            }
        }
        let mut checks = Area::default();
        let is_beside = self.shows_checks() || self.shows_power();
        let is_beside = is_beside || self.shows_signals() || self.shows_returns();
        if is_beside || self.shows_live() || self.shows_analyzer() || self.shows_wanted() {
            checks = rest.cut_left(CHECKS.min(rest.w * 0.6));
            rest.cut_left(SEAM);
        }
        Rooms { bar, jobs, tools, checks, side, prompt, foot, design: rest }
    }

    /// A panel at an edge, with the seams around it.
    pub(crate) fn dock(&mut self, area: Area) {
        if area.w <= 0.0 || area.h <= 0.0 {
            return;
        }
        self.ui.fill(area.inset(-SEAM, -SEAM), 0.0, theme::GROUND);
        self.ui.fill(area, 0.0, theme::PANEL);
        self.ui.covered |= self.ui.hovers(area);
    }
}
