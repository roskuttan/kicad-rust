//! Parts that go to where they work better.

use crate::Advisor;
use ecad_arrange::place_near;
use ecad_board::{Board, Edit, EditError, Footprint};
use ecad_geom::{Angle, Pt};
use ecad_roles::PadRef;
use ecad_sexpr::NodeId;

/// A new place for a part.
#[derive(Clone, Copy, Debug)]
pub struct Shift {
    node: NodeId,
    from: Pt,
    to: Pt,
    turn: Angle,
}

impl Shift {
    pub fn apply(&self, e: &mut Edit) -> Result<(), EditError> {
        if self.turn.0 != 0.0 {
            e.rotate(&[self.node], self.from, self.turn)?;
        }
        e.translate(&[self.node], self.to - self.from)
    }

    /// Turns a part half around a point.
    pub fn half_turn(part: &Footprint, about: Pt) -> Shift {
        let from = part.transform.translate;
        let to = about + about - from;
        Shift { node: part.node, from, to, turn: Angle(180.0) }
    }

    /// Where a point of the part comes to lie.
    pub fn moved(&self, p: Pt) -> Pt {
        (p - self.from).rotated(self.turn) + self.to
    }
}

impl Advisor {
    /// Whether a part can go elsewhere without tearing tracks off.
    pub(crate) fn is_free(&self, board: &Board, part: u32) -> bool {
        !board.footprints[part as usize].locked && !self.room.is_tied(part)
    }

    /// Brings a pad as near to a point as there is room.
    pub(crate) fn bring(&self, board: &Board, pad: PadRef, target: Pt) -> Option<Shift> {
        let part = &board.footprints[pad.part as usize];
        let (to, angle) =
            place_near(board, self.roles.clone(), part.node, pad.pad as usize, target)?;
        let turn = Angle(angle.0 - part.transform.rotate.0).normalized();
        Some(Shift { node: part.node, from: part.transform.translate, to, turn })
    }
}
