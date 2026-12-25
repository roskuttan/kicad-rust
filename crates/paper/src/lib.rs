//! Writes scenes as PDF and SVG. Lines stay lines and areas stay areas, so both are sharp at any
//! size, and the text of schematics can be searched and copied.

mod color;
pub mod pages;
mod pdf;
mod shapes;
mod svg;

pub use color::color;
pub use pdf::pdf;
pub use svg::svg;

use ecad_geom::Rect;
use ecad_scene::{Scene, Surface, Word};

/// Red, green, blue and opacity, 0 to 1.
pub type Color = [f32; 4];

/// One sheet of paper with a part of a scene on it.
pub struct Page<'a> {
    pub scene: &'a Scene,
    /// What is drawn, from the bottom up.
    pub paints: Vec<(Surface, Color)>,
    /// What lies below. White or nothing if there is none.
    pub paper: Option<Color>,
    /// The part of the scene that fills the page.
    pub area: Rect,
    /// 1 for the true size.
    pub scale: f64,
    /// Seen from the back.
    pub flipped: bool,
    pub title: String,
    /// How far down it is in the list of pages.
    pub depth: usize,
    /// Text that can be searched and copied.
    pub words: Vec<Word>,
    /// A click into one of these goes to the page with that number, counted from 0.
    pub links: Vec<(Rect, usize)>,
}
