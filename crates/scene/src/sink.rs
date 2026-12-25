use crate::{Bar, Item, Scene, Sheet, Source, Surface, Vertex};
use earcut::Earcut;
use ecad_board::{Layer, LayerSet, NetId};
use ecad_geom::{Angle, Nm, Pt, Rect, Vec2};
use rayon::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Counts {
    pub bars: usize,
    pub triangles: usize,
}

const SURFACES: usize = Layer::COUNT + 2;

fn slot(s: Surface) -> usize {
    match s {
        Surface::Layer(l) => l.index(),
        Surface::PlatedHoles => Layer::COUNT,
        Surface::BareHoles => Layer::COUNT + 1,
    }
}

struct Outline {
    surface: usize,
    item: u32,
    points: Vec<Pt>,
    holes: Vec<u32>,
}

struct Cut {
    surface: usize,
    item: u32,
    points: Vec<Pt>,
    indices: Vec<u32>,
    bad: bool,
}

/// Collects shapes. Triangulation waits until the end, to run on all cores.
pub(crate) struct Sink {
    items: Vec<Item>,
    bars: Vec<Vec<Bar>>,
    outlines: Vec<Outline>,
}

impl Sink {
    pub fn new() -> Sink {
        Sink { items: Vec::new(), bars: vec![Vec::new(); SURFACES], outlines: Vec::new() }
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
        self.bars[slot(s)].push(bar);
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
        self.bars[slot(s)].push(bar);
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
            self.outlines.push(Outline { surface: slot(s), item: self.item(), points, holes });
        }
    }

    pub fn finish(mut self, layers: LayerSet) -> Scene {
        // Big ones first, so that one core is not left alone with them at the end.
        let mut order: Vec<u32> = (0..self.outlines.len() as u32).collect();
        order.sort_unstable_by_key(|&i| std::cmp::Reverse(self.outlines[i as usize].points.len()));
        let mut outlines: Vec<Option<Outline>> = self.outlines.drain(..).map(Some).collect();
        let sorted: Vec<(u32, Outline)> =
            order.iter().filter_map(|&i| Some((i, outlines[i as usize].take()?))).collect();
        let mut cuts: Vec<(u32, Cut)> = sorted
            .into_par_iter()
            .with_max_len(16)
            .map_init(Earcut::<f64>::new, |ear, (i, o)| (i, cut(ear, o)))
            .collect();
        cuts.sort_unstable_by_key(|c| c.0);

        let mut meshes: Vec<(Vec<Vertex>, Vec<u32>)> = vec![Default::default(); SURFACES];
        let mut bad_outlines = Vec::new();
        for (_, c) in cuts {
            let (vertices, indices) = &mut meshes[c.surface];
            let base = vertices.len() as u32;
            vertices.extend(c.points.iter().map(|p| Vertex { at: [p.x, p.y], item: c.item }));
            indices.extend(c.indices.iter().map(|i| i + base));
            if c.bad {
                bad_outlines.push(self.items[c.item as usize].source);
            }
        }

        let mut bounds = Rect::EMPTY;
        let mut sheets = Vec::new();
        for (i, (bars, (vertices, indices))) in self.bars.into_iter().zip(meshes).enumerate() {
            let surface = match i {
                Layer::COUNT => Surface::PlatedHoles,
                i if i > Layer::COUNT => Surface::BareHoles,
                i => match Layer::from_index(i) {
                    Some(l) => Surface::Layer(l),
                    None => continue,
                },
            };
            let known = matches!(surface, Surface::Layer(l) if layers.contains(l));
            if bars.is_empty() && indices.is_empty() && !known {
                continue;
            }
            for b in &bars {
                bounds = bounds.union(b.bounds());
            }
            for v in &vertices {
                bounds.add(Pt { x: v.at[0], y: v.at[1] });
            }
            sheets.push(Sheet { surface, bars, vertices, indices });
        }
        Scene { sheets, items: self.items, bounds, bad_outlines }
    }
}

fn cut(ear: &mut Earcut<f64>, o: Outline) -> Cut {
    let mut indices = Vec::new();
    ear.earcut(o.points.iter().map(|p| [p.x as f64, p.y as f64]), &o.holes, &mut indices);
    let bad = ear.last_deviation() > 1e-3;
    Cut { surface: o.surface, item: o.item, points: o.points, indices, bad }
}
