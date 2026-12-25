//! The board as cells that pass heat on.

use crate::dots::{Dots, Field};
use ecad_board::{Board, Drill, Footprint, Layer, Pad};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_poly::{Fit, PolySet};
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::closed::board_area_or;
use ecad_shape::item::Outlines;
use ecad_signal::Stack;
use ecad_signal::current::PLATING;
use rayon::prelude::*;

/// How far a curve may be off.
const ERROR: Nm = 5000;
/// All conductivities are in watts for each millimetre and degree.
const COPPER: f64 = 0.39;
const SOLDER: f64 = 0.05;
/// Insulation thicker than half of this, in millimetres, gets floors of its own, one for each piece
/// of this height.
const PIECE: f64 = 0.8;
/// About so many cells are made, none smaller or larger than these, in millimetres, if the board
/// isn't huge.
const CELLS: f64 = 120_000.0;
const MOST_CELLS: f64 = 1_500_000.0;
const SMALLEST: f64 = 0.2;
const LARGEST: f64 = 1.0;
/// Dots are at most this large, in millimetres.
const DOT: f64 = 0.1;
pub(crate) const NONE: u32 = u32::MAX;

/// How well a material passes heat on, along the board and through it.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Passes {
    along: f64,
    through: f64,
}

/// Glass and epoxy.
const FR4: Passes = Passes { along: 0.8e-3, through: 0.3e-3 };

/// A sheet of insulation, or of a metal core.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Sheet {
    height: f64,
    passes: Passes,
}

/// A level of the board that has places of its own.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Floor {
    /// `None` inside of insulation.
    pub layer: Option<Layer>,
    /// The thickness of the copper, where there is some.
    copper: f64,
    /// How well a square of the insulation that belongs to it passes heat along the board.
    along: f64,
    /// The thickness of all that belongs to it.
    pub height: f64,
    /// Degrees for each watt through a square millimetre, down to the next floor.
    down: f64,
    /// Millimetres to the next floor.
    length: f64,
}

/// A board, ready to be warmed.
pub struct Body<'a> {
    pub board: &'a Board,
    pub stack: Stack,
    pub(crate) outlines: Outlines<'a>,
    /// The field of dots, and how many of them lie along the side of a cell.
    pub(crate) field: Field,
    dots: usize,
    /// The area of the board.
    pub(crate) area: PolySet,
    /// The side of a cell, in millimetres.
    pub cell: f64,
    pub across: usize,
    pub down: usize,
    /// The number of each cell. Those outside of the board have none.
    pub(crate) places: Vec<u32>,
    pub(crate) floors: Vec<Floor>,
    pub(crate) links: Vec<(u32, u32, f64)>,
    /// How much of the board lies in each numbered cell, in square millimetres, and how long the
    /// edge of the board in it is.
    pub(crate) areas: Vec<(f64, f64)>,
}

fn passes(material: &str) -> Passes {
    let name = material.to_lowercase();
    let has = |names: &[&str]| names.iter().any(|n| name.contains(n));
    let same = |value: f64| Passes { along: value, through: value };
    match () {
        () if has(&["al2o3", "alumina", "ceramic"]) => same(24e-3),
        () if has(&["aln"]) => same(170e-3),
        () if has(&["alu"]) || name == "al" => same(140e-3),
        () if has(&["copper", "metal"]) => same(380e-3),
        () if has(&["polyimide", "kapton"]) => same(0.2e-3),
        () if has(&["rogers", "ro4", "ro3"]) => same(0.65e-3),
        () => FR4,
    }
}

/// The sheets of insulation behind each copper layer but the last.
fn insulation(board: &Board, stack: &Stack) -> Vec<Vec<Sheet>> {
    let usual = || {
        let sheets = stack.between.iter();
        sheets.map(|b| vec![Sheet { height: b.height(), passes: FR4 }]).collect()
    };
    let described = || -> Option<Vec<Vec<Sheet>>> {
        let doc = &board.doc;
        let list = doc.find(doc.find(doc.root(), "setup")?, "stackup")?;
        let mut out: Vec<Vec<Sheet>> = Vec::new();
        let is_copper = |n: NodeId| {
            let name = doc.arg(n, 0).map(|a| doc.text(a));
            name.and_then(|n| Layer::from_name(&n)).is_some_and(|l| l.is_copper())
        };
        for n in doc.find_all(list, "layer") {
            if is_copper(n) {
                out.push(Vec::new());
                continue;
            }
            let Some(here) = out.last_mut() else { continue };
            let new = Sheet { height: 0.0, passes: FR4 };
            here.push(new);
            for a in doc.args(n).skip(1) {
                let value = || doc.arg(a, 0).map(|v| doc.text(v));
                let last = here.last_mut()?;
                match doc.head(a) {
                    None if doc.raw(a) == "addsublayer" => here.push(new),
                    Some("thickness") => last.height = value()?.parse().ok()?,
                    Some("material") => last.passes = passes(&value()?),
                    _ => {}
                }
            }
            here.retain(|s| s.height > 0.0);
        }
        // What lies behind the last copper is mask and paint.
        out.pop();
        let fits = out
            .iter()
            .zip(&stack.between)
            .all(|(own, b)| (own.iter().map(|s| s.height).sum::<f64>() - b.height()).abs() < 1e-3);
        (fits && out.len() == stack.between.len()).then_some(out)
    };
    described().unwrap_or_else(usual)
}

/// All levels from the front to the back.
fn floors(board: &Board, stack: &Stack) -> Vec<Floor> {
    let mut out: Vec<Floor> = Vec::new();
    let insulation = insulation(board, stack);
    // Thin sheets belong half to the floor above and half to the one below them.
    let mut open = Sheet { height: 0.0, passes: Passes { along: 0.0, through: 0.0 } };
    for (i, c) in stack.copper.iter().enumerate() {
        out.push(Floor {
            layer: Some(c.layer),
            copper: c.thickness,
            along: FR4.along * c.thickness + open.passes.along,
            height: c.thickness + open.height,
            down: 0.0,
            length: 0.0,
        });
        open = Sheet { height: 0.0, passes: Passes { along: 0.0, through: 0.0 } };
        for sheet in insulation.get(i).into_iter().flatten() {
            let Passes { along, through } = sheet.passes;
            let above = out.last_mut().expect("copper comes first");
            if sheet.height <= PIECE / 2.0 && along < 0.01 {
                above.down += sheet.height / through;
                above.length += sheet.height;
                above.along += along * sheet.height / 2.0;
                above.height += sheet.height / 2.0;
                open.passes.along += along * sheet.height / 2.0;
                open.height += sheet.height / 2.0;
                continue;
            }
            let count = (sheet.height / PIECE).ceil();
            let height = sheet.height / count;
            for _ in 0..count as usize {
                let above = out.last_mut().expect("copper comes first");
                above.down += height / 2.0 / through;
                above.length += height / 2.0;
                out.push(Floor {
                    layer: None,
                    copper: 0.0,
                    along: along * height + open.passes.along,
                    height: height + open.height,
                    down: height / 2.0 / through,
                    length: height / 2.0,
                });
                open = Sheet { height: 0.0, passes: Passes { along: 0.0, through: 0.0 } };
            }
        }
    }
    out
}

impl<'a> Body<'a> {
    /// `None` for a board without any size.
    pub fn new(board: &'a Board) -> Option<Body<'a>> {
        let stack = Stack::of(board);
        let outlines = Outlines::without_rules(board, ERROR);
        let around = || {
            let pads = board.footprints.iter().flat_map(|f| &f.pads).map(|p| p.position);
            let tracks = board.tracks.iter().flat_map(|t| [t.start, t.end]);
            Rect::of(pads.chain(tracks)).grown(MM)
        };
        let area = board_area_or(board, ERROR, around).area;
        let Rect { min, max } = area.bounds();
        if area.is_empty() || min.x >= max.x || min.y >= max.y {
            return None;
        }
        let floors = floors(board, &stack);
        let size = [max.x - min.x, max.y - min.y].map(|v| f64::from(v) / f64::from(MM));
        let all = area.area() / f64::from(MM) / f64::from(MM) * floors.len() as f64;
        let cell = (all / CELLS).sqrt().clamp(SMALLEST, LARGEST).max((all / MOST_CELLS).sqrt());
        let dots = (((cell / DOT / 2.0).ceil() * 2.0) as usize).clamp(4, 16);
        let [across, down] = size.map(|v| ((v / cell).ceil() as usize).max(1));
        let dot = (cell * f64::from(MM) / dots as f64) as Nm;
        let field = Field { from: min, dot, across: across * dots, down: down * dots };
        let mut inside = Dots::new(field);
        area.polygons.iter().for_each(|p| inside.cover(p));

        let mut body = Body {
            board,
            stack,
            outlines,
            field,
            dots,
            cell: f64::from(dot) * dots as f64 / f64::from(MM),
            across,
            down,
            places: Vec::new(),
            floors,
            links: Vec::new(),
            areas: Vec::new(),
            area,
        };
        body.number(&inside);
        let along: Vec<Vec<(u32, u32, f64)>> = (0..body.floors.len())
            .into_par_iter()
            .map(|floor| {
                let mut copper = Dots::new(field);
                if let Some(layer) = body.floors[floor].layer {
                    cover(board, &body.outlines, layer, &mut copper);
                }
                body.along(floor, &inside, &copper)
            })
            .collect();
        body.links = along.into_iter().flatten().collect();
        body.through();
        body.barrels();
        Some(body)
    }

    fn number(&mut self, inside: &Dots) {
        let dot = self.cell / self.dots as f64;
        let least = self.dots * self.dots / 20;
        for y in 0..self.down {
            for x in 0..self.across {
                let is_on = |dx: usize, dy: usize| {
                    let (dx, dy) = (x * self.dots + dx, y * self.dots + dy);
                    dx < self.field.across
                        && dy < self.field.down
                        && inside.on[dy * self.field.across + dx]
                };
                let places = || (0..self.dots).flat_map(|b| (0..self.dots).map(move |a| (a, b)));
                let count = places().filter(|&(a, b)| is_on(a, b)).count();
                if count <= least {
                    self.places.push(NONE);
                    continue;
                }
                // Steps along slanted edges make them longer than they are, by up to 40 %.
                let is_edge = |(a, b): (usize, usize)| {
                    let (gx, gy) = (x * self.dots + a, y * self.dots + b);
                    let left = gx > 0 && inside.on[gy * self.field.across + gx - 1];
                    let above = gy > 0 && inside.on[(gy - 1) * self.field.across + gx];
                    let open = [left, above, is_on(a + 1, b), is_on(a, b + 1)];
                    open.iter().filter(|o| !**o).count()
                };
                let edge: usize = places().filter(|&(a, b)| is_on(a, b)).map(is_edge).sum();
                self.places.push(self.areas.len() as u32);
                self.areas.push((count as f64 * dot * dot, edge as f64 * dot));
            }
        }
    }

    pub(crate) fn node(&self, place: u32, floor: usize) -> u32 {
        place * self.floors.len() as u32 + floor as u32
    }

    /// How many places there are on all floors.
    pub fn len(&self) -> usize {
        self.areas.len() * self.floors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.areas.is_empty()
    }

    /// Links between neighbours on a floor.
    ///
    /// Copper that runs along helps, copper that ends before the next cell doesn't. Taking all
    /// rows of dots apart gives too little, taking each column of dots as equally warm too much.
    /// The mean of both is right for tracks along, across and at 45°.
    fn along(&self, floor: usize, inside: &Dots, copper: &Dots) -> Vec<(u32, u32, f64)> {
        let f = &self.floors[floor];
        let (plain, covered) = (f.along, f.along + COPPER * f.copper);
        let n = self.dots;
        let stride = self.field.across;
        let value = |x: usize, y: usize| {
            let at = y * stride + x;
            match (inside.on[at], copper.on[at]) {
                (false, _) => 0.0,
                (_, true) => covered,
                _ => plain,
            }
        };
        let between = |from: (usize, usize), is_down: bool| {
            let at = |a: usize, b: usize| {
                if is_down {
                    value(from.0 + b, from.1 + n / 2 + a)
                } else {
                    value(from.0 + n / 2 + a, from.1 + b)
                }
            };
            // A row counts where it crosses from cell to cell, as far as the board goes.
            let mut together = [0.0; 16];
            let mut apart = 0.0;
            for b in 0..n {
                let left = (0..n / 2).rev().take_while(|&a| at(a, b) > 0.0);
                let right = (n / 2..n).take_while(|&a| at(a, b) > 0.0);
                if at(n / 2 - 1, b) == 0.0 || at(n / 2, b) == 0.0 {
                    continue;
                }
                let mut way = 0.0;
                for a in left.chain(right) {
                    way += 1.0 / at(a, b);
                    together[a] += at(a, b);
                }
                apart += 1.0 / way;
            }
            let way: f64 = together.iter().filter(|t| **t > 0.0).map(|t| 1.0 / t).sum();
            if way > 0.0 { (apart + 1.0 / way) / 2.0 } else { 0.0 }
        };
        let rows = (0..self.down).into_par_iter().map(|y| {
            let mut out = Vec::new();
            for x in 0..self.across {
                let here = self.places[y * self.across + x];
                if here == NONE {
                    continue;
                }
                let mut link = |to: u32, is_down: bool| {
                    if to != NONE {
                        let value = between((x * n, y * n), is_down);
                        out.push((self.node(here, floor), self.node(to, floor), value));
                    }
                };
                if x + 1 < self.across {
                    link(self.places[y * self.across + x + 1], false);
                }
                if y + 1 < self.down {
                    link(self.places[(y + 1) * self.across + x], true);
                }
            }
            out
        });
        rows.collect::<Vec<_>>().into_iter().flatten().collect()
    }

    /// Links through the insulation.
    fn through(&mut self) {
        for (place, (area, _)) in self.areas.iter().enumerate() {
            for (i, f) in self.floors.iter().enumerate().take(self.floors.len() - 1) {
                let node = self.node(place as u32, i);
                self.links.push((node, node + 1, area / f.down));
            }
        }
    }

    /// The copper in holes.
    fn barrels(&mut self) {
        let floor = |layer: Layer| self.floors.iter().position(|f| f.layer == Some(layer));
        let mm = |v: Nm| f64::from(v) / f64::from(MM);
        let mut links = Vec::new();
        let mut hole = |at: Pt, from: usize, to: usize, value: f64| {
            let Some(place) = self.place(at) else { return };
            for f in from..to {
                let node = self.node(place, f);
                links.push((node, node + 1, value / self.floors[f].length));
            }
        };
        for v in &self.board.vias {
            let (Some(a), Some(b)) = (floor(v.top), floor(v.bottom)) else { continue };
            let wide = mm(v.drill);
            let copper = std::f64::consts::PI * (wide - PLATING).max(0.05) * PLATING;
            hole(v.position, a.min(b), a.max(b), COPPER * copper);
        }
        let last = self.floors.len() - 1;
        for p in self.board.footprints.iter().flat_map(|f| &f.pads) {
            let Some(Drill { size, .. }) = &p.drill else { continue };
            if !p.layers.iter().any(|l| l.is_copper()) {
                continue;
            }
            let (long, wide) = (mm(size.x.max(size.y)), mm(size.x.min(size.y)));
            let round = std::f64::consts::PI * wide + 2.0 * (long - wide);
            let area = std::f64::consts::PI / 4.0 * wide * wide + (long - wide) * wide;
            hole(p.position, 0, last, COPPER * round * PLATING + SOLDER * area);
        }
        self.links.extend(links);
    }

    /// The number of the cell at a point.
    pub(crate) fn place(&self, at: Pt) -> Option<u32> {
        let side = f64::from(self.field.dot) * self.dots as f64;
        let x = (f64::from(at.x) - f64::from(self.field.from.x)) / side;
        let y = (f64::from(at.y) - f64::from(self.field.from.y)) / side;
        if x < 0.0 || y < 0.0 || x >= self.across as f64 || y >= self.down as f64 {
            return None;
        }
        let place = self.places[y as usize * self.across + x as usize];
        (place != NONE).then_some(place)
    }

    /// The middle of a cell, given by its column and row.
    pub fn middle(&self, x: usize, y: usize) -> Pt {
        let side = f64::from(self.field.dot) * self.dots as f64;
        let at = |from: Nm, n: usize| (f64::from(from) + (n as f64 + 0.5) * side) as Nm;
        pt(at(self.field.from.x, x), at(self.field.from.y, y))
    }

    /// The cells under a pad, with how much of the pad lies on each.
    pub(crate) fn under(&self, f: &Footprint, p: &Pad, layer: Layer) -> Vec<(u32, f64)> {
        let mut out: Vec<(u32, f64)> = Vec::new();
        let mut all = 0.0;
        for polygon in &self.outlines.polygons(Item::Pad(f, p), layer, 0, Fit::Inside).polygons {
            self.field.rows(polygon, |row, from, to| {
                for x in from..to {
                    let place = self.places[row / self.dots * self.across + x / self.dots];
                    if place == NONE {
                        continue;
                    }
                    all += 1.0;
                    match out.iter_mut().rev().find(|o| o.0 == place) {
                        Some(o) => o.1 += 1.0,
                        None => out.push((place, 1.0)),
                    }
                }
            });
        }
        if out.is_empty() {
            out.extend(self.place(p.position).map(|place| (place, 1.0)));
            all = 1.0;
        }
        out.iter_mut().for_each(|o| o.1 /= all);
        out
    }

    /// The floors that the pads of a part touch.
    pub(crate) fn touches(&self, f: &Footprint, p: &Pad) -> Vec<(usize, Layer)> {
        let ends = [0, self.floors.len() - 1].map(|i| (i, self.floors[i].layer.unwrap_or(f.side)));
        let is_through = p.drill.is_some();
        let own = ends.iter().filter(|e| is_through || e.1 == f.side);
        own.filter(|e| p.layers.contains(e.1)).copied().collect()
    }
}

/// All that is on a layer but texts, which are too thin to matter.
pub(crate) fn cover(board: &Board, outlines: &Outlines, layer: Layer, dots: &mut Dots) {
    for item in Item::all(board).filter(|i| i.layers(board).contains(layer)) {
        let can_lack = matches!(item, Item::Pad(..) | Item::Via(_)) && layer.is_copper();
        let is_text = matches!(item, Item::Text(..) | Item::TextBox(..));
        if is_text || can_lack && !outlines.has_copper(item, layer) {
            continue;
        }
        let area: PolySet = outlines.polygons(item, layer, 0, Fit::Inside);
        area.polygons.iter().for_each(|p| dots.cover(p));
    }
}
