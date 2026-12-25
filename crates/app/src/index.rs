//! Finds shapes by place, for the pointer and for selection boxes.

use ecad_geom::{Pt, Rect, Vec2, pt};
use ecad_scene::{Bar, Scene, Sheet, Surface};
use rayon::prelude::*;

/// Boxes under one parent.
const FAN: usize = 8;

/// The boxes of one sheet's shapes in a flat tree. Shapes are numbered bars first, then triangles.
struct Tree {
    shapes: Vec<u32>,
    /// From the leaves up.
    levels: Vec<Vec<Rect>>,
}

#[derive(Default)]
pub struct Index {
    trees: Vec<(Surface, Tree)>,
    /// The box around each item, over all layers.
    pub boxes: Vec<Rect>,
}

/// A shape near a point.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hit {
    pub item: u32,
    /// Zero inside the shape.
    pub distance: f64,
}

impl Index {
    pub fn new(scene: &Scene) -> Index {
        Index::again(scene, &[], Index::default())
    }

    /// Like [`Index::new`], but keeps what still fits of the index made for `sheets`.
    pub fn again(scene: &Scene, sheets: &[Sheet], mut before: Index) -> Index {
        let same: Vec<bool> = scene
            .sheets
            .par_iter()
            .map(|s| sheets.iter().any(|o| o.surface == s.surface && same_shapes(o, s)))
            .collect();
        let mut kept = |on: Surface| {
            let at = before.trees.iter().position(|(s, _)| *s == on)?;
            Some(before.trees.swap_remove(at).1)
        };
        let kept: Vec<Option<Tree>> = scene
            .sheets
            .iter()
            .zip(same)
            .map(|(s, same)| if same { kept(s.surface) } else { None })
            .collect();
        let trees = scene
            .sheets
            .par_iter()
            .zip(kept)
            .map(|(s, tree)| (s.surface, tree.unwrap_or_else(|| Tree::new(s))))
            .collect();
        Index { trees, boxes: item_boxes(scene) }
    }

    fn tree(&self, surface: Surface) -> Option<&Tree> {
        self.trees.iter().find(|(s, _)| *s == surface).map(|(_, t)| t)
    }

    /// Calls `found` with the shapes of a layer that are at most `reach` away from `at`.
    pub fn near(&self, scene: &Scene, on: Surface, at: Pt, reach: f64, mut found: impl FnMut(Hit)) {
        let (Some(tree), Some(sheet)) = (self.tree(on), scene.sheet(on)) else { return };
        let p = at.vec();
        tree.search(&Rect::of([at]).grown(ecad_geom::round(reach)), |shape| {
            let (item, distance) = match shape_at(sheet, shape) {
                Shape::Bar(b) => (b.item, bar_distance(b, p)),
                Shape::Triangle(t, item) => (item, triangle_distance(&t, p)),
            };
            if distance <= reach {
                found(Hit { item, distance });
            }
        });
    }

    /// Calls `found` with the item of each shape of a layer that `area` touches.
    pub fn touching(&self, scene: &Scene, on: Surface, area: Rect, mut found: impl FnMut(u32)) {
        let (Some(tree), Some(sheet)) = (self.tree(on), scene.sheet(on)) else { return };
        tree.search(&area, |shape| match shape_at(sheet, shape) {
            Shape::Bar(b) => {
                if overlap(&area, &corners(b)) {
                    found(b.item);
                }
            }
            Shape::Triangle(t, item) => {
                if overlap(&area, &t) {
                    found(item);
                }
            }
        });
    }
}

/// The box around each item. Shapes are in the order of their items, so that each part of the
/// items can be done on its own.
fn item_boxes(scene: &Scene) -> Vec<Rect> {
    const PART: usize = 4096;
    let mut boxes = vec![Rect::EMPTY; scene.items.len()];
    boxes.par_chunks_mut(PART).enumerate().for_each(|(i, part)| {
        let first = i * PART;
        let end = first + part.len();
        for s in &scene.sheets {
            let from = s.bars.partition_point(|b| (b.item as usize) < first);
            for b in s.bars[from..].iter().take_while(|b| (b.item as usize) < end) {
                let at = &mut part[b.item as usize - first];
                *at = at.union(b.bounds());
            }
            let from = s.vertices.partition_point(|v| (v.item as usize) < first);
            for v in s.vertices[from..].iter().take_while(|v| (v.item as usize) < end) {
                part[v.item as usize - first].add(pt(v.at[0], v.at[1]));
            }
        }
    });
    boxes
}

/// Whether two sheets have the same shapes in the same order, whatever items they belong to.
fn same_shapes(a: &Sheet, b: &Sheet) -> bool {
    let bar = |x: &Bar, y: &Bar| Bar { item: 0, ..*x } == Bar { item: 0, ..*y };
    a.bars.len() == b.bars.len()
        && a.vertices.len() == b.vertices.len()
        && a.indices == b.indices
        && a.bars.iter().zip(&b.bars).all(|(x, y)| bar(x, y))
        && a.vertices.iter().zip(&b.vertices).all(|(x, y)| x.at == y.at)
}

impl Tree {
    fn new(sheet: &Sheet) -> Tree {
        let boxes: Vec<Rect> = sheet
            .bars
            .par_iter()
            .map(Bar::bounds)
            .chain(sheet.indices.par_chunks_exact(3).map(|t| {
                Rect::of(t.iter().map(|&i| {
                    let [x, y] = sheet.vertices[i as usize].at;
                    pt(x, y)
                }))
            }))
            .collect();
        let all = boxes.iter().fold(Rect::EMPTY, |a, b| a.union(*b));
        let mut order: Vec<(u32, u32)> =
            boxes.par_iter().enumerate().map(|(i, b)| (curve(b, &all), i as u32)).collect();
        order.par_sort_unstable();
        let shapes: Vec<u32> = order.into_iter().map(|(_, i)| i).collect();
        let mut levels = vec![shapes.iter().map(|&i| boxes[i as usize]).collect::<Vec<_>>()];
        while let Some(last) = levels.last().filter(|l| l.len() > FAN) {
            let up =
                last.chunks(FAN).map(|c| c.iter().fold(Rect::EMPTY, |a, b| a.union(*b))).collect();
            levels.push(up);
        }
        Tree { shapes, levels }
    }

    fn search(&self, area: &Rect, mut found: impl FnMut(u32)) {
        let top = self.levels.len() - 1;
        let mut open: Vec<(usize, usize)> = (0..self.levels[top].len()).map(|i| (top, i)).collect();
        while let Some((level, i)) = open.pop() {
            if !self.levels[level][i].touches(area) {
                continue;
            }
            if level == 0 {
                found(self.shapes[i]);
            } else {
                let end = ((i + 1) * FAN).min(self.levels[level - 1].len());
                open.extend((i * FAN..end).map(|i| (level - 1, i)));
            }
        }
    }
}

/// Position of a box's middle along a curve that keeps neighbours together (Morton order).
fn curve(b: &Rect, all: &Rect) -> u32 {
    let spread = |v: u32| {
        let mut v = v & 0xFFFF;
        v = (v | v << 8) & 0x00FF_00FF;
        v = (v | v << 4) & 0x0F0F_0F0F;
        v = (v | v << 2) & 0x3333_3333;
        (v | v << 1) & 0x5555_5555
    };
    let cell = |a: i32, b: i32, from: i32, to: i32| {
        let span = (to as i64 - from as i64).max(1);
        ((((a as i64 + b as i64) / 2 - from as i64) * 65535) / span) as u32
    };
    spread(cell(b.min.x, b.max.x, all.min.x, all.max.x))
        | spread(cell(b.min.y, b.max.y, all.min.y, all.max.y)) << 1
}

enum Shape<'a> {
    Bar(&'a Bar),
    Triangle([Vec2; 3], u32),
}

fn shape_at(sheet: &Sheet, shape: u32) -> Shape<'_> {
    let i = shape as usize;
    if let Some(b) = sheet.bars.get(i) {
        return Shape::Bar(b);
    }
    let first = (i - sheet.bars.len()) * 3;
    let corner = |n: usize| {
        let [x, y] = sheet.vertices[sheet.indices[first + n] as usize].at;
        pt(x, y).vec()
    };
    let item = sheet.vertices[sheet.indices[first] as usize].item;
    Shape::Triangle([corner(0), corner(1), corner(2)], item)
}

fn axes(b: &Bar) -> (Vec2, Vec2, f64) {
    let along = Vec2::new(b.along[0] as f64, b.along[1] as f64);
    let length = along.length();
    let x = if length > 0.0 { along.scaled(1.0 / length) } else { Vec2::new(1.0, 0.0) };
    (x, Vec2::new(-x.y, x.x), length)
}

fn bar_distance(b: &Bar, p: Vec2) -> f64 {
    let (x, y, length) = axes(b);
    let d = p - pt(b.center[0], b.center[1]).vec();
    let radius = b.radius as f64;
    let q =
        Vec2::new(d.dot(x).abs() - (length - radius), d.dot(y).abs() - (b.across as f64 - radius));
    let outside = Vec2::new(q.x.max(0.0), q.y.max(0.0)).length();
    (outside + q.x.max(q.y).min(0.0) - radius).max(0.0)
}

fn triangle_distance(t: &[Vec2; 3], p: Vec2) -> f64 {
    let edge = |i: usize| (t[i], t[(i + 1) % 3]);
    let side = |i: usize| {
        let (a, b) = edge(i);
        (b - a).cross(p - a)
    };
    let sides = [side(0), side(1), side(2)];
    if sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0) {
        return 0.0;
    }
    (0..3)
        .map(|i| {
            let (a, b) = edge(i);
            let d = b - a;
            let t = ((p - a).dot(d) / d.dot(d).max(1.0)).clamp(0.0, 1.0);
            (p - (a + d.scaled(t))).length()
        })
        .fold(f64::INFINITY, f64::min)
}

fn corners(b: &Bar) -> [Vec2; 4] {
    let (x, y, length) = axes(b);
    let c = pt(b.center[0], b.center[1]).vec();
    let (l, a) = (x.scaled(length), y.scaled(b.across as f64));
    [c + l + a, c - l + a, c - l - a, c + l - a]
}

/// Whether a box and a convex outline share any point.
fn overlap(area: &Rect, outline: &[Vec2]) -> bool {
    let (min, max) = (area.min.vec(), area.max.vec());
    let square = [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)];
    let apart = |axis: Vec2| {
        let range = |points: &[Vec2]| {
            points
                .iter()
                .map(|p| p.dot(axis))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |r, v| (r.0.min(v), r.1.max(v)))
        };
        let (a, b) = (range(&square), range(outline));
        a.1 < b.0 || b.1 < a.0
    };
    if apart(Vec2::new(1.0, 0.0)) || apart(Vec2::new(0.0, 1.0)) {
        return false;
    }
    (0..outline.len()).all(|i| {
        let d = outline[(i + 1) % outline.len()] - outline[i];
        !apart(Vec2::new(-d.y, d.x))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_board::{Layer, NetId};
    use ecad_scene::{Item, Source, Vertex};

    const ON: Surface = Surface::Layer(Layer::F_CU);

    /// A thousand short bars in rows, one long slanted bar, and a triangle.
    fn scene() -> Scene {
        let bar = |x: i32, y: i32, along: [f32; 2], item: u32| Bar {
            center: [x, y],
            along,
            across: 100.0,
            radius: 100.0,
            item,
        };
        let mut bars: Vec<Bar> =
            (0..1000).map(|i| bar(i % 40 * 1000, i / 40 * 1000, [300.0, 0.0], i as u32)).collect();
        bars.push(bar(100_000, 100_000, [20_000.0, 20_000.0], 1000));
        let vertices = [[-50_000, 0], [-40_000, 0], [-50_000, 10_000]];
        let vertices = vertices.map(|at| Vertex { at, item: 1001 }).to_vec();
        let item = |i| Item { source: Source::Track(i), net: NetId::NONE };
        Scene {
            tiles: Vec::new(),
            sheets: vec![Sheet { surface: ON, bars, vertices, indices: vec![0, 1, 2] }],
            items: (0..1002).map(item).collect(),
            bounds: Rect::EMPTY,
            bad_outlines: Vec::new(),
        }
    }

    fn items_near(at: Pt, reach: f64) -> Vec<u32> {
        let s = scene();
        let mut found = Vec::new();
        Index::new(&s).near(&s, ON, at, reach, |h| found.push(h.item));
        found.sort_unstable();
        found
    }

    fn items_in(a: Pt, b: Pt) -> Vec<u32> {
        let s = scene();
        let mut found = Vec::new();
        Index::new(&s).touching(&s, ON, Rect::of([a, b]), |i| found.push(i));
        found.sort_unstable();
        found
    }

    #[test]
    fn finds_what_is_under_a_point() {
        assert_eq!(items_near(pt(3000, 2000), 0.0), [83]);
        assert!(items_near(pt(3500, 2000), 0.0).is_empty());
        assert_eq!(items_near(pt(3500, 2000), 200.0), [83, 84]);
    }

    #[test]
    fn a_slanted_bar_is_not_its_box() {
        assert_eq!(items_near(pt(110_000, 110_000), 0.0), [1000]);
        assert!(items_near(pt(115_000, 85_000), 0.0).is_empty());
        assert!(items_in(pt(110_000, 80_000), pt(120_000, 90_000)).is_empty());
        assert_eq!(items_in(pt(110_000, 80_000), pt(120_000, 111_000)), [1000]);
    }

    #[test]
    fn a_triangle_is_not_its_box() {
        assert_eq!(items_near(pt(-48_000, 2000), 0.0), [1001]);
        assert!(items_near(pt(-41_000, 9000), 0.0).is_empty());
        assert!(items_in(pt(-42_000, 8000), pt(-40_000, 10_000)).is_empty());
    }

    #[test]
    fn a_box_finds_every_shape_in_it() {
        assert_eq!(items_in(pt(-900, -900), pt(39_900, 24_900)).len(), 1000);
        assert_eq!(items_in(pt(900, 900), pt(2100, 1100)), [41, 42]);
    }
}
