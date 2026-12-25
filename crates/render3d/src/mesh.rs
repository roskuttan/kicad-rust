//! What goes to the graphics card.

use bytemuck::{Pod, Zeroable};
use ecad_solid::{Material, Solid};
use ecad_space::{Mesh, Place};
use glam::{Vec3, Vec4};
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct Vertex {
    pub at: [f32; 3],
    /// The last number is the roughness, below zero for metals.
    pub normal: [i16; 4],
    pub color: [u8; 4],
}

/// Where one model stands.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, PartialEq, Debug)]
pub struct Instance {
    pub rows: [[f32; 4]; 3],
    pub opacity: f32,
    pub glow: f32,
}

impl Instance {
    pub fn new(place: &Place) -> Instance {
        let [a, b, c] = place.axes;
        let row = |i: usize| [a[i], b[i], c[i], place.origin[i]];
        Instance { rows: [row(0), row(1), row(2)], opacity: 1.0, glow: 0.0 }
    }

    pub fn point(&self, p: Vec3) -> Vec3 {
        Vec3::from_array(self.rows.map(|r| Vec4::from_array(r).dot(p.extend(1.0))))
    }

    /// The most that anything gets longer.
    pub fn stretch(&self) -> f32 {
        let axis = |k: usize| Vec3::from_array(self.rows.map(|r| r[k])).length();
        axis(0).max(axis(1)).max(axis(2))
    }
}

/// Triangles on the graphics card.
pub struct Shape {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    /// The solid triangles come first, and then the clear ones.
    pub solid: u32,
    pub clear: u32,
    pub middle: Vec3,
    pub radius: f32,
    pub bounds: [Vec3; 2],
}

#[derive(Default)]
pub struct Builder {
    vertices: Vec<Vertex>,
    solid: Vec<u32>,
    clear: Vec<u32>,
}

impl Builder {
    pub fn add(
        &mut self,
        points: &[[f32; 3]],
        normals: &[[f32; 3]],
        triangles: &[[u32; 3]],
        m: &Material,
    ) {
        let first = self.vertices.len() as u32;
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let short = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let [r, g, b] = m.color.map(byte);
        let color = [r, g, b, byte(m.opacity)];
        let rough = short(m.roughness.max(0.01) * if m.metal { -1.0 } else { 1.0 });
        self.vertices.extend(points.iter().zip(normals).map(|(p, n)| {
            let [x, y, z] = n.map(short);
            Vertex { at: *p, normal: [x, y, z, rough], color }
        }));
        let list = if color[3] < 255 { &mut self.clear } else { &mut self.solid };
        list.extend(triangles.iter().flatten().map(|i| first + i));
    }

    pub fn mesh(&mut self, mesh: &Mesh, m: &Material) {
        self.add(&mesh.points, &mesh.normals, &mesh.triangles, m);
    }

    pub fn solid(solid: &Solid) -> Builder {
        let mut out = Builder::default();
        for p in &solid.pieces {
            out.add(&p.points, &p.normals, &p.triangles, &p.material);
        }
        out
    }

    /// `None` if there is nothing in it.
    pub fn finish(self, device: &wgpu::Device) -> Option<Shape> {
        let points = self.vertices.iter().map(|v| Vec3::from_array(v.at));
        let [min, max] = points
            .clone()
            .fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[a, b], p| [a.min(p), b.max(p)]);
        let (solid, clear) = (self.solid.len() as u32, self.clear.len() as u32);
        if solid + clear == 0 || !min.is_finite() || !max.is_finite() {
            return None;
        }
        let middle = (min + max) / 2.0;
        let indices = [self.solid, self.clear].concat();
        let buffer = |label, contents: &[u8], usage| {
            let what = wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage };
            device.create_buffer_init(&what)
        };
        Some(Shape {
            radius: points.map(|p| p.distance(middle)).fold(0.0, f32::max),
            vertices: buffer(
                "vertices",
                bytemuck::cast_slice(&self.vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer("indices", bytemuck::cast_slice(&indices), wgpu::BufferUsages::INDEX),
            solid,
            clear,
            middle,
            bounds: [min, max],
        })
    }
}

/// A box of size 1 that starts at zero.
pub fn cube() -> Mesh {
    let mut out = Mesh::default();
    for axis in 0..3 {
        for side in [0.0, 1.0] {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let first = out.points.len() as u32;
            for (a, b) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                let mut p = [side; 3];
                (p[u], p[v]) = (a, b);
                let mut n = [0.0; 3];
                n[axis] = side * 2.0 - 1.0;
                out.points.push(p);
                out.normals.push(n);
            }
            let ways = if side > 0.0 { [[0, 1, 2], [0, 2, 3]] } else { [[0, 2, 1], [0, 3, 2]] };
            out.triangles.extend(ways.map(|t| t.map(|i| first + i)));
        }
    }
    out
}
