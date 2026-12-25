//! Where the copper of planes will be once they are filled, and which pieces of it are connected.
//!
//! KiCad pours the copper after routing. It leaves out what is close to other nets, and what is
//! thinner than the zone allows. That is where a track of the zone's least width and clearance
//! fits, so the maps for tracks answer it.

use crate::grid::{BLOCKED, FREE, Grid, Maps, SQUARE, USE_BITS};
use crate::own::Own;
use crate::task::{Plane, Task};
use crate::solid::{Outline, Part, Solid};
use ecad_connect::Groups;
use ecad_geom::Vec2;

/// Points of one layer, row by row, as the first column and the one after the last.
#[derive(Clone, Debug, Default)]
pub struct Rows {
    pub first: usize,
    pub rows: Vec<Vec<(u16, u16)>>,
}

impl Rows {
    fn outline(grid: &Grid, plane: &Plane) -> Rows {
        let [_, y0, _, y1] = grid.around(&plane.bounds, 0.0);
        let row = |y: usize| {
            let at = grid.point(y * grid.columns).y;
            let mut runs = Vec::new();
            for side in plane.outline.crossings(at).as_chunks::<2>().0 {
                let column = |x: f64| ((x - grid.corner.x) / grid.step).ceil().clamp(0.0, grid.columns as f64) as u16;
                let (from, to) = (column(side[0]), column(side[1]));
                if from < to {
                    runs.push((from, to));
                }
            }
            runs
        };
        Rows { first: y0, rows: (y0..y1).map(row).collect() }
    }

    fn contains(&self, x: usize, y: usize) -> bool {
        let row = y.checked_sub(self.first).and_then(|r| self.rows.get(r));
        row.is_some_and(|r| r.iter().any(|r| (r.0 as usize..r.1 as usize).contains(&x)))
    }

    /// Takes away the points closer than `reach` to something.
    fn cut(&mut self, maps: &Maps, layer: usize, solid: &Solid, reach: f64) {
        let grid = &maps.grid;
        let [x0, y0, x1, y1] = grid.around(&solid.bounds, reach + grid.step);
        for y in y0.max(self.first)..y1.min(self.first + self.rows.len()) {
            let is_near = |x: &usize| solid.distance(maps.place(layer, y * grid.columns + x), reach) < reach;
            let mut x = x0;
            while let Some(from) = (x..x1).find(is_near) {
                let to = (from..x1).find(|x| !is_near(x)).unwrap_or(x1);
                self.cut_row(y - self.first, from as u16, to as u16);
                x = to;
            }
        }
    }

    fn cut_row(&mut self, row: usize, from: u16, to: u16) {
        let row = &mut self.rows[row];
        let cut = |&(p, q): &(u16, u16)| [(p, q.min(from)), (p.max(to), q)];
        *row = row.iter().flat_map(cut).filter(|r| r.0 < r.1).collect();
    }

    /// Takes away everything closer than `by` points to `other`.
    fn subtract(&mut self, other: &Rows, by: usize) {
        for (i, row) in self.rows.iter_mut().enumerate() {
            let y = self.first + i;
            let near = (y + by).saturating_sub(other.first).min(other.rows.len());
            let from = y.saturating_sub(by + other.first);
            for &(a, b) in other.rows.get(from..=near.min(other.rows.len().saturating_sub(1))).into_iter().flatten().flatten() {
                let (a, b) = (a.saturating_sub(by as u16), b.saturating_add(by as u16));
                *row = row.iter().flat_map(|&(f, t)| [(f, t.min(a)), (f.max(b), t)]).filter(|r| r.0 < r.1).collect();
            }
        }
    }
}

/// The copper of a plane on one layer, if nothing else but fixed things were in the way.
#[derive(Clone, Debug)]
pub struct Sheet {
    net: u32,
    pub plane: u32,
    pub layer: usize,
    /// The map that says where it fits.
    pub map: usize,
    rows: Rows,
    spokes: Vec<Spoke>,
    /// Pieces without pins stay if they have more points than this.
    keeps: Option<f64>,
}

impl Sheet {
    /// Takes away the points and spokes where the real copper is not, though nothing is in its way.
    /// Gives how many there were. The net itself must not be counted in the maps.
    pub fn correct(&mut self, maps: &Maps, real: &Outline) -> usize {
        let grid = &maps.grid;
        let mut count = 0;
        for (i, row) in self.rows.rows.iter_mut().enumerate() {
            let y = self.rows.first + i;
            let cells = &maps.tracks[self.map].cells[self.layer * grid.sheet + y * grid.columns..];
            let sides = real.crossings(grid.point(y * grid.columns).y);
            let has_copper = |x: u16| sides.partition_point(|&s| s <= grid.point(x as usize).x) % 2 == 1;
            let is_free = |x: u16| {
                let owner = cells[x as usize] & BLOCKED;
                (owner == FREE || owner == self.net) && cells[x as usize] >> USE_BITS == 0
            };
            let mut runs: Vec<(u16, u16)> = Vec::new();
            for x in row.iter().flat_map(|r| r.0..r.1) {
                if is_free(x) && !has_copper(x) {
                    count += 1;
                    continue;
                }
                match runs.last_mut() {
                    Some(r) if r.1 == x => r.1 += 1,
                    _ => runs.push((x, x + 1)),
                }
            }
            *row = runs;
        }
        let cells = &maps.tracks[self.map].cells[self.layer * grid.sheet..];
        self.spokes.retain(|s| {
            let is_free = |&n: &u32| {
                let owner = cells[n as usize] & BLOCKED;
                (owner == FREE || owner == self.net) && cells[n as usize] >> USE_BITS == 0
            };
            let is_there = !s.nodes.iter().all(is_free) || s.nodes.iter().all(|&n| real.contains(grid.point(n as usize)));
            count += !is_there as usize;
            is_there
        });
        count
    }

    /// The points that spokes need: layer, column and row.
    pub fn bridges<'a>(&'a self, grid: &'a Grid) -> impl Iterator<Item = (usize, usize, usize)> + 'a {
        let nodes = self.spokes.iter().flat_map(|s| &s.nodes);
        nodes.map(|&n| (self.layer, n as usize % grid.columns, n as usize / grid.columns))
    }
}

/// A bridge of copper from a pad to the plane around it.
#[derive(Clone, Debug)]
struct Spoke {
    pin: u32,
    /// Points of the layer from the pad's edge to the plane. All must be free. It is one point of
    /// the pad if the plane simply covers it.
    nodes: Vec<u32>,
}

/// The sheets of each net.
pub fn sheets(task: &Task, maps: &Maps) -> Vec<Vec<Sheet>> {
    let grid = &maps.grid;
    let outlines: Vec<Rows> = task.planes.iter().map(|p| Rows::outline(grid, p)).collect();
    let mut out = vec![Vec::new(); task.nets.len()];
    for (i, p) in task.planes.iter().enumerate() {
        for layer in (0..grid.layers).filter(|&l| p.layers >> l & 1 == 1) {
            let mut rows = outlines[i].clone();
            for (j, other) in task.planes.iter().enumerate() {
                let wins = (other.priority, i) > (p.priority, j);
                if other.net != p.net && wins && other.layers >> layer & 1 == 1 && other.bounds.touches(&p.bounds) {
                    let by = (p.clearance.max(other.clearance) + p.min_width / 2.0) / grid.step;
                    rows.subtract(&outlines[j], by.ceil() as usize);
                }
            }
            // The copper reaches to the outline, and the maps are for the middle of its least width.
            for &(a, b) in p.outline.sides() {
                rows.cut(maps, layer, &Solid::new(vec![Part::Bar { a, b, radius: 0.0 }]), p.min_width / 2.0);
            }
            for (_, solid) in task.no_planes.iter().filter(|n| n.0 >> layer & 1 == 1) {
                rows.cut(maps, layer, solid, p.min_width / 2.0);
            }
            // Spokes end where the plane's area ends.
            let whole = rows.clone();
            let mut spokes = Vec::new();
            for &pin in &task.nets[p.net as usize].pins {
                let Some(solid) = task.pins[pin as usize].on(layer) else { continue };
                for joint in task.pins[pin as usize].joints.iter().filter(|j| (j.plane, j.layer) == (i as u32, layer)) {
                    rows.cut(maps, layer, solid, joint.gap + p.min_width / 2.0);
                    let own = joint.spokes.iter().filter_map(|&(a, b)| spoke(grid, pin, solid, a, b));
                    spokes.extend(own.filter(|s| s.nodes.iter().all(|&n| whole.contains(n as usize % grid.columns, n as usize / grid.columns))));
                }
            }
            let keeps = p.keeps.map(|k| k / (grid.step * grid.step));
            out[p.net as usize].push(Sheet { net: p.net, plane: i as u32, layer, map: maps.plane_maps[i] as usize, rows, spokes, keeps });
        }
    }
    out
}

/// Pads where no track can go may still have a plane across them.
pub fn join_covered(task: &Task, maps: &Maps, sheets: &mut [Vec<Sheet>], has_ports: impl Fn(u32, usize) -> bool) {
    let grid = &maps.grid;
    for s in sheets.iter_mut().flatten() {
        for &pin in &task.nets[s.net as usize].pins {
            let p = &task.pins[pin as usize];
            let is_apart = p.joints.iter().any(|j| (j.plane, j.layer) == (s.plane, s.layer));
            let Some(solid) = p.on(s.layer).filter(|_| p.is_pad && !is_apart && !has_ports(pin, s.layer)) else { continue };
            let [x0, y0, x1, y1] = grid.around(&solid.bounds, 0.0);
            let points = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y)));
            let points = points.filter(|&(x, y)| s.rows.contains(x, y) && solid.distance(maps.place(s.layer, y * grid.columns + x), 1.0) <= 0.0);
            let nodes: Vec<u32> = points.map(|(x, y)| (y * grid.columns + x) as u32).collect();
            // A few of them are enough, as other nets cannot cross the pad.
            s.spokes.extend(nodes.iter().step_by(nodes.len().div_ceil(16).max(1)).map(|&n| Spoke { pin, nodes: vec![n] }));
        }
    }
}

fn spoke(grid: &Grid, pin: u32, solid: &Solid, from: Vec2, to: Vec2) -> Option<Spoke> {
    let far = (to - from).length();
    let steps = (far / (0.5 * grid.step)).ceil().max(1.0);
    let mut nodes = Vec::new();
    for k in 0..=steps as usize {
        let p = from + (to - from).scaled(k as f64 / steps);
        if solid.distance(p, grid.step) <= 0.0 {
            continue;
        }
        let place = |v: f64| (v / grid.step).round();
        let (x, y) = (place(p.x - grid.corner.x), place(p.y - grid.corner.y));
        if x < 0.0 || y < 0.0 || x >= grid.columns as f64 || y >= grid.rows as f64 {
            return None;
        }
        nodes.push(y as u32 * grid.columns as u32 + x as u32);
    }
    // The end may lie on a point just inside of the gap, so one more is needed.
    let way = (to - from).scaled(0.75 * grid.step / far);
    let p = to + way;
    let (x, y) = (((p.x - grid.corner.x) / grid.step).round(), ((p.y - grid.corner.y) / grid.step).round());
    if x < 0.0 || y < 0.0 || x >= grid.columns as f64 || y >= grid.rows as f64 {
        return None;
    }
    nodes.push(y as u32 * grid.columns as u32 + x as u32);
    nodes.dedup();
    Some(Spoke { pin, nodes })
}

/// The pieces that the planes of a net fall into, each with a number.
#[derive(Clone, Debug, Default)]
pub struct Islands {
    /// For each layer, the first row and the runs of points in each.
    layers: Vec<Option<(usize, Vec<Vec<Run>>)>>,
    /// Points in each piece.
    pub sizes: Vec<u32>,
    /// Pins that spokes join to pieces.
    pub joined: Vec<(u32, u32)>,
    /// Pieces that stay even if no pin is on them.
    pub kept: Vec<bool>,
    /// For each square of the grid, layer by layer, the piece in it, or one of these.
    squares: Vec<u32>,
}

const NO_PIECE: u32 = u32::MAX;
const SOME_PIECES: u32 = u32::MAX - 1;

#[derive(Clone, Copy, Debug)]
struct Run {
    from: u16,
    to: u16,
    island: u32,
}

impl Islands {
    /// `own` says where the net itself is counted in the maps, if it is.
    pub fn find(maps: &Maps, net: u32, sheets: &[Sheet], own: Option<&Own>) -> Islands {
        let grid = &maps.grid;
        let mut layers: Vec<Option<(usize, Vec<Vec<Run>>)>> = vec![None; grid.layers];
        let mut count = 0;
        for layer in 0..grid.layers {
            let here: Vec<&Sheet> = sheets.iter().filter(|s| s.layer == layer).collect();
            let Some(first) = here.iter().map(|s| s.rows.first).min() else { continue };
            let end = here.iter().map(|s| s.rows.first + s.rows.rows.len()).max().unwrap_or(first);
            let row = |y: usize| {
                let mut runs: Vec<Run> = Vec::new();
                for s in &here {
                    let Some(row) = y.checked_sub(s.rows.first).and_then(|r| s.rows.rows.get(r)) else { continue };
                    let start = layer * grid.sheet + y * grid.columns;
                    let cells = &maps.tracks[s.map].cells[start..start + grid.columns];
                    let bits = own.map_or(0, |o| o.of_tracks(s.map)) + start;
                    for &(from, to) in row {
                        let mut open = None;
                        for x in from..to {
                            let cell = cells[x as usize];
                            let owner = cell & BLOCKED;
                            let others = || own.map_or(cell >> USE_BITS, |o| o.others(cell, bits + x as usize));
                            let is_free = (owner == FREE || owner == net) && others() == 0;
                            match (is_free, open) {
                                (true, None) => open = Some(x),
                                (false, Some(f)) => {
                                    runs.push(Run { from: f, to: x, island: 0 });
                                    open = None;
                                }
                                _ => {}
                            }
                        }
                        if let Some(f) = open {
                            runs.push(Run { from: f, to, island: 0 });
                        }
                    }
                }
                runs.sort_unstable_by_key(|r| r.from);
                runs
            };
            let mut rows: Vec<Vec<Run>> = (first..end).map(row).collect();
            for r in rows.iter_mut().flatten() {
                r.island = count;
                count += 1;
            }
            layers[layer] = Some((first, rows));
        }
        let mut groups = Groups::new(count as usize);
        for (_, rows) in layers.iter().flatten() {
            for (i, row) in rows.iter().enumerate() {
                for w in row.windows(2).filter(|w| w[1].from <= w[0].to) {
                    groups.join(w[0].island as usize, w[1].island as usize);
                }
                let Some(next) = rows.get(i + 1) else { continue };
                let mut j = 0;
                for r in row {
                    while j < next.len() && next[j].to <= r.from {
                        j += 1;
                    }
                    for n in next[j..].iter().take_while(|n| n.from < r.to) {
                        groups.join(r.island as usize, n.island as usize);
                    }
                }
            }
        }
        let mut names = vec![u32::MAX; count as usize];
        let mut sizes = Vec::new();
        for r in layers.iter_mut().flatten().flat_map(|l| l.1.iter_mut().flatten()) {
            let name = &mut names[groups.of(r.island as usize)];
            if *name == u32::MAX {
                *name = sizes.len() as u32;
                sizes.push(0);
            }
            r.island = *name;
            sizes[*name as usize] += (r.to - r.from) as u32;
        }
        let mut squares = vec![NO_PIECE; grid.layers * grid.square_rows * grid.square_columns];
        for (layer, rows) in layers.iter().enumerate() {
            let Some((first, rows)) = rows else { continue };
            for (y, row) in rows.iter().enumerate() {
                let line = (layer * grid.square_rows + (first + y) / SQUARE) * grid.square_columns;
                for r in row {
                    for s in &mut squares[line + r.from as usize / SQUARE..=line + (r.to as usize - 1) / SQUARE] {
                        *s = if *s == NO_PIECE || *s == r.island { r.island } else { SOME_PIECES };
                    }
                }
            }
        }
        let mut islands = Islands { layers, kept: vec![false; sizes.len()], sizes, joined: Vec::new(), squares };
        for s in sheets {
            let cells = &maps.tracks[s.map].cells[s.layer * grid.sheet..];
            for spoke in &s.spokes {
                let free = |&n: &u32| {
                    let cell = cells[n as usize];
                    let owner = cell & BLOCKED;
                    let bit = |o: &Own| o.of_tracks(s.map) + s.layer * grid.sheet + n as usize;
                    (owner == FREE || owner == net) && own.map_or(cell >> USE_BITS, |o| o.others(cell, bit(o))) == 0
                };
                let end = *spoke.nodes.last().unwrap() as usize;
                if let Some(island) = islands.at(s.layer, end % grid.columns, end / grid.columns)
                    && spoke.nodes.iter().all(free)
                {
                    islands.joined.push((spoke.pin, island));
                }
            }
            if let (Some(least), Some((_, rows))) = (s.keeps, &islands.layers[s.layer]) {
                for run in rows.iter().flatten() {
                    // Very small ones are only there because the maps are not exact.
                    let size = islands.sizes[run.island as usize] as f64;
                    islands.kept[run.island as usize] |= size > least.max(20.0);
                }
            }
        }
        islands
    }

    #[inline]
    pub fn at(&self, layer: usize, x: usize, y: usize) -> Option<u32> {
        let (first, rows) = self.layers[layer].as_ref()?;
        let row = rows.get(y.checked_sub(*first)?)?;
        let i = row.partition_point(|r| r.to as usize <= x);
        row.get(i).filter(|r| r.from as usize <= x).map(|r| r.island)
    }

    /// Whether some of the pieces that are wanted have a point in a square.
    pub fn is_in_square(&self, grid: &Grid, i: usize, wanted: &[bool]) -> bool {
        match self.squares[i] {
            NO_PIECE => false,
            SOME_PIECES => {
                let mut found = false;
                grid.in_square(i, |cell| found |= self.at_cell(grid, cell).is_some_and(|k| wanted[k as usize]));
                found
            }
            piece => wanted[piece as usize],
        }
    }

    /// The piece at a cell that counts through the layers.
    pub fn at_cell(&self, grid: &Grid, cell: usize) -> Option<u32> {
        let i = cell % grid.sheet;
        self.at(cell / grid.sheet, i % grid.columns, i / grid.columns)
    }

    /// The points of the pieces that are wanted, as layer, row, first column and the one after the last.
    pub fn runs(&self, wanted: &[bool]) -> impl Iterator<Item = (usize, usize, usize, usize)> {
        let layers = self.layers.iter().enumerate().filter_map(|(l, rows)| Some((l, rows.as_ref()?)));
        layers.flat_map(move |(l, (first, rows))| {
            let rows = rows.iter().enumerate();
            rows.flat_map(move |(i, row)| {
                let own = row.iter().filter(|r| wanted[r.island as usize]);
                own.map(move |r| (l, first + i, r.from as usize, r.to as usize))
            })
        })
    }

    /// All points of a piece: layer, column and row.
    pub fn points(&self, island: u32) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        let layers = self.layers.iter().enumerate().filter_map(|(l, rows)| Some((l, rows.as_ref()?)));
        layers.flat_map(move |(l, (first, rows))| {
            rows.iter().enumerate().flat_map(move |(i, row)| {
                let own = row.iter().filter(move |r| r.island == island);
                own.flat_map(move |r| (r.from as usize..r.to as usize).map(move |x| (l, x, first + i)))
            })
        })
    }
}
