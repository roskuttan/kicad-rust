//! What stands in space: insulation, copper, and where a signal goes in.

use crate::grid::Axis;

/// A place in millimetres.
pub type Point = [f64; 3];

/// Whether a place in the plane belongs to a shape.
pub type Shape<'a> = Box<dyn Fn(f64, f64) -> bool + Send + Sync + 'a>;

/// Something of one material between two heights.
pub struct Solid<'a> {
    pub shape: Shape<'a>,
    pub from: f64,
    pub to: f64,
    pub permittivity: f64,
    /// The loss tangent.
    pub loss: f64,
}

/// Copper so thin that it has no height in the grid.
pub struct Sheet<'a> {
    pub shape: Shape<'a>,
    pub height: f64,
    /// The resistance of a square, in ohms, at the frequency that is of interest. Zero for copper without
    /// any loss.
    pub square: f64,
}

/// Copper straight up, such as a plated hole.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Post {
    pub at: [f64; 2],
    pub from: f64,
    pub to: f64,
}

/// A source with a resistance between two places, along one direction of the grid.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Feed {
    pub from: Point,
    pub to: Point,
    /// How wide it is across, in both other directions, from the middle to each side.
    pub half: [f64; 2],
    pub ohms: f64,
}

pub struct Scene<'a> {
    pub axes: [Axis; 3],
    /// Later ones take the place of earlier ones.
    pub solids: Vec<Solid<'a>>,
    pub sheets: Vec<Sheet<'a>>,
    pub posts: Vec<Post>,
    pub feeds: Vec<Feed>,
    /// For which frequency the losses are right.
    pub hertz: f64,
    /// Whether nothing comes back from the faces of the grid. If not, they are of copper.
    pub is_open: bool,
}
