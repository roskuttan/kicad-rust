//! A few layers of the grid, with all that is needed to move them on by themselves.
//!
//! Voltages lie on the edges of the cells and currents around them. Both have their lengths in them, so
//! that nothing has to be divided on the way. Each slab has copies of what it needs from the slabs
//! under and over it.

/// Layers of points that take up what comes to the faces of the grid.
pub const SOFT: usize = 8;

/// For each point next to a face: how fast the memory fades, and what goes into it.
#[derive(Clone, Debug, Default)]
pub struct Soft {
    /// By the number of the line, for voltages; empty where faces are of copper.
    pub volts: Vec<[f32; 2]>,
    /// The same half a step further, for currents.
    pub amps: Vec<[f32; 2]>,
}

impl Soft {
    pub fn is_in(&self, i: usize) -> bool {
        !self.volts.is_empty() && (i <= SOFT || i + 1 + SOFT >= self.volts.len())
    }
}

/// What does not differ between slabs.
#[derive(Debug)]
pub struct Common {
    pub size: [usize; 3],
    pub soft: [Soft; 3],
    /// Of the currents: the spans of the lines over the steps between them, by direction.
    pub spans: [Vec<f32>; 3],
    pub inverse_steps: [Vec<f32>; 3],
}

/// Three numbers for each point, by direction.
pub type Three = [Vec<f32>; 3];

#[derive(Debug)]
pub struct Slab {
    /// From which layer to before which one.
    pub from: usize,
    pub to: usize,
    pub volts: Three,
    pub amps: Three,
    /// What is left of a voltage after a step, and what the current adds to it.
    pub stays: Three,
    pub gains: Three,
    /// The currents around x and y in the layer under this slab, and the voltages in that over it.
    pub under: [Vec<f32>; 2],
    pub over: [Vec<f32>; 2],
    /// What each volt of the source adds: the direction and the number of an edge, and how much.
    pub pushes: Vec<(usize, usize, f32)>,
    /// The memory of the soft faces: by direction of the face normal, for two directions each.
    memory: [Memory; 3],
}

/// What soft faces of one direction remember, for voltages and for currents.
#[derive(Debug, Default)]
struct Memory {
    volts: [Vec<f32>; 2],
    amps: [Vec<f32>; 2],
}

fn zeros(count: usize) -> Vec<f32> {
    vec![0.0; count]
}

impl Slab {
    pub fn new(common: &Common, from: usize, to: usize) -> Slab {
        let [nx, ny, _] = common.size;
        let all = nx * ny * (to - from);
        let three = || [zeros(all), zeros(all), zeros(all)];
        let two = || [zeros(nx * ny), zeros(nx * ny)];
        let soft = |d: usize, count: usize| {
            let count = if common.soft[d].volts.is_empty() { 0 } else { count };
            let two = || [zeros(count), zeros(count)];
            Memory { volts: two(), amps: two() }
        };
        let layers = (from..to).filter(|&k| common.soft[2].is_in(k)).count();
        Slab {
            from,
            to,
            volts: three(),
            amps: three(),
            stays: three(),
            gains: three(),
            under: two(),
            over: two(),
            pushes: Vec::new(),
            memory: [
                soft(0, 2 * (SOFT + 1) * ny * (to - from)),
                soft(1, 2 * (SOFT + 1) * nx * (to - from)),
                soft(2, layers * nx * ny),
            ],
        }
    }

    /// Moves the voltages on, and the currents of all layers but the last one behind them, while they are
    /// still at hand.
    pub fn sweep(&mut self, common: &Common, sent: f32) {
        let flat = common.size[0] * common.size[1];
        let mut layer = 0;
        for k in self.from..self.to {
            self.move_volts(common, k, layer);
            for &(d, at, push) in self.pushes.iter().filter(|p| p.1 / flat == k - self.from) {
                self.volts[d][at] += push * sent;
            }
            if k > self.from {
                let before = layer - usize::from(common.soft[2].is_in(k - 1));
                self.move_amps(common, k - 1, before);
            }
            layer += usize::from(common.soft[2].is_in(k));
        }
    }

    /// The currents of the last layer, once the voltages over it are known.
    pub fn finish(&mut self, common: &Common) {
        let layer = (self.from..self.to - 1).filter(|&k| common.soft[2].is_in(k)).count();
        self.move_amps(common, self.to - 1, layer);
    }

    fn move_volts(&mut self, common: &Common, k: usize, layer: usize) {
        let [nx, ny, nz] = common.size;
        let flat = nx * ny;
        let at = (k - self.from) * flat;
        let [vx, vy, vz] = &mut self.volts;
        let [sx, sy, sz] = &self.stays;
        let [gx, gy, gz] = &self.gains;
        let [ax, ay, az] = &self.amps;
        let here = at..at + flat;
        let (vx, vy, vz) = (&mut vx[here.clone()], &mut vy[here.clone()], &mut vz[here.clone()]);
        let (sx, sy, sz) = (&sx[here.clone()], &sy[here.clone()], &sz[here.clone()]);
        let (gx, gy, gz) = (&gx[here.clone()], &gy[here.clone()], &gz[here.clone()]);
        // Under the first slab there is nothing.
        let (ax_under, ay_under): (&[f32], &[f32]) = match k > self.from {
            true => (&ax[at - flat..at], &ay[at - flat..at]),
            false => (&self.under[0], &self.under[1]),
        };
        let (ax, ay, az) = (&ax[here.clone()], &ay[here.clone()], &az[here]);

        // Edges on the faces of the grid stay at zero: their gain is zero.
        for j in 1..ny {
            let (row, before) = (j * nx..(j + 1) * nx, (j - 1) * nx..j * nx);
            along(&mut vx[row.clone()], &sx[row.clone()], &gx[row.clone()], [
                &az[row.clone()], &az[before.clone()], &ay_under[row.clone()], &ay[row.clone()],
            ]);
            // One to the left, for all but the first of the row.
            let (inner, left) = (row.start + 1..row.end, row.start..row.end - 1);
            along(&mut vz[inner.clone()], &sz[inner.clone()], &gz[inner.clone()], [
                &ay[inner.clone()], &ay[left], &ax[before.start + 1..before.end], &ax[inner],
            ]);
        }
        for j in 0..ny {
            let (inner, left) = (j * nx + 1..(j + 1) * nx, j * nx..(j + 1) * nx - 1);
            along(&mut vy[inner.clone()], &sy[inner.clone()], &gy[inner.clone()], [
                &ax[inner.clone()], &ax_under[inner.clone()], &az[left], &az[inner],
            ]);
        }

        // Soft faces, one direction after the other.
        let soft = &common.soft;
        if !soft[0].volts.is_empty() {
            let wide = 2 * (SOFT + 1);
            let [first, second] = &mut self.memory[0].volts;
            for j in 0..ny {
                let memory = ((k - self.from) * ny + j) * wide..((k - self.from) * ny + j + 1) * wide;
                let (first, second) = (&mut first[memory.clone()], &mut second[memory]);
                for (m, i) in (0..=SOFT).chain(nx - 1 - SOFT..nx).enumerate().filter(|(_, i)| *i > 0) {
                    let [fade, new] = soft[0].volts[i];
                    let p = j * nx + i;
                    first[m] = fade * first[m] + new * (az[p] - az[p - 1]);
                    vy[p] -= gy[p] * first[m];
                    second[m] = fade * second[m] + new * (ay[p] - ay[p - 1]);
                    vz[p] += gz[p] * second[m];
                }
            }
        }
        if !soft[1].volts.is_empty() {
            let [first, second] = &mut self.memory[1].volts;
            let rows = (0..=SOFT).chain(ny - 1 - SOFT..ny).enumerate().filter(|(_, j)| *j > 0);
            for (m, j) in rows {
                let start = ((k - self.from) * 2 * (SOFT + 1) + m) * nx;
                let (first, second) = (&mut first[start..start + nx], &mut second[start..start + nx]);
                let (row, before) = (j * nx..(j + 1) * nx, (j - 1) * nx..j * nx);
                let c = soft[1].volts[j];
                fading(first, c, &az[row.clone()], &az[before.clone()], &mut vx[row.clone()], &gx[row.clone()], 1.0);
                fading(second, c, &ax[row.clone()], &ax[before], &mut vz[row.clone()], &gz[row], -1.0);
            }
        }
        if soft[2].is_in(k) && k > 0 && k < nz {
            let [first, second] = &mut self.memory[2].volts;
            let here = layer * flat..(layer + 1) * flat;
            let c = soft[2].volts[k];
            fading(&mut first[here.clone()], c, ay, ay_under, vx, gx, -1.0);
            fading(&mut second[here], c, ax, ax_under, vy, gy, 1.0);
        }
    }

    fn move_amps(&mut self, common: &Common, k: usize, layer: usize) {
        let [nx, ny, nz] = common.size;
        if k + 1 >= nz {
            return;
        }
        let flat = nx * ny;
        let at = (k - self.from) * flat;
        let here = at..at + flat;
        let [vx, vy, vz] = &self.volts;
        let (vx_over, vy_over): (&[f32], &[f32]) = match k + 1 < self.to {
            true => (&vx[at + flat..at + 2 * flat], &vy[at + flat..at + 2 * flat]),
            false => (&self.over[0], &self.over[1]),
        };
        let (vx, vy, vz) = (&vx[here.clone()], &vy[here.clone()], &vz[here.clone()]);
        let [ax, ay, az] = &mut self.amps;
        let (ax, ay, az) = (&mut ax[here.clone()], &mut ay[here.clone()], &mut az[here]);
        let (span, inverse) = (&common.spans, &common.inverse_steps);
        let (dz, sz) = (inverse[2][k], span[2][k]);
        for j in 0..ny {
            let row = j * nx..(j + 1) * nx;
            let (dy, sy) = (inverse[1][j], span[1][j]);
            if j + 1 < ny {
                let next = (j + 1) * nx..(j + 2) * nx;
                around(&mut ax[row.clone()], &span[0], dy * dz, [
                    &vz[next.clone()], &vz[row.clone()], &vy_over[row.clone()], &vy[row.clone()],
                ]);
                let (inner, right) = (row.start..row.end - 1, row.start + 1..row.end);
                around(&mut az[inner.clone()], &inverse[0], dy * sz, [
                    &vy[right], &vy[inner.clone()], &vx[next.start..next.end - 1], &vx[inner],
                ]);
            }
            let (inner, right) = (row.start..row.end - 1, row.start + 1..row.end);
            around(&mut ay[inner.clone()], &inverse[0], sy * dz, [
                &vx_over[inner.clone()], &vx[inner.clone()], &vz[right], &vz[inner],
            ]);
        }

        let soft = &common.soft;
        if !soft[0].amps.is_empty() {
            let wide = 2 * (SOFT + 1);
            let [first, second] = &mut self.memory[0].amps;
            for j in 0..ny {
                let memory = ((k - self.from) * ny + j) * wide..((k - self.from) * ny + j + 1) * wide;
                let (first, second) = (&mut first[memory.clone()], &mut second[memory]);
                for (m, i) in (0..=SOFT).chain(nx - 1 - SOFT..nx).enumerate().filter(|(_, i)| i + 1 < nx) {
                    let [fade, new] = soft[0].amps[i];
                    let p = j * nx + i;
                    first[m] = fade * first[m] + new * (vz[p + 1] - vz[p]);
                    ay[p] += inverse[0][i] * span[1][j] * dz * first[m];
                    if j + 1 < ny {
                        second[m] = fade * second[m] + new * (vy[p + 1] - vy[p]);
                        az[p] -= inverse[0][i] * inverse[1][j] * sz * second[m];
                    }
                }
            }
        }
        if !soft[1].amps.is_empty() {
            let [first, second] = &mut self.memory[1].amps;
            let rows = (0..=SOFT).chain(ny - 1 - SOFT..ny).enumerate().filter(|(_, j)| j + 1 < ny);
            for (m, j) in rows {
                let start = ((k - self.from) * 2 * (SOFT + 1) + m) * nx;
                let (first, second) = (&mut first[start..start + nx], &mut second[start..start + nx]);
                let (row, next) = (j * nx..(j + 1) * nx, (j + 1) * nx..(j + 2) * nx);
                let (c, dy) = (soft[1].amps[j], inverse[1][j]);
                fading_amps(first, c, &vz[next.clone()], &vz[row.clone()], &mut ax[row.clone()], &span[0], -dy * dz);
                fading_amps(second, c, &vx[next], &vx[row.clone()], &mut az[row], &inverse[0], dy * sz);
            }
        }
        if soft[2].is_in(k) {
            let [first, second] = &mut self.memory[2].amps;
            let c = soft[2].amps[k];
            for j in 0..ny {
                let row = j * nx..(j + 1) * nx;
                let memory = layer * flat + row.start..layer * flat + row.end;
                let (dy, sy) = (inverse[1][j], span[1][j]);
                if j + 1 < ny {
                    let first = &mut first[memory.clone()];
                    fading_amps(first, c, &vy_over[row.clone()], &vy[row.clone()], &mut ax[row.clone()], &span[0], dy * dz);
                }
                let second = &mut second[memory];
                fading_amps(second, c, &vx_over[row.clone()], &vx[row.clone()], &mut ay[row], &inverse[0], -sy * dz);
            }
        }
    }
}

/// Where nothing has come yet, numbers get so small that processors take a hundred times as long for them.
/// This is far below all that counts, and keeps them off from there.
const LEAST: f32 = 1e-25;

/// Voltages: what stays of each, and what the four currents around it add.
#[inline]
fn along(volts: &mut [f32], stays: &[f32], gains: &[f32], [a, b, c, d]: [&[f32]; 4]) {
    let n = volts.len();
    let (stays, gains) = (&stays[..n], &gains[..n]);
    let (a, b, c, d) = (&a[..n], &b[..n], &c[..n], &d[..n]);
    for i in 0..n {
        volts[i] = stays[i] * volts[i] + gains[i] * ((a[i] - b[i]) + (c[i] - d[i])) + LEAST;
    }
}

/// Currents: what the four voltages around each take from it.
#[inline]
fn around(amps: &mut [f32], by: &[f32], times: f32, [a, b, c, d]: [&[f32]; 4]) {
    let n = amps.len();
    let by = &by[..n];
    let (a, b, c, d) = (&a[..n], &b[..n], &c[..n], &d[..n]);
    for i in 0..n {
        amps[i] -= times * by[i] * ((a[i] - b[i]) - (c[i] - d[i]));
    }
}

#[inline]
fn fading(memory: &mut [f32], [fade, new]: [f32; 2], a: &[f32], b: &[f32], volts: &mut [f32], gains: &[f32], sign: f32) {
    let n = memory.len();
    let (a, b, gains, volts) = (&a[..n], &b[..n], &gains[..n], &mut volts[..n]);
    for i in 0..n {
        memory[i] = fade * memory[i] + new * (a[i] - b[i]) + LEAST;
        volts[i] += sign * gains[i] * memory[i];
    }
}

#[inline]
fn fading_amps(memory: &mut [f32], [fade, new]: [f32; 2], a: &[f32], b: &[f32], amps: &mut [f32], by: &[f32], times: f32) {
    let n = memory.len();
    let (a, b, by, amps) = (&a[..n], &b[..n], &by[..n], &mut amps[..n]);
    for i in 0..n {
        memory[i] = fade * memory[i] + new * (a[i] - b[i]) + LEAST;
        amps[i] += times * by[i] * memory[i];
    }
}
