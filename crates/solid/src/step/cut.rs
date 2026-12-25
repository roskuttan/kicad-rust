//! Hands faces to the kernel and gets triangles.

use super::file::File;
use super::plain;
use crate::Fineness;
use occt_geom::GeomSurface;
use occt_mesh::{IncrementalMesh, Parameters, Triangulation};
use occt_topo::{Face, Orientation};
use std::fmt::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[derive(Default)]
pub struct Cut {
    pub points: Vec<[f64; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Faces that have no triangles.
    pub lost: usize,
}

pub fn cut(file: &File, context: Option<u64>, faces: &[u64], fineness: Fineness) -> Cut {
    let text = alone(file, context, faces);
    let result = catch_unwind(AssertUnwindSafe(|| mesh(&text, faces, fineness)));
    let mut out = Cut::default();
    match result {
        Ok(Some((cut, lost))) => {
            out = cut;
            for face in lost {
                out.add_plain(file, context, face, &fineness);
            }
        }
        // The kernel is young. If it gives up on a face, only that one is lost.
        _ if faces.len() > 1 => {
            for half in faces.chunks(faces.len().div_ceil(2)) {
                out.append(cut(file, context, half, fineness));
            }
        }
        _ => out.add_plain(file, context, faces[0], &fineness),
    }
    out
}

impl Cut {
    fn append(&mut self, other: Cut) {
        let first = self.points.len() as u32;
        self.points.extend(other.points);
        self.normals.extend(other.normals);
        self.triangles.extend(other.triangles.iter().map(|t| t.map(|i| i + first)));
        self.lost += other.lost;
    }

    fn add_plain(&mut self, file: &File, context: Option<u64>, face: u64, fineness: &Fineness) {
        match plain::cut(file, context, face, fineness) {
            Some(cut) => self.append(cut),
            None => self.lost += 1,
        }
    }
}

/// A STEP file with nothing but these faces.
fn alone(file: &File, context: Option<u64>, faces: &[u64]) -> String {
    let ids = file.below(faces.iter().copied().chain(context));
    let mut out = String::with_capacity(ids.len() * 64);
    out.push_str("DATA;\n");
    for id in &ids {
        if let Some(text) = file.text(*id) {
            let _ = writeln!(out, "#{id}={text};");
        }
    }
    let free = ids.iter().max().map_or(1, |m| m.saturating_add(1));
    let _ = write!(out, "#{free}=OPEN_SHELL('',(");
    for (i, id) in faces.iter().enumerate() {
        let _ = write!(out, "{}#{id}", if i > 0 { "," } else { "" });
    }
    out.push_str("));\nENDSEC;\n");
    out
}

/// The triangles of the faces, and which faces have none.
fn mesh(text: &str, faces: &[u64], fineness: Fineness) -> Option<(Cut, Vec<u64>)> {
    let read = occt_io::read_step(text.as_bytes()).ok()?;
    // It warns of each face that it leaves out. The others are in order.
    let mut lost: Vec<u64> = read
        .warnings
        .iter()
        .filter_map(|w| w.strip_prefix("skipped face #")?.split(' ').next()?.parse().ok())
        .collect();
    let kept: Vec<u64> = faces.iter().copied().filter(|f| !lost.contains(f)).collect();
    let parameters = Parameters {
        deflection: fineness.distance,
        angle: fineness.angle,
        in_parallel: false,
        ..Parameters::default()
    };
    let result = IncrementalMesh::with_parameters(&read.shape, parameters).into_result();
    if result.faces.len() != kept.len() {
        return None;
    }
    let mut out = Cut::default();
    for ((face, triangles), id) in result.faces.iter().zip(kept) {
        match triangles.as_ref().filter(|t| !t.triangles.is_empty()) {
            Some(t) => add(&mut out, face, t),
            None => lost.push(id),
        }
    }
    Some((out, lost))
}

fn add(out: &mut Cut, face: &Face, t: &Triangulation) {
    let first = out.points.len();
    let turned = face.orientation() == Orientation::Reversed;
    out.points.extend(t.nodes.iter().map(|p| [p.x(), p.y(), p.z()]));
    let mut flat = vec![[0.0f64; 3]; t.nodes.len()];
    for t in &t.triangles {
        let mut corners = t.map(|n| n.wrapping_sub(1));
        if corners.iter().any(|&i| i >= flat.len()) {
            continue;
        }
        if turned {
            corners.swap(1, 2);
        }
        let [a, b, c] = corners.map(|i| out.points[first + i]);
        let u: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
        let v: [f64; 3] = std::array::from_fn(|i| c[i] - a[i]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        for i in corners {
            (0..3).for_each(|k| flat[i][k] += n[k]);
        }
        out.triangles.push(corners.map(|i| (first + i) as u32));
    }
    let surface = occt_topo::brep::tool::surface(face).0;
    for (i, flat) in flat.iter().enumerate() {
        // The surface knows its true direction, which makes round things look round.
        let exact = t.uv_nodes.get(i).zip(surface.as_ref()).and_then(|(uv, s)| {
            let d = s.d1(uv.x(), uv.y()).ok()?;
            let n = d.d1u.crossed(&d.d1v);
            unit([n.x(), n.y(), n.z()])
        });
        // Where that is not clear, as at the tip of a cone, the triangles tell.
        let around = unit(*flat);
        let normal = match (exact, around) {
            (Some(e), Some(a)) => {
                let along = e[0] * a[0] + e[1] * a[1] + e[2] * a[2];
                if along < 0.0 { e.map(|v| -v) } else { e }
            }
            (e, a) => e.or(a).unwrap_or([0.0, 0.0, 1.0]),
        };
        out.normals.push(normal.map(|v| v as f32));
    }
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (length > 1e-14 && length.is_finite()).then(|| v.map(|c| c / length))
}
