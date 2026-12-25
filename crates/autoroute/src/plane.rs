//! Where the copper of planes will be once they are filled, and which pieces of it are connected.
//!
//! KiCad pours the copper after routing. It leaves out what is close to other nets, and what is
//! thinner than the zone allows. That is where a track of the zone's least width and clearance
//! fits, so the maps for tracks answer it.

use crate::grid::{BLOCKED, FREE, Grid, Maps, USE_BITS};
use crate::task::{Plane, Task};
use ecad_connect::Groups;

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
            for side in plane.outline.crossings(at).chunks_exact(2) {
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
    pub layer: usize,
    /// The map that says where it fits.
    pub map: usize,
    rows: Rows,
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
            out[p.net as usize].push(Sheet { layer, map: maps.plane_maps[i] as usize, rows });
        }
    }
    out
}

/// The pieces that the planes of a net fall into, each with a number.
#[derive(Clone, Debug, Default)]
pub struct Islands {
    /// For each layer, the first row and the runs of points in each.
    layers: Vec<Option<(usize, Vec<Vec<Run>>)>>,
    /// Points in each piece.
    pub sizes: Vec<u32>,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    from: u16,
    to: u16,
    island: u32,
}

impl Islands {
    /// The net itself must not be counted in the maps.
    pub fn find(maps: &Maps, net: u32, sheets: &[Sheet]) -> Islands {
        let grid = &maps.grid;
        let mut layers: Vec<Option<(usize, Vec<Vec<Run>>)>> = vec![None; grid.layers];
        let mut count = 0;
        for layer in 0..grid.layers {
            let own: Vec<&Sheet> = sheets.iter().filter(|s| s.layer == layer).collect();
            let Some(first) = own.iter().map(|s| s.rows.first).min() else { continue };
            let end = own.iter().map(|s| s.rows.first + s.rows.rows.len()).max().unwrap_or(first);
            let row = |y: usize| {
                let mut runs: Vec<Run> = Vec::new();
                for s in &own {
                    let Some(row) = y.checked_sub(s.rows.first).and_then(|r| s.rows.rows.get(r)) else { continue };
                    let start = layer * grid.sheet + y * grid.columns;
                    let cells = &maps.tracks[s.map].cells[start..start + grid.columns];
                    for &(from, to) in row {
                        let mut open = None;
                        for x in from..to {
                            let cell = cells[x as usize];
                            let owner = cell & BLOCKED;
                            let is_free = (owner == FREE || owner == net) && cell >> USE_BITS == 0;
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
        Islands { layers, sizes }
    }

    #[inline]
    pub fn at(&self, layer: usize, x: usize, y: usize) -> Option<u32> {
        let (first, rows) = self.layers[layer].as_ref()?;
        let row = rows.get(y.checked_sub(*first)?)?;
        let i = row.partition_point(|r| r.to as usize <= x);
        row.get(i).filter(|r| r.from as usize <= x).map(|r| r.island)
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
