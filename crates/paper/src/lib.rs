//! Writes scenes as PDF and SVG. Lines stay lines and areas stay areas, so both are sharp at any
//! size, and the text of schematics can be searched and copied.

mod color;
mod drill;
pub mod pages;
mod pdf;
mod shapes;
mod svg;

pub use color::color;
pub use drill::drill_map;
pub use pdf::pdf;
pub use svg::svg;

use ecad_geom::{Pt, Rect};
use ecad_scene::{Scene, Surface, Word};

/// Red, green, blue and opacity, 0 to 1.
pub type Color = [f32; 4];

/// The frame and title block of a page. They have their true size, and are not turned over.
pub struct PageFrame {
    pub scene: Scene,
    pub color: Color,
    pub words: Vec<Word>,
}

/// Something on a page.
struct Part<'a> {
    scene: &'a Scene,
    paints: Vec<(Surface, Color)>,
    words: &'a [Word],
    area: Rect,
    scale: f64,
    flipped: bool,
}

impl Page<'_> {
    /// From the bottom up.
    fn parts(&self) -> impl Iterator<Item = Part<'_>> {
        let (w, h) = self.area.size();
        let end = |v: i64| ecad_geom::round(v as f64 * self.scale);
        let frame = self.frame.as_ref().map(|f| Part {
            scene: &f.scene,
            paints: f.scene.sheets.iter().map(|s| (s.surface, f.color)).collect(),
            words: &f.words,
            area: Rect { min: Pt::default(), max: Pt { x: end(w), y: end(h) } },
            scale: 1.0,
            flipped: false,
        });
        let own = Part {
            scene: self.scene,
            paints: self.paints.clone(),
            words: &self.words,
            area: self.area,
            scale: self.scale,
            flipped: self.flipped,
        };
        frame.into_iter().chain([own])
    }
}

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
    pub frame: Option<PageFrame>,
}
