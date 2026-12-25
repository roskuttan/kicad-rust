//! How the router should behave.

use crate::dir::{CornerMode, Dir};
use crate::item::Layers;
use ecad_board::ViaKind;
use ecad_geom::{Nm, pt};
use std::time::Duration;

/// What to do with things in the way.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// Route through them and mark them.
    MarkObstacles,
    Shove,
    #[default]
    WalkAround,
}

/// How much to tidy up after pushing.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Tidying {
    Low,
    #[default]
    Medium,
    Full,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub mode: Mode,
    pub tidying: Tidying,
    /// Remove the old tracks when a new way to the same place is finished.
    pub remove_loops: bool,
    /// Leave pads at good places.
    pub smart_pads: bool,
    pub shove_vias: bool,
    /// Take the side of an obstacle that the mouse went.
    pub follow_mouse: bool,
    pub start_diagonal: bool,
    pub shove_steps: usize,
    pub shove_time: Duration,
    pub via_steps: usize,
    pub walk_steps: usize,
    /// Try to get to the other side of what is in the way first.
    pub jump_over: bool,
    pub smooth_dragged: bool,
    /// Lets the user finish a track that breaks the rules, when obstacles are marked.
    pub allow_violations: bool,
    pub free_angle: bool,
    /// Keep right and acute angles out of dragged lines.
    pub only_obtuse: bool,
    /// Change more of a line than the dragged part.
    pub optimize_dragged: bool,
    /// Choose between a diagonal and a straight start from how the mouse moves.
    pub auto_posture: bool,
    /// Finish the whole track with a click, not only up to the last corner.
    pub fix_all: bool,
    pub corners: CornerMode,
    /// Drag both lines of a differential pair together.
    pub drag_pairs: bool,
    /// Make tracks narrower at pads that are smaller than they are, and where there is no room for
    /// them at a pad.
    pub necks: bool,
    /// How much longer a track along an obstacle may get before it goes around another way.
    pub hug_limit: f64,
    /// Do nothing better than KiCad's router. Only for comparing the two step by step.
    pub like_kicad: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: Mode::default(),
            tidying: Tidying::default(),
            remove_loops: true,
            smart_pads: true,
            shove_vias: true,
            follow_mouse: true,
            start_diagonal: false,
            shove_steps: 250,
            shove_time: Duration::from_millis(250),
            via_steps: 40,
            walk_steps: 40,
            jump_over: false,
            smooth_dragged: true,
            allow_violations: false,
            free_angle: false,
            only_obtuse: false,
            optimize_dragged: false,
            auto_posture: true,
            fix_all: true,
            corners: CornerMode::default(),
            drag_pairs: true,
            necks: true,
            hug_limit: 1.5,
            like_kicad: false,
        }
    }
}

impl Settings {
    /// Whether tracks that break the rules are accepted.
    pub(crate) fn may_violate(&self) -> bool {
        self.allow_violations && self.mode == Mode::MarkObstacles
    }

    pub(crate) fn turns_by_45(&self) -> bool {
        matches!(self.corners, CornerMode::Mitered45 | CornerMode::Rounded45)
    }

    pub(crate) fn first_dir(&self) -> Dir {
        Dir::of(if self.start_diagonal { pt(1, -1) } else { pt(0, -1) })
    }
}

/// The sizes of new tracks and vias.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sizes {
    pub width: Nm,
    /// The user has chosen the width, so it counts also where a track is continued.
    pub is_width_chosen: bool,
    /// The least width the board allows.
    pub min_width: Nm,
    /// Between the two lines of a pair, and between the vias at their ends.
    pub gap: Nm,
    pub via_gap: Nm,
    pub via_diameter: Nm,
    pub via_drill: Nm,
    pub via_layers: Layers,
    pub via_kind: ViaKind,
}
