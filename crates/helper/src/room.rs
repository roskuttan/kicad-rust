//! Where there is room on a page.

use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_neat::picture::{What, passes, pieces};
use ecad_schematic::Design;

/// Half the usual distance of pins. Everything here is laid out in these.
pub const STEP: Nm = 1_270_000;

/// What is on a page, and what is going to be.
pub struct Room {
    boxes: Vec<Rect>,
    lines: Vec<[Pt; 2]>,
    /// Where something connects: the ends of pins, labels and wires.
    spots: Vec<Pt>,
    /// The ways out of pins that nothing is connected to yet. Better left free.
    exits: Vec<[Pt; 2]>,
    page: Rect,
    title: Rect,
}

fn grown(r: &Rect, by: Nm) -> Rect {
    Rect { min: r.min - pt(by, by), max: r.max + pt(by, by) }
}

fn meet(a: &Rect, b: &Rect) -> bool {
    a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
}

pub fn on(line: [Pt; 2], p: Pt) -> bool {
    let [a, b] = line;
    let across = i128::from(b.x - a.x) * i128::from(p.y - a.y)
        - i128::from(b.y - a.y) * i128::from(p.x - a.x);
    across == 0
        && Rect::of([a, b]).min.x <= p.x
        && p.x <= a.x.max(b.x)
        && a.y.min(b.y) <= p.y
        && p.y <= a.y.max(b.y)
}

/// A drawing that is tried: the boxes of its parts and texts, its wires, and the place where it
/// joins what is there.
#[derive(Default, Debug)]
pub struct Shape {
    pub boxes: Vec<Rect>,
    pub lines: Vec<[Pt; 2]>,
    pub anchors: Vec<Pt>,
}

impl Room {
    pub fn new(design: &Design, sheet: usize) -> Room {
        let page = design.page(sheet);
        let boxes = pieces(design, sheet)
            .into_iter()
            .filter(|p| p.what != What::Pin)
            .map(|p| p.area)
            .collect();
        let lines: Vec<[Pt; 2]> = page.lines.iter().map(|l| [l.from, l.to]).collect();
        let pins = design.sheets[sheet].parts.clone().flat_map(|i| design.pins(&design.parts[i]));
        let mut spots: Vec<Pt> = pins.map(|p| p.at).collect();
        spots.extend(page.sheets.iter().flat_map(|s| &s.pins).map(|p| p.at));
        spots.extend(page.labels.iter().map(|l| l.at));
        spots.extend(page.no_connects.iter().map(|m| m.at));
        spots.extend(page.junctions.iter().map(|j| j.at));
        spots.extend(page.bus_entries.iter().flat_map(|e| [e.from, e.to]));
        spots.extend(lines.iter().flatten());
        let size = [page.paper.size.x, page.paper.size.y].map(|v| (v * f64::from(MM)) as Nm);
        let edge = 12 * MM;
        let sheet = Rect { min: pt(edge, edge), max: pt(size[0] - edge, size[1] - edge) };
        let title =
            Rect { min: pt(size[0] - 120 * MM, size[1] - 45 * MM), max: pt(size[0], size[1]) };
        Room { boxes, lines, spots, exits: Vec::new(), page: sheet, title }
    }

    /// Keeps the way free in front of a pin.
    pub fn exit(&mut self, tip: Pt, out: Pt) {
        self.exits.push([tip, tip + pt(out.x * 10 * STEP, out.y * 10 * STEP)]);
    }

    /// How much a drawing disturbs the page. Nothing if it does not fit.
    pub fn cost(&self, s: &Shape) -> Option<u32> {
        let mut cost = 0;
        for b in &s.boxes {
            let inside = b.min.x >= self.page.min.x
                && b.min.y >= self.page.min.y
                && b.max.x <= self.page.max.x
                && b.max.y <= self.page.max.y;
            if !inside || meet(b, &self.title) || self.boxes.iter().any(|o| meet(b, o)) {
                return None;
            }
            if self.lines.iter().any(|l| passes(*l, b))
                || self.spots.iter().any(|p| b.contains(*p) && !s.anchors.contains(p))
            {
                return None;
            }
        }
        for l in &s.lines {
            if self.boxes.iter().any(|b| passes(*l, b)) {
                return None;
            }
            if self.spots.iter().any(|p| on(*l, *p) && !s.anchors.contains(p)) {
                return None;
            }
            for o in &self.lines {
                let touches = l.iter().any(|p| on(*o, *p) && !s.anchors.contains(p));
                // Two lines on top of each other share more than one point.
                let shared = l.iter().filter(|p| on(*o, **p)).count()
                    + o.iter().filter(|p| on(*l, **p)).count();
                let along = shared >= 2 && !(shared == 2 && l.iter().any(|p| o.contains(p)));
                if touches || along {
                    return None;
                }
                if meet(&grown(&Rect::of(*l), 1), &grown(&Rect::of(*o), 1))
                    && !l.iter().any(|p| on(*o, *p))
                {
                    cost += 8;
                }
            }
        }
        for e in self.exits.iter().filter(|e| !s.anchors.contains(&e[0])) {
            cost += 12 * s.boxes.iter().filter(|b| passes(*e, b)).count() as u32;
            let along = Rect::of(*e);
            cost += 6 * s
                .lines
                .iter()
                .filter(|l| meet(&grown(&Rect::of(**l), 1), &grown(&along, 1)))
                .count() as u32;
        }
        Some(cost)
    }

    pub fn take(&mut self, s: &Shape) {
        self.boxes.extend(&s.boxes);
        self.spots.extend(s.lines.iter().flatten());
        self.lines.extend(&s.lines);
    }

    /// The free place for a box of this size that is closest to a point: its upper left corner.
    pub fn place(&self, size: Pt, near: Pt, grid: Pt) -> Option<Pt> {
        let snap =
            |v: Nm, g: Nm| g + (f64::from(v - g) / f64::from(2 * STEP)).round() as Nm * 2 * STEP;
        let start = pt(snap(near.x - size.x / 2, grid.x), snap(near.y - size.y / 2, grid.y));
        let mut best: Option<(i64, Pt)> = None;
        let reach = 60;
        for i in -reach..=reach {
            for k in -reach..=reach {
                let at = start + pt(i * 2 * STEP, k * 2 * STEP);
                let (x, y) = (i64::from(i * 2), i64::from(k * 2));
                // Below or above reads better than beside.
                let far = x * x + y * y;
                if best.is_some_and(|b| b.0 <= far) {
                    continue;
                }
                let area = Rect { min: at, max: at + size };
                let shape = Shape { boxes: vec![grown(&area, STEP)], ..Shape::default() };
                if let Some(cost) = self.cost(&shape) {
                    let far = far + i64::from(cost) * 4;
                    if best.is_none_or(|b| far < b.0) {
                        best = Some((far, at));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }
}
