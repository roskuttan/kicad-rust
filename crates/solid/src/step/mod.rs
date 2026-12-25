//! STEP files. Which solids there are, where, and in which colours is found out here. The kernel
//! gets the faces of one solid and colour at a time, so it works on all cores, and nothing of the
//! colours is lost, which it does not know.

mod curve;
mod cut;
mod file;
mod knots;
mod placement;
mod plain;
mod style;
mod tree;

use crate::{Error, Fineness, Material, Piece, Solid};
use file::{File, Value};
use placement::Placement;
use rayon::prelude::*;
use std::collections::HashMap;
use tree::Shown;

/// Faces that are cut into triangles together.
const BATCH: usize = 64;

/// Faces of one solid with the same material.
struct Batch {
    /// Index into the solids.
    solid: usize,
    context: Option<u64>,
    faces: Vec<u64>,
    material: Material,
}

pub fn read(bytes: &[u8], fineness: Fineness) -> Result<Solid, Error> {
    // Names in other encodings do not matter to us.
    let text = String::from_utf8_lossy(bytes);
    let spelled = knots::spell_out(&text);
    let file = File::new(spelled.as_deref().unwrap_or(&text))?;
    let shown = tree::shown(&file);
    let materials = style::materials(&file);

    // Each solid is cut up once, however often it is shown.
    let mut solids: Vec<Shown> = Vec::new();
    let mut index: HashMap<(u64, Option<Look>), usize> = HashMap::new();
    let mut places: Vec<(usize, Placement)> = Vec::new();
    for s in &shown {
        let around = s.around.and_then(|a| materials.get(&a));
        let n = *index.entry((s.item, around.map(Look::from))).or_insert_with(|| {
            solids.push(*s);
            solids.len() - 1
        });
        places.push((n, s.place));
    }
    let mut batches = Vec::new();
    for (solid, s) in solids.iter().enumerate() {
        let around = s.around.and_then(|a| materials.get(&a)).copied();
        let mut groups: Vec<(Material, Vec<u64>)> = Vec::new();
        for (face, shell) in faces(&file, s.item) {
            let own = [face, shell, s.item].iter().find_map(|i| materials.get(i)).copied();
            let material = own.or(around).unwrap_or_default();
            match groups.iter_mut().find(|g| g.0 == material) {
                Some(g) => g.1.push(face),
                None => groups.push((material, vec![face])),
            }
        }
        for (material, faces) in groups {
            batches.extend(faces.chunks(BATCH).map(|f| Batch {
                solid,
                context: s.context,
                faces: f.to_vec(),
                material,
            }));
        }
    }

    let cut: Vec<cut::Cut> = batches
        .par_iter()
        .with_max_len(1)
        .map(|b| cut::cut(&file, b.context, &b.faces, fineness))
        .collect();
    let mut out = Solid::default();
    let lost: usize = cut.iter().map(|c| c.lost).sum();
    if lost > 0 {
        let all: usize = batches.iter().map(|b| b.faces.len()).sum();
        out.warnings.push(format!("{lost} of {all} surfaces could not be read"));
    }
    let mut by_solid: Vec<Vec<usize>> = vec![Vec::new(); solids.len()];
    for (i, b) in batches.iter().enumerate() {
        by_solid[b.solid].push(i);
    }
    for (solid, place) in places {
        for &i in &by_solid[solid] {
            out.pieces.push(cut[i].placed(&place, batches[i].material));
        }
    }
    Ok(out)
}

/// A material as something to look up.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Look([u32; 4]);

impl From<&Material> for Look {
    fn from(m: &Material) -> Look {
        let [r, g, b] = m.color;
        Look([r, g, b, m.opacity].map(f32::to_bits))
    }
}

/// The faces of a solid, each with the shell it is in.
fn faces(file: &File, item: u64) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    let mut open = vec![item];
    let mut steps = 0;
    while let Some(id) = open.pop() {
        let Some(e) = file.entity(id).filter(|_| steps < 100_000) else { continue };
        steps += 1;
        let Some(name) = e.names().next() else { continue };
        let is_shell = matches!(name, "CLOSED_SHELL" | "OPEN_SHELL" | "CONNECTED_FACE_SET");
        if is_shell {
            out.extend(e.values().iter().flat_map(Value::ids).map(|f| (f, id)));
        } else if id == item || name.starts_with("ORIENTED_") {
            open.extend(e.values().iter().filter_map(Value::id));
            open.extend(e.values().iter().flat_map(Value::ids));
        }
    }
    out
}

impl cut::Cut {
    fn placed(&self, place: &Placement, material: Material) -> Piece {
        let turned = Placement { origin: [0.0; 3], ..*place };
        let normal = |n: &[f32; 3]| {
            let n = turned.point(n.map(f64::from));
            let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-30);
            n.map(|v| (v / length) as f32)
        };
        Piece {
            material,
            points: self.points.iter().map(|p| place.point(*p).map(|v| v as f32)).collect(),
            normals: self.normals.iter().map(normal).collect(),
            triangles: self.triangles.clone(),
        }
    }
}
