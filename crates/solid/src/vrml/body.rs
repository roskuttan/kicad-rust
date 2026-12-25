//! Faces with corners in any number, and their triangles.

use crate::{Material, Piece};
use earcut::Earcut;
use std::f32::consts::{PI, TAU};

type Vector = [f32; 3];

fn sub(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] - b[i])
}

fn dot(a: Vector, b: Vector) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: Vector) -> Option<Vector> {
    let length = dot(a, a).sqrt();
    (length > 0.0 && length.is_finite()).then(|| a.map(|v| v / length))
}

/// Where the three axes and the origin end up.
#[derive(Clone, Copy, Debug)]
pub struct Move {
    axes: [Vector; 3],
    origin: Vector,
}

impl Move {
    pub fn scaled(k: f32) -> Move {
        Move { axes: [[k, 0.0, 0.0], [0.0, k, 0.0], [0.0, 0.0, k]], origin: [0.0; 3] }
    }

    /// From a matrix with the shift in its last row.
    pub fn from_rows(m: &[f32; 16]) -> Move {
        let row = |i: usize| [m[4 * i], m[4 * i + 1], m[4 * i + 2]];
        Move { axes: [row(0), row(1), row(2)], origin: row(3) }
    }

    fn direction(&self, d: Vector) -> Vector {
        std::array::from_fn(|i| (0..3).map(|k| self.axes[k][i] * d[k]).sum())
    }

    fn point(&self, p: Vector) -> Vector {
        let d = self.direction(p);
        std::array::from_fn(|i| d[i] + self.origin[i])
    }

    /// First `inner`, then this one.
    pub fn after(&self, inner: &Move) -> Move {
        Move { axes: inner.axes.map(|a| self.direction(a)), origin: self.point(inner.origin) }
    }

    pub fn after_shift(&self, by: Vector) -> Move {
        Move { origin: self.point(by), ..*self }
    }

    pub fn after_scale(&self, [x, y, z]: Vector) -> Move {
        let [a, b, c] = self.axes;
        Move { axes: [a.map(|v| v * x), b.map(|v| v * y), c.map(|v| v * z)], ..*self }
    }

    /// A turn by an angle around an axis.
    pub fn after_turn(&self, [x, y, z, angle]: [f32; 4]) -> Move {
        let Some(axis) = unit([x, y, z]).filter(|_| angle != 0.0) else { return *self };
        let (sin, cos) = angle.sin_cos();
        let turned = |v: Vector| -> Vector {
            let c = cross(axis, v);
            let along = dot(axis, v) * (1.0 - cos);
            std::array::from_fn(|i| v[i] * cos + c[i] * sin + axis[i] * along)
        };
        let axes = Move::scaled(1.0).axes.map(turned);
        self.after(&Move { axes, origin: [0.0; 3] })
    }

    /// Turns directions of surfaces, which stay at right angles to them.
    fn normals(&self) -> Move {
        let [a, b, c] = self.axes;
        let mirrored = if dot(cross(a, b), c) < 0.0 { -1.0 } else { 1.0 };
        let axes = [cross(b, c), cross(c, a), cross(a, b)].map(|v| v.map(|x| x * mirrored));
        Move { axes, origin: [0.0; 3] }
    }

    fn is_mirrored(&self) -> bool {
        let [a, b, c] = self.axes;
        dot(cross(a, b), c) < 0.0
    }
}

pub struct Faces {
    points: Vec<Vector>,
    /// Where each face begins in the list of indices, which has a −1 after each, and its corners.
    faces: Vec<(usize, Vec<u32>)>,
    /// For each face, one per corner.
    normals: Option<Vec<Vec<Vector>>>,
    /// Edges that turn by less than this look round.
    pub crease: f32,
    /// Corners run clockwise.
    pub turned: bool,
}

impl Faces {
    pub fn new(points: &[f32], indices: &[f32]) -> Faces {
        let points: Vec<Vector> =
            points.as_chunks::<3>().0.iter().map(|p| [p[0], p[1], p[2]]).collect();
        let mut faces = Vec::new();
        let mut start = 0;
        for face in indices.split_inclusive(|i| *i < 0.0) {
            let corners = face.iter().filter(|i| **i >= 0.0).map(|i| *i as u32);
            faces.push((start, corners.collect::<Vec<_>>()));
            start += face.len();
        }
        Faces { points, faces, normals: None, crease: 0.0, turned: false }
    }

    pub fn count(&self) -> usize {
        self.faces.len()
    }

    pub fn start(&self, face: usize) -> usize {
        self.faces[face].0
    }

    pub fn first_point(&self, face: usize) -> usize {
        self.faces[face].1.first().map_or(0, |i| *i as usize)
    }

    pub fn set_normals(&mut self, vectors: &[f32], indices: &[f32], by_corner: bool) {
        let at = |i: usize| vectors.get(3 * i..3 * i + 3).and_then(|v| unit([v[0], v[1], v[2]]));
        let index = |i: usize| indices.get(i).map(|n| n.max(0.0) as usize);
        let of_face = |(f, (start, corners)): (usize, &(usize, Vec<u32>))| -> Option<Vec<Vector>> {
            let of_corner = |(c, point): (usize, &u32)| {
                let i = if by_corner {
                    index(start + c).unwrap_or(*point as usize)
                } else {
                    index(f).unwrap_or(f)
                };
                at(i)
            };
            corners.iter().enumerate().map(of_corner).collect()
        };
        self.normals = self.faces.iter().enumerate().map(of_face).collect();
    }

    pub fn block(size: Vector) -> Faces {
        let [x, y, z] = size.map(|s| s / 2.0);
        let points = (0..8)
            .flat_map(|i| {
                let side = |bit: usize, v: f32| if i >> bit & 1 == 1 { v } else { -v };
                [side(0, x), side(1, y), side(2, z)]
            })
            .collect::<Vec<_>>();
        let sides =
            [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let indices: Vec<f32> =
            sides.iter().flat_map(|s| s.iter().map(|i| *i as f32).chain([-1.0])).collect();
        Faces::new(&points, &indices)
    }

    /// A body around the y axis with a radius at the bottom and one at the top.
    pub fn cone([low, high]: [f32; 2], height: f32, ends: [bool; 2], side: bool) -> Faces {
        const STEPS: usize = 32;
        let mut points = Vec::new();
        for (r, y) in [(low, -height / 2.0), (high, height / 2.0)] {
            for i in 0..STEPS {
                let (sin, cos) = (TAU * i as f32 / STEPS as f32).sin_cos();
                points.extend([r * sin, y, r * cos]);
            }
        }
        let mut indices: Vec<f32> = Vec::new();
        if side {
            for i in 0..STEPS {
                let j = (i + 1) % STEPS;
                let mut face = vec![i, j, j + STEPS, i + STEPS];
                if high == 0.0 {
                    face.pop();
                }
                indices.extend(face.iter().map(|i| *i as f32).chain([-1.0]));
            }
        }
        if ends[0] {
            indices.extend((0..STEPS).rev().map(|i| i as f32).chain([-1.0]));
        }
        if ends[1] {
            indices.extend((STEPS..2 * STEPS).map(|i| i as f32).chain([-1.0]));
        }
        Faces { crease: 0.5, ..Faces::new(&points, &indices) }
    }

    pub fn ball(radius: f32) -> Faces {
        const AROUND: usize = 24;
        const UP: usize = 12;
        let mut points = Vec::new();
        for v in 0..=UP {
            let (sin, cos) = (PI * v as f32 / UP as f32).sin_cos();
            for u in 0..AROUND {
                let (s, c) = (TAU * u as f32 / AROUND as f32).sin_cos();
                points.extend([radius * sin * s, radius * cos, radius * sin * c]);
            }
        }
        let mut indices: Vec<f32> = Vec::new();
        for v in 0..UP {
            for u in 0..AROUND {
                let w = (u + 1) % AROUND;
                let (a, b) = (v * AROUND, (v + 1) * AROUND);
                let mut face = vec![b + u, b + w, a + w, a + u];
                if v == 0 {
                    face.pop();
                } else if v + 1 == UP {
                    face.remove(0);
                }
                indices.extend(face.iter().map(|i| *i as f32).chain([-1.0]));
            }
        }
        Faces { crease: 0.6, ..Faces::new(&points, &indices) }
    }

    /// The direction of each face, with its area as its length.
    fn directions(&self) -> Vec<Vector> {
        let of = |(_, corners): &(usize, Vec<u32>)| {
            let mut sum = [0.0; 3];
            let at = |i: u32| self.points.get(i as usize).copied().unwrap_or_default();
            let Some(first) = corners.first().map(|i| at(*i)) else { return sum };
            for w in corners[1..].windows(2) {
                let n = cross(sub(at(w[0]), first), sub(at(w[1]), first));
                (0..3).for_each(|i| sum[i] += n[i]);
            }
            if self.turned { sum.map(|v| -v) } else { sum }
        };
        self.faces.iter().map(of).collect()
    }

    /// The triangles of the faces that `wanted` picks.
    pub fn piece(&self, material: Material, place: &Move, wanted: impl Fn(usize) -> bool) -> Piece {
        let directions = self.directions();
        // The faces at each point.
        let mut first = vec![0u32; self.points.len() + 1];
        let corners = || {
            self.faces
                .iter()
                .enumerate()
                .flat_map(|(f, (_, c))| c.iter().map(move |i| (f, *i as usize)))
                .filter(|(_, i)| *i < self.points.len())
        };
        let round = self.crease > 0.0 && self.normals.is_none();
        let mut at_point = Vec::new();
        if round {
            corners().for_each(|(_, i)| first[i + 1] += 1);
            for i in 0..self.points.len() {
                first[i + 1] += first[i];
            }
            let mut next = first.clone();
            at_point = vec![0u32; first[self.points.len()] as usize];
            corners().for_each(|(f, i)| {
                at_point[next[i] as usize] = f as u32;
                next[i] += 1;
            });
        }
        let least = self.crease.min(PI).cos();
        let turn = place.normals();
        let swapped = self.turned != place.is_mirrored();

        let mut out = Piece { material, ..Piece::default() };
        let mut ear = Earcut::new();
        let mut cut: Vec<u32> = Vec::new();
        for (f, (_, corners)) in self.faces.iter().enumerate() {
            let good = corners.len() >= 3
                && corners.iter().all(|i| (*i as usize) < self.points.len())
                && wanted(f);
            let Some(own) = unit(directions[f]).filter(|_| good) else { continue };
            let base = out.points.len() as u32;
            for (c, &i) in corners.iter().enumerate() {
                let normal = if let Some(all) = &self.normals {
                    all[f][c]
                } else if round {
                    let near =
                        &at_point[first[i as usize] as usize..first[i as usize + 1] as usize];
                    let mut sum = [0.0; 3];
                    for n in near.iter().map(|g| directions[*g as usize]) {
                        if unit(n).is_some_and(|u| dot(u, own) >= least) {
                            (0..3).for_each(|k| sum[k] += n[k]);
                        }
                    }
                    unit(sum).unwrap_or(own)
                } else {
                    own
                };
                out.points.push(place.point(self.points[i as usize]));
                out.normals.push(unit(turn.direction(normal)).unwrap_or([0.0, 0.0, 1.0]));
            }
            cut.clear();
            if corners.len() == 3 {
                cut.extend([0, 1, 2]);
            } else {
                // Seen along the axis that the face points to most, with corners to the left.
                let axis =
                    (0..3).max_by(|a, b| own[*a].abs().total_cmp(&own[*b].abs())).unwrap_or(2);
                let (x, y) = ((axis + 1) % 3, (axis + 2) % 3);
                let flat = corners.iter().map(|i| {
                    let p = self.points[*i as usize];
                    [p[x] as f64, p[y] as f64]
                });
                ear.earcut(flat, &[], &mut cut);
                // The cutter does not keep the direction.
                let points: Vec<Vector> =
                    corners.iter().map(|i| self.points[*i as usize]).collect();
                for t in cut.as_chunks_mut::<3>().0 {
                    let [a, b, c] = [t[0], t[1], t[2]].map(|i| points[i as usize]);
                    let along = dot(cross(sub(b, a), sub(c, a)), own);
                    if (along < 0.0) != self.turned {
                        t.swap(1, 2);
                    }
                }
            }
            for t in cut.as_chunks::<3>().0 {
                let t = if swapped { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] };
                out.triangles.push(t.map(|i| base + i));
            }
        }
        out
    }
}
