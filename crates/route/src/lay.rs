//! What single tracks and pairs have in common while they are laid.

use crate::item::Net;
use crate::line::Line;
use crate::settings::Sizes;
use crate::world::{ItemId, NodeId, World};
use ecad_geom::{Nm, Pt, Rect};
use std::fmt::Debug;

pub trait Lay: Debug + Send {
    /// Lays to a point. `target` is what is there, if it may end on it. False if there is no way
    /// at all.
    fn go_to(&mut self, world: &mut World, to: Pt, target: Option<ItemId>) -> bool;

    /// The same with all corners that it needs to get there. False if it does not get there.
    fn lead(&mut self, world: &mut World, to: Pt, target: Option<ItemId>) -> bool {
        self.go_to(world, to, target) && self.is_ok()
    }

    /// Keeps what there is. True if that is the end, false if it goes on from there or can't be
    /// kept.
    fn fix(&mut self, world: &mut World, target: Option<ItemId>, finish: bool) -> bool;

    /// Takes back the last [`Lay::fix`]. Returns where the part had started that is being laid.
    fn undo(&mut self, world: &mut World) -> Option<Pt>;

    /// The branch to make part of the board, if anything has been placed.
    fn finish(&mut self, world: &mut World) -> Option<NodeId>;

    /// Goes on on another layer, if that is possible without a via.
    fn set_layer(&mut self, world: &mut World, layer: i16) -> bool;

    /// Ends with a via, or not.
    fn set_via(&mut self, world: &mut World, with_via: bool);

    /// Starts diagonally instead of straight, or the other way round.
    fn flip(&mut self, world: &mut World);

    /// Lets it run in one direction only.
    fn set_one_side(&mut self, _on: bool) {}

    fn set_sizes(&mut self, sizes: Sizes, world: &World);

    /// How far apart the outlines of each two lines are, one row after the other. Only for those
    /// that lay several nets side by side.
    fn set_gaps(&mut self, _gaps: Vec<Nm>) {}

    fn set_view(&mut self, view: Option<Rect>);

    /// As they are now. The width can be that of a track that this goes on with.
    fn sizes(&self) -> Sizes;

    fn layer(&self) -> i16;

    fn nets(&self) -> Vec<Net>;

    /// Whether it lays both lines of a pair.
    fn is_pair(&self) -> bool {
        false
    }

    /// Where the part starts that is not fixed yet, and where it got to.
    fn ends(&self) -> (Pt, Pt);

    /// The same for each line, in the order of the nets.
    fn all_ends(&self) -> Vec<(Pt, Pt)> {
        vec![self.ends()]
    }

    /// What is not fixed yet.
    fn lines(&self) -> Vec<Line>;

    /// The branch with everything that has changed, but without the lines being laid.
    fn node(&self) -> NodeId;

    /// The branch that the lines are laid on.
    fn current(&self) -> NodeId;

    /// Whether [`Lay::fix`] would keep what is shown.
    fn is_ok(&self) -> bool {
        true
    }

    fn is_placing_via(&self) -> bool;

    /// Whether it is complete.
    fn is_done(&self) -> bool;
}
