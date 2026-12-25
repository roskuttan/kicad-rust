use crate::{Bar, Item, Scene, Sheet, Source, Surface, Tile, Vertex};
use earcut::Earcut;
use ecad_board::{Layer, LayerSet, NetId};
use ecad_geom::{Angle, Nm, Pt, Rect, Vec2};
use ecad_project::Picture;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Counts {
    pub bars: usize,
    pub triangles: usize,
}

/// Those of boards, which are always there.
const SURFACES: usize = Layer::COUNT + 2;

pub(crate) struct Outline {
    pub surface: usize,
    pub item: u32,
    pub points: Vec<Pt>,
    pub holes: Vec<u32>,
}

struct Cut {
    surface: usize,
    item: u32,
    points: Vec<Pt>,
    triangles: Arc<Triangles>,
}

#[derive(Debug)]
struct Triangles {
    /// In place of the points of the outline, if that had to be taken apart.
    points: Option<Vec<Pt>>,
    indices: Vec<u32>,
    bad: bool,
}

/// The triangles of large outlines from the last build. Cutting those up takes most of the time.
#[derive(Clone, Debug, Default)]
pub struct Memory(HashMap<u128, Arc<Triangles>>);

/// Outlines with fewer points are cut up again each time.
const WORTH_KEEPING: usize = 100;

impl Outline {
    fn key(&self) -> Option<u128> {
        if self.points.len() < WORTH_KEEPING {
            return None;
        }
        let mix = |h: u64, v: u64| {
            let m = ((h ^ v) as u128).wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835);
            (m as u64) ^ (m >> 64) as u64
        };
        let points = self.points.iter().map(|p| (p.x as u32 as u64) << 32 | p.y as u32 as u64);
        let values = points.chain([u64::MAX]).chain(self.holes.iter().map(|&h| h as u64));
        let (mut a, mut b) = (0x243f_6a88_85a3_08d3, 0x1319_8a2e_0370_7344);
        for v in values {
            (a, b) = (mix(a, v), mix(b, v.rotate_left(23)));
        }
        Some((a as u128) << 64 | b as u128)
    }
}

/// Collects shapes. Triangulation waits until the end, to run on all cores.
pub(crate) struct Sink {
    items: Vec<Item>,
    pub bars: Vec<Vec<Bar>>,
    /// The surfaces of a schematic, after those of boards.
    inks: Vec<Surface>,
    pub outlines: Vec<Outline>,
    tiles: Vec<Tile>,
}

impl Sink {
    pub fn new() -> Sink {
        Sink { items: Vec::new(), bars: vec![Vec::new(); SURFACES], inks: Vec::new(), outlines: Vec::new(), tiles: Vec::new() }
    }

    fn slot(&mut self, s: Surface) -> usize {
        match s {
            Surface::Layer(l) => l.index(),
            Surface::PlatedHoles => Layer::COUNT,
            Surface::BareHoles => Layer::COUNT + 1,
            Surface::Ink(..) => {
                let known = self.inks.iter().position(|i| *i == s);
                SURFACES + known.unwrap_or_else(|| {
                    self.inks.push(s);
                    self.bars.push(Vec::new());
                    self.inks.len() - 1
                })
            }
        }
    }

    /// Shapes added from here on belong to this item.
    pub fn begin(&mut self, source: Source, net: NetId) {
        self.items.push(Item { source, net });
    }

    fn item(&self) -> u32 {
        self.items.len() as u32 - 1
    }

    /// A box around `center`, turned by `angle`, `size` across, with corners of `radius`.
    pub fn block(&mut self, s: Surface, center: Vec2, size: Vec2, radius: f64, angle: Angle) {
        if size.x <= 0.0 || size.y <= 0.0 {
            return;
        }
        let along = Vec2::new(size.x / 2.0, 0.0).rotated(angle);
        let c = center.round();
        let across = size.y / 2.0;
        let bar = Bar {
            center: [c.x, c.y],
            along: [along.x as f32, along.y as f32],
            across: across as f32,
            radius: radius.clamp(0.0, across.min(size.x / 2.0)) as f32,
            item: self.item(),
        };
        let slot = self.slot(s);
        self.bars[slot].push(bar);
    }

    /// A picture around `center`, turned by `angle`.
    pub fn picture(&mut self, surface: Surface, center: Pt, angle: Angle, opacity: f32, scale: f64, picture: &Arc<Picture>) {
        // Makes sure that the surface is there.
        self.slot(surface);
        let half = picture.size(scale).scaled(0.5);
        let across = Vec2::new(half.x, 0.0).rotated(angle);
        let down = Vec2::new(0.0, half.y).rotated(angle);
        let pair = |v: Vec2| [v.x as f32, v.y as f32];
        self.tiles.push(Tile {
            surface,
            center: [center.x, center.y],
            across: pair(across),
            down: pair(down),
            opacity,
            picture: picture.clone(),
            item: self.item(),
        });
    }

    pub fn disc(&mut self, s: Surface, center: Vec2, diameter: f64) {
        self.block(s, center, Vec2::new(diameter, diameter), diameter / 2.0, Angle::ZERO);
    }

    /// A line with round ends.
    pub fn line(&mut self, s: Surface, a: Vec2, b: Vec2, width: f64) {
        let d = b - a;
        let length = d.length();
        if length == 0.0 {
            return self.disc(s, a, width);
        }
        let c = a + d.scaled(0.5);
        let along = d.scaled(0.5 * (1.0 + width / length));
        let c = c.round();
        let half = (width / 2.0) as f32;
        let bar = Bar {
            center: [c.x, c.y],
            along: [along.x as f32, along.y as f32],
            across: half,
            radius: half,
            item: self.item(),
        };
        let slot = self.slot(s);
        self.bars[slot].push(bar);
    }

    pub fn polyline(&mut self, s: Surface, points: impl IntoIterator<Item = Pt>, width: Nm) {
        let mut last = None;
        for p in points {
            if let Some(a) = last.replace(p) {
                self.line(s, a.vec(), p.vec(), width as f64);
            }
        }
    }

    pub fn polygon(&mut self, s: Surface, points: Vec<Pt>) {
        self.polygon_with_holes(s, points, Vec::new());
    }

    /// `holes` says where each hole starts in `points`.
    pub fn polygon_with_holes(&mut self, s: Surface, points: Vec<Pt>, holes: Vec<u32>) {
        if points.len() >= 3 {
            let surface = self.slot(s);
            self.outlines.push(Outline { surface, item: self.item(), points, holes });
        }
    }

    /// Joins the parts, which are in the order of their items. A schematic is all in one part.
    pub fn finish(mut parts: Vec<Sink>, layers: LayerSet, memory: &mut Memory) -> Scene {
        if parts.is_empty() {
            parts.push(Sink::new());
        }
        let mut firsts = Vec::with_capacity(parts.len());
        let mut items = Vec::with_capacity(parts.iter().map(|p| p.items.len()).sum());
        let mut tiles = Vec::new();
        let mut outlines = Vec::with_capacity(parts.iter().map(|p| p.outlines.len()).sum());
        for part in &mut parts {
            let first = items.len() as u32;
            firsts.push(first);
            items.append(&mut part.items);
            tiles.extend(part.tiles.drain(..).map(|t| Tile { item: t.item + first, ..t }));
            outlines.extend(part.outlines.drain(..).map(|o| Outline { item: o.item + first, ..o }));
        }

        // Big ones first, so that one core is not left alone with them at the end.
        let mut order: Vec<(u32, Outline)> = (0..).zip(outlines).collect();
        order.sort_by_key(|(_, o)| std::cmp::Reverse(o.points.len()));
        let known = &memory.0;
        let mut cuts: Vec<(u32, Option<u128>, Cut)> = order
            .into_par_iter()
            .with_max_len(16)
            .map_init(Earcut::<f64>::new, |ear, (i, o)| {
                let key = o.key();
                let old = key.and_then(|k| known.get(&k)).cloned();
                let triangles = old.unwrap_or_else(|| Arc::new(cut(ear, &o)));
                (i, key, Cut { surface: o.surface, item: o.item, points: o.points, triangles })
            })
            .collect();
        cuts.sort_unstable_by_key(|c| c.0);
        memory.0 = cuts.iter().filter_map(|(_, k, c)| Some(((*k)?, c.triangles.clone()))).collect();

        let mut bad_outlines = Vec::new();
        let mut by_surface: Vec<Vec<Cut>> = (0..parts[0].bars.len()).map(|_| Vec::new()).collect();
        for (_, _, c) in cuts {
            if c.triangles.bad {
                bad_outlines.push(items[c.item as usize].source);
            }
            by_surface[c.surface].push(c);
        }
        let sheets: Vec<(Sheet, Rect)> = by_surface
            .into_par_iter()
            .enumerate()
            .with_max_len(1)
            .filter_map(|(i, cuts)| sheet(i, &parts, &firsts, cuts, layers, &tiles))
            .collect();
        let bounds = sheets.iter().map(|s| s.1).chain(tiles.iter().map(Tile::bounds));
        let bounds = bounds.fold(Rect::EMPTY, |all, b| all.union(b));
        let sheets = sheets.into_iter().map(|(s, _)| s).collect();
        // Giving back this much memory takes a while too.
        parts.into_par_iter().for_each(drop);
        Scene { sheets, tiles, items, bounds, bad_outlines }
    }
}

fn sheet(
    i: usize,
    parts: &[Sink],
    firsts: &[u32],
    cuts: Vec<Cut>,
    layers: LayerSet,
    tiles: &[Tile],
) -> Option<(Sheet, Rect)> {
    let surface = match i {
        Layer::COUNT => Surface::PlatedHoles,
        i if i == Layer::COUNT + 1 => Surface::BareHoles,
        i if i >= SURFACES => parts[0].inks[i - SURFACES],
        i => Surface::Layer(Layer::from_index(i)?),
    };
    let mut bars = Vec::with_capacity(parts.iter().map(|p| p.bars[i].len()).sum());
    for (part, first) in parts.iter().zip(firsts) {
        bars.extend(part.bars[i].iter().map(|b| Bar { item: b.item + first, ..*b }));
    }
    let mut vertices = Vec::with_capacity(cuts.iter().map(|c| c.corners().len()).sum());
    let mut indices = Vec::with_capacity(cuts.iter().map(|c| c.triangles.indices.len()).sum());
    for c in cuts {
        let base = vertices.len() as u32;
        vertices.extend(c.corners().iter().map(|p| Vertex { at: [p.x, p.y], item: c.item }));
        indices.extend(c.triangles.indices.iter().map(|i| i + base));
    }
    let known = matches!(surface, Surface::Layer(l) if layers.contains(l))
        || tiles.iter().any(|t| t.surface == surface);
    if bars.is_empty() && indices.is_empty() && !known {
        return None;
    }
    let mut bounds = Rect::EMPTY;
    for b in &bars {
        bounds = bounds.union(b.bounds());
    }
    for v in &vertices {
        bounds.add(Pt { x: v.at[0], y: v.at[1] });
    }
    Some((Sheet { surface, bars, vertices, indices }, bounds))
}

impl Cut {
    fn corners(&self) -> &[Pt] {
        self.triangles.points.as_deref().unwrap_or(&self.points)
    }
}

fn cut(ear: &mut Earcut<f64>, o: &Outline) -> Triangles {
    let mut indices = Vec::new();
    ear.earcut(o.points.iter().map(|p| [p.x as f64, p.y as f64]), &o.holes, &mut indices);
    if ear.last_deviation() <= 1e-4 {
        return Triangles { points: None, indices, bad: false };
    }
    // The outline crosses or doubles back on itself. Take it apart, then try again.
    let (mut points, mut indices, mut bad) = (Vec::new(), Vec::new(), false);
    for (part, holes) in untangle(&o.points, &o.holes) {
        let mut triangles: Vec<u32> = Vec::new();
        ear.earcut(part.iter().map(|p| [p.x as f64, p.y as f64]), &holes, &mut triangles);
        bad |= ear.last_deviation() > 1e-4;
        let base = points.len() as u32;
        points.extend(part);
        indices.extend(triangles.into_iter().map(|i| i + base));
    }
    Triangles { points: Some(points), indices, bad }
}

/// Splits an outline that crosses itself into simple ones with holes.
fn untangle(points: &[Pt], holes: &[u32]) -> Vec<(Vec<Pt>, Vec<u32>)> {
    let mut overlay = Overlay::<i64>::new(points.len());
    let ends = holes.iter().map(|&h| h as usize).chain([points.len()]);
    let mut start = 0;
    for end in ends {
        let ring: Vec<_> =
            points[start..end].iter().map(|p| IntPoint::new(p.x as i64, p.y as i64)).collect();
        overlay.add_contour(&ring, ShapeType::Subject);
        start = end;
    }
    // Holes may be written in either direction, so with holes every second area counts.
    let rule = if holes.is_empty() { FillRule::NonZero } else { FillRule::EvenOdd };
    let shapes = overlay.overlay(OverlayRule::Subject, rule);
    let mut out = Vec::with_capacity(shapes.len());
    for shape in shapes {
        let (mut points, mut holes) = (Vec::new(), Vec::new());
        for ring in shape {
            if !points.is_empty() {
                holes.push(points.len() as u32);
            }
            points.extend(ring.iter().map(|p| Pt { x: p.x as i32, y: p.y as i32 }));
        }
        out.push((points, holes));
    }
    out
}
