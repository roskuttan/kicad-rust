//! Surfaces that bodies of parts are made of.

use ecad_solid::{Material, Piece, Solid};
use std::f32::consts::{FRAC_PI_2, TAU};

pub type P2 = [f32; 2];
pub type P3 = [f32; 3];

#[derive(Default)]
pub struct Mesh {
    pieces: Vec<Piece>,
}

fn unit3(a: P3) -> P3 {
    let l = a.iter().map(|c| c * c).sum::<f32>().sqrt().max(1e-12);
    a.map(|c| c / l)
}

/// A closed line around something, to the left. Each point has its direction away from it.
#[derive(Clone, Debug)]
pub struct Outline {
    points: Vec<(P2, P2)>,
    /// The middles of round corners, where they are sharp once they are moved in by the radius, and
    /// the way out from there.
    corners: Vec<(P2, P2)>,
    radius: f32,
}

impl Outline {
    /// A rectangle with round corners. With a radius of 0 they are sharp.
    pub fn rounded(at: P2, half: P2, radius: f32) -> Outline {
        let r = radius.min(half[0]).min(half[1]);
        let steps = if r > 0.0 { 6 } else { 0 };
        let mut points = Vec::new();
        let mut corners = Vec::new();
        for (corner, sign) in
            [[1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]].iter().enumerate()
        {
            let middle = [0, 1].map(|i| at[i] + sign[i] * (half[i] - r));
            corners.push((middle, *sign));
            if steps == 0 {
                // Both sides of a sharp corner have their own direction.
                for i in [corner, corner + 1] {
                    let (sin, cos) = (i as f32 * FRAC_PI_2).sin_cos();
                    points.push((middle, [cos, sin]));
                }
                continue;
            }
            for i in 0..=steps {
                let (sin, cos) = ((corner as f32 + i as f32 / steps as f32) * FRAC_PI_2).sin_cos();
                points.push(([middle[0] + r * cos, middle[1] + r * sin], [cos, sin]));
            }
        }
        Outline { points, corners, radius: r }
    }

    pub fn circle(at: P2, radius: f32, steps: usize) -> Outline {
        let on = |i| {
            let (sin, cos) = (i as f32 / steps as f32 * TAU).sin_cos();
            ([at[0] + radius * cos, at[1] + radius * sin], [cos, sin])
        };
        Outline { points: (0..steps).map(on).collect(), corners: Vec::new(), radius }
    }

    /// Any other shape, with sharp corners where it turns by more than 30 degrees.
    pub fn polygon(corners: &[P2]) -> Outline {
        let n = corners.len();
        let away = |i: usize| {
            let (a, b) = (corners[i % n], corners[(i + 1) % n]);
            let d = [b[1] - a[1], a[0] - b[0]];
            let l = d[0].hypot(d[1]).max(1e-9);
            d.map(|c| c / l)
        };
        let mut points = Vec::new();
        for (i, p) in corners.iter().enumerate() {
            let (a, b) = (away(i + n - 1), away(i));
            if a[0] * b[0] + a[1] * b[1] > 0.86 {
                let l = (a[0] + b[0]).hypot(a[1] + b[1]);
                points.push((*p, [(a[0] + b[0]) / l, (a[1] + b[1]) / l]));
            } else {
                points.extend([(*p, a), (*p, b)]);
            }
        }
        Outline { points, corners: Vec::new(), radius: 0.0 }
    }

    /// The points when each side is moved inwards.
    fn inset(&self, by: f32) -> Vec<P2> {
        let n = self.points.len();
        if self.corners.len() == 4 && by >= self.radius {
            let more = by - self.radius;
            let at = |(p, out): &(P2, P2)| [p[0] - more * out[0], p[1] - more * out[1]];
            return (0..n).map(|i| at(&self.corners[i * 4 / n])).collect();
        }
        let mut out = Vec::with_capacity(n);
        for (i, (p, away)) in self.points.iter().enumerate() {
            // At a sharp corner both points go to the same new corner.
            let same = |j: usize| self.points[j % n].0 == *p && self.points[j % n].1 != *away;
            let other = [i + n - 1, i + 1].into_iter().find(|&j| same(j));
            let d = match other.map(|j| self.points[j % n].1) {
                Some(o) => {
                    let k = 1.0 + away[0] * o[0] + away[1] * o[1];
                    [(away[0] + o[0]) / k.max(0.2), (away[1] + o[1]) / k.max(0.2)]
                }
                None => *away,
            };
            out.push([p[0] - by * d[0], p[1] - by * d[1]]);
        }
        out
    }
}

/// Where a wall goes from bottom to top: how far inside the outline, and how high.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub inset: f32,
    pub z: f32,
    /// The wall bends here without an edge.
    pub is_smooth: bool,
}

pub fn edge(inset: f32, z: f32) -> Step {
    Step { inset, z, is_smooth: false }
}

/// A quarter of a circle from one step to the other, which starts upright or lying.
pub fn bend(from: (f32, f32), to: (f32, f32), starts_upright: bool) -> Vec<Step> {
    const N: usize = 5;
    let step = |i: usize| {
        let (sin, cos) = (i as f32 / N as f32 * FRAC_PI_2).sin_cos();
        let (across, up) = if starts_upright { (1.0 - cos, sin) } else { (sin, 1.0 - cos) };
        Step {
            inset: from.0 + (to.0 - from.0) * across,
            z: from.1 + (to.1 - from.1) * up,
            is_smooth: true,
        }
    };
    (0..=N).map(step).collect()
}

impl Mesh {
    pub fn piece(&mut self, material: Material) -> &mut Piece {
        let i = self.pieces.iter().position(|p| p.material == material).unwrap_or_else(|| {
            self.pieces.push(Piece { material, ..Piece::default() });
            self.pieces.len() - 1
        });
        &mut self.pieces[i]
    }

    /// The wall around an outline.
    pub fn wall(&mut self, outline: &Outline, steps: &[Step], material: Material) {
        // Away from the wall, seen from the side.
        let slope = |i: usize| {
            let (a, b) = (steps[i], steps[i + 1]);
            let (across, up) = (b.z - a.z, b.inset - a.inset);
            let l = across.hypot(up).max(1e-9);
            [across / l, up / l]
        };
        let n = outline.points.len();
        let rings: Vec<Vec<P2>> = steps.iter().map(|s| outline.inset(s.inset)).collect();
        let last = steps.len() - 2;
        let piece = self.piece(material);
        for k in 0..=last {
            let own = slope(k);
            if (steps[k].z - steps[k + 1].z).abs() + (steps[k].inset - steps[k + 1].inset).abs()
                < 1e-7
            {
                continue;
            }
            let mix = |smooth: bool, other: Option<usize>| match other.filter(|_| smooth) {
                Some(o) => {
                    let o = slope(o);
                    [own[0] + o[0], own[1] + o[1]]
                }
                None => own,
            };
            let ends = [
                mix(steps[k].is_smooth, k.checked_sub(1)),
                mix(steps[k + 1].is_smooth, (k < last).then_some(k + 1)),
            ];
            let first = piece.points.len() as u32;
            for (ring, end) in [k, k + 1].into_iter().zip(ends) {
                for (p, (_, away)) in rings[ring].iter().zip(&outline.points) {
                    piece.points.push([p[0], p[1], steps[ring].z]);
                    piece.normals.push(unit3([away[0] * end[0], away[1] * end[0], end[1]]));
                }
            }
            let n = n as u32;
            for i in 0..n {
                let j = (i + 1) % n;
                if outline.points[i as usize].0 != outline.points[j as usize].0 {
                    piece.triangles.push([first + i, first + j, first + n + j]);
                    piece.triangles.push([first + i, first + n + j, first + n + i]);
                }
            }
        }
    }

    /// A flat face with holes in it.
    pub fn face(
        &mut self,
        outline: &Outline,
        inset: f32,
        holes: &[&Outline],
        z: f32,
        is_up: bool,
        material: Material,
    ) {
        let mut points = outline.inset(inset);
        points.dedup();
        if points.first() == points.last() {
            points.pop();
        }
        let mut starts = Vec::new();
        for hole in holes {
            starts.push(points.len() as u32);
            points.extend(hole.points.iter().map(|(p, _)| *p));
        }
        let mut corners: Vec<u32> = Vec::new();
        earcut::Earcut::new().earcut(points.iter().copied(), &starts, &mut corners);
        let piece = self.piece(material);
        let first = piece.points.len() as u32;
        piece.points.extend(points.iter().map(|p| [p[0], p[1], z]));
        let normal = [0.0, 0.0, if is_up { 1.0 } else { -1.0 }];
        piece.normals.extend(points.iter().map(|_| normal));
        for t in corners.chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| points[i as usize]);
            let is_left = (b[0] - a[0]) * (c[1] - a[1]) > (b[1] - a[1]) * (c[0] - a[0]);
            let t = [t[0], t[1], t[2]].map(|i| i + first);
            piece.triangles.push(if is_left == is_up { t } else { [t[0], t[2], t[1]] });
        }
    }

    /// A wall with a floor and a lid.
    pub fn block(&mut self, outline: &Outline, steps: &[Step], material: Material) {
        self.wall(outline, steps, material);
        let (low, high) = (steps[0], steps[steps.len() - 1]);
        self.face(outline, low.inset, &[], low.z, false, material);
        self.face(outline, high.inset, &[], high.z, true, material);
    }

    /// A strip of metal, seen from its side as this outline, `wide` across. `place` puts what is
    /// along, across and up into the space. The faces at both sides are cut.
    pub fn strip(
        &mut self,
        side: &Outline,
        wide: f32,
        bevel: f32,
        material: Material,
        place: impl Fn(P3) -> P3,
    ) {
        let mut own = Mesh::default();
        let half = wide / 2.0;
        let steps: Vec<Step> = bend((bevel, -half), (0.0, bevel - half), false)
            .into_iter()
            .chain(bend((0.0, half - bevel), (bevel, half), true))
            .collect();
        own.block(side, &steps, material);
        self.add(own, |[along, up, across]| place([along, across, up]));
    }

    /// Takes over what another has, moved by `place`, which must not stretch it.
    pub fn add(&mut self, other: Mesh, place: impl Fn(P3) -> P3) {
        let zero = place([0.0; 3]);
        let turn = |n: P3| {
            let p = place(n);
            [p[0] - zero[0], p[1] - zero[1], p[2] - zero[2]]
        };
        let [x, y, z] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(turn);
        let volume = x[0] * (y[1] * z[2] - y[2] * z[1]) - x[1] * (y[0] * z[2] - y[2] * z[0])
            + x[2] * (y[0] * z[1] - y[1] * z[0]);
        for p in other.pieces {
            let piece = self.piece(p.material);
            let first = piece.points.len() as u32;
            piece.points.extend(p.points.iter().map(|p| place(*p)));
            piece.normals.extend(p.normals.iter().map(|n| unit3(turn(*n))));
            let turned = p.triangles.iter().map(|t| {
                let [a, b, c] = t.map(|i| i + first);
                // In a mirror the outside would be inside.
                if volume > 0.0 { [a, b, c] } else { [a, c, b] }
            });
            piece.triangles.extend(turned);
        }
    }

    /// Takes over surfaces that are seen from the other side.
    pub fn inside_out(&mut self, mut other: Mesh) {
        for p in &mut other.pieces {
            p.normals.iter_mut().for_each(|n| *n = n.map(|c| -c));
            p.triangles.iter_mut().for_each(|t| t.swap(1, 2));
        }
        self.add(other, |p| p);
    }

    /// A ball of solder, flat where it is melted on.
    pub fn ball(&mut self, at: P2, radius: f32, height: f32, material: Material) {
        const N: usize = 10;
        // The part of a true ball that is this high, with its middle in the middle.
        let half = (height / 2.0).min(radius);
        let step = |i: usize| {
            let z = -(FRAC_PI_2 - 1e-3 - i as f32 / N as f32 * (TAU / 2.0 - 2e-3)).sin() * half;
            let r = (radius * radius - z * z).max(0.0).sqrt();
            Step { inset: radius - r, z: half + z, is_smooth: true }
        };
        let steps: Vec<Step> = (0..=N).map(step).collect();
        self.block(&Outline::circle(at, radius, 24), &steps, material);
    }

    /// Solder that climbs from the edge of a pad to a contact, `high` up at the contact. Both are
    /// given by their middles and halves.
    pub fn fillet(&mut self, pad: [P2; 2], contact: [P2; 2], high: f32, material: Material) {
        const N: usize = 7;
        let ring = |[at, half]: [P2; 2]| {
            let r = 0.35 * half[0].min(half[1]);
            Outline::rounded(at, half, r).points
        };
        let (a, b) = (ring(pad), ring(contact));
        let n = a.len();
        // It hangs: flat at the pad and steep at the contact.
        let at = |i: usize, k: usize| {
            let t = k as f32 / N as f32;
            let mix = |c: usize| a[i % n].0[c] + (b[i % n].0[c] - a[i % n].0[c]) * t;
            [mix(0), mix(1), 0.012 + high * t.powf(2.4)]
        };
        let piece = self.piece(material);
        let first = piece.points.len() as u32;
        for k in 0..=N {
            for i in 0..n {
                let (p, away) = (at(i, k), a[i].1);
                let (low, up) = (at(i, k.max(1) - 1), at(i, (k + 1).min(N)));
                let across = (up[0] - low[0]) * away[0] + (up[1] - low[1]) * away[1];
                let rise = up[2] - low[2];
                piece.points.push(p);
                piece.normals.push(unit3([away[0] * rise, away[1] * rise, -across + 1e-6]));
            }
        }
        let n = n as u32;
        for k in 0..N as u32 {
            for i in 0..n {
                let j = (i + 1) % n;
                let c = |k: u32, i: u32| first + k * n + i;
                piece.triangles.push([c(k, i), c(k, j), c(k + 1, j)]);
                piece.triangles.push([c(k, i), c(k + 1, j), c(k + 1, i)]);
            }
        }
    }

    /// A line drawn with a round pen that lies on a surface.
    pub fn stroke(&mut self, points: &[P2], wide: f32, z: f32, material: Material) {
        const ROUND: usize = 8;
        let half = wide / 2.0;
        let piece = self.piece(material);
        let mut polygon = |corners: &[P2]| {
            let first = piece.points.len() as u32;
            piece.points.extend(corners.iter().map(|p| [p[0], p[1], z]));
            piece.normals.extend(corners.iter().map(|_| [0.0, 0.0, 1.0]));
            for i in 2..corners.len() as u32 {
                piece.triangles.push([first, first + i - 1, first + i]);
            }
        };
        for p in points {
            let round = Outline::circle(*p, half, ROUND);
            polygon(&round.points.iter().map(|(p, _)| *p).collect::<Vec<_>>());
        }
        for line in points.windows(2) {
            let d = [line[1][0] - line[0][0], line[1][1] - line[0][1]];
            let l = d[0].hypot(d[1]);
            if l > 1e-6 {
                let s = [-d[1] / l * half, d[0] / l * half];
                let at = |p: P2, k: f32| [p[0] + k * s[0], p[1] + k * s[1]];
                polygon(&[
                    at(line[0], -1.0),
                    at(line[1], -1.0),
                    at(line[1], 1.0),
                    at(line[0], 1.0),
                ]);
            }
        }
    }

    pub fn done(self) -> Solid {
        Solid { pieces: self.pieces, warnings: Vec::new() }
    }
}
