//! Pages of schematics and boards as people want them on paper.

use crate::{Color, Page, color};
use ecad_board::{Board, Layer};
use ecad_geom::{Pt, Rect, round};
use ecad_scene::{Scene, Sheet, Surface};
use ecad_schematic::{Classes, Design};

/// Room around a board, in millimetres.
const ROOM: f64 = 10.0;
/// Paper from A4 up, the short side first.
const PAPERS: [(f64, f64); 5] =
    [(210.0, 297.0), (297.0, 420.0), (420.0, 594.0), (594.0, 841.0), (841.0, 1189.0)];

#[derive(Debug, Clone, Copy)]
pub struct Style {
    /// Everything in black, without filled areas on schematics.
    pub is_black: bool,
    /// 1 for the true size.
    pub scale: f64,
}

/// Sheet `i` of a design. `wanted` are all sheets that are printed, for the links between them.
pub fn sheet<'a>(
    design: &Design,
    classes: &Classes,
    i: usize,
    scene: &'a Scene,
    paints: impl IntoIterator<Item = (Surface, Color)>,
    wanted: &[usize],
    style: Style,
) -> Page<'a> {
    let (own, page) = (&design.sheets[i], design.page(i));
    let is_fill = |s: Surface| matches!(s, Surface::Ink(i, _) if i.is_fill());
    let paints = paints.into_iter().filter(|(s, _)| !style.is_black || !is_fill(*s));
    let black =
        |(s, c): (Surface, Color)| (s, if style.is_black { [0.0, 0.0, 0.0, c[3]] } else { c });
    let size = page.paper.size;
    let links = design.sheets.iter().enumerate().filter_map(|(n, s)| {
        let (parent, symbol) = s.parent?;
        let to = wanted.iter().position(|w| *w == n)?;
        let symbol = page.sheets.get(symbol).filter(|_| parent == i)?;
        Some((Rect::of([symbol.at, symbol.at + symbol.size]), to))
    });
    let name = if own.own_name.is_empty() { "Root" } else { &own.own_name };
    Page {
        scene,
        paints: paints.map(black).collect(),
        paper: None,
        area: Rect {
            min: Pt::default(),
            max: Pt { x: round(size.x * 1e6), y: round(size.y * 1e6) },
        },
        scale: style.scale,
        flipped: false,
        title: format!("{} {name}", own.number),
        depth: own.depth,
        words: ecad_scene::page_words(design, classes, i),
        links: links.collect(),
    }
}

/// One page with these layers of a board, the last on top.
pub fn layers<'a>(scene: &'a Scene, set: &[Layer], flipped: bool, style: Style) -> Page<'a> {
    let mut surfaces: Vec<Surface> = set.iter().map(|l| Surface::Layer(*l)).collect();
    if let Some(last) = set.iter().rposition(|l| l.is_copper()) {
        surfaces.splice(last + 1..last + 1, [Surface::PlatedHoles, Surface::BareHoles]);
    }
    let paint = |s: Surface| {
        let is_layer = matches!(s, Surface::Layer(_));
        (s, if style.is_black && is_layer { [0.0, 0.0, 0.0, 1.0] } else { color(s) })
    };
    let names: Vec<String> = set.iter().map(|l| l.name()).collect();
    Page {
        scene,
        paints: surfaces.into_iter().map(paint).collect(),
        paper: None,
        area: around(scene.bounds, style.scale),
        scale: style.scale,
        flipped,
        title: names.join(", "),
        depth: 0,
        words: Vec::new(),
        links: Vec::new(),
    }
}

/// A page for each layer that has something on it, with the edge of the board.
pub fn each_layer<'a>(board: &Board, scene: &'a Scene, back: bool, style: Style) -> Vec<Page<'a>> {
    let has = |l: &Layer| {
        let sheet = scene.sheet(Surface::Layer(*l));
        sheet.is_some_and(|s: &Sheet| !s.bars.is_empty() || !s.indices.is_empty())
    };
    let mut all: Vec<Layer> = board.layers.iter().map(|l| l.layer).filter(has).collect();
    // From the front to the back, and then what is not made of copper.
    all.sort_by_key(|l| (l.copper_depth().unwrap_or(u8::MAX as _), l.index()));
    let all = all.into_iter().filter(|l| *l != Layer::EDGE);
    let page = |l: Layer| {
        // Layers of the back are drawn as one sees them, so that their text can be read.
        let page = layers(scene, &[l, Layer::EDGE], back || l.name().starts_with("B."), style);
        Page { title: l.name(), ..page }
    };
    all.map(page).collect()
}

/// The scale at which something fills an A4 page.
pub fn filling(area: Rect) -> f64 {
    let (w, h) = area.size();
    let (short, long) = (w.min(h) as f64 / 1e6, w.max(h) as f64 / 1e6);
    let room = |side: f64| side - 2.0 * ROOM;
    let scale = (room(PAPERS[0].0) / short).min(room(PAPERS[0].1) / long);
    if scale.is_finite() { scale } else { 1.0 }
}

/// The smallest paper with room for all of it, which lies in the middle.
fn around(area: Rect, scale: f64) -> Rect {
    let (w, h) = area.size();
    let mm = |v: i64| v as f64 / 1e6 * scale + 2.0 * ROOM;
    let (w, h) = (mm(w), mm(h));
    // What fills a page may be a little larger by rounding.
    let fits = |(short, long): &(f64, f64)| w.min(h) <= *short + 0.01 && w.max(h) <= *long + 0.01;
    let paper = PAPERS.into_iter().find(fits).unwrap_or((w.min(h), w.max(h)));
    let (w, h) = if w > h { (paper.1, paper.0) } else { paper };
    let middle = |a: i32, b: i32| (f64::from(a) + f64::from(b)) / 2.0;
    let (x, y) = (middle(area.min.x, area.max.x), middle(area.min.y, area.max.y));
    let half = |v: f64| v / 2.0 / scale * 1e6;
    let at = |sign: f64| Pt { x: round(x + sign * half(w)), y: round(y + sign * half(h)) };
    Rect { min: at(-1.0), max: at(1.0) }
}
