//! The colours of a STEP file.

use super::file::{File, Value};
use crate::Material;
use std::collections::HashMap;

/// Materials by the solid, shell or face that has them.
pub fn materials(file: &File) -> HashMap<u64, Material> {
    let mut known: HashMap<u64, Option<Material>> = HashMap::new();
    let mut out = HashMap::new();
    for (_, e) in file.find(|n| n == "STYLED_ITEM" || n == "OVER_RIDING_STYLED_ITEM") {
        let styles_and_item = match e.get("STYLED_ITEM") {
            // The name is in another part of a complex record.
            Some([styles, item]) => Some((styles, item)),
            Some([_, styles, item, ..]) => Some((styles, item)),
            _ => match e.values() {
                [_, styles, item, ..] => Some((styles, item)),
                _ => None,
            },
        };
        let Some((styles, Some(item))) = styles_and_item.map(|(s, i)| (s, i.id())) else {
            continue;
        };
        let mut found = styles.ids().filter_map(|s| {
            *known.entry(s).or_insert_with(|| {
                let mut look = Look::default();
                walk(file, s, &mut look, 0);
                look.color.map(|c| Material::of(c, 1.0 - look.transparency))
            })
        });
        if let Some(m) = found.next() {
            out.insert(item, m);
        }
    }
    out
}

#[derive(Default)]
struct Look {
    color: Option<[f32; 3]>,
    transparency: f32,
}

fn walk(file: &File, id: u64, look: &mut Look, depth: u32) {
    let Some(e) = file.entity(id).filter(|_| depth < 12) else { return };
    let Some(name) = e.names().next() else { return };
    let v = e.values();
    match name {
        "COLOUR_RGB" => {
            let part = |i: usize| v.get(i).and_then(Value::number).unwrap_or(0.0) as f32;
            look.color.get_or_insert([part(1), part(2), part(3)]);
        }
        "DRAUGHTING_PRE_DEFINED_COLOUR" | "PRE_DEFINED_COLOUR" => {
            let Some(Value::Text(name)) = v.first() else { return };
            let color = match *name {
                "red" => [1.0, 0.0, 0.0],
                "green" => [0.0, 1.0, 0.0],
                "blue" => [0.0, 0.0, 1.0],
                "yellow" => [1.0, 1.0, 0.0],
                "magenta" => [1.0, 0.0, 1.0],
                "cyan" => [0.0, 1.0, 1.0],
                "black" => [0.0; 3],
                "white" => [1.0; 3],
                _ => return,
            };
            look.color.get_or_insert(color);
        }
        "SURFACE_STYLE_TRANSPARENT" => {
            look.transparency = v.first().and_then(Value::number).unwrap_or(0.0) as f32;
        }
        // Lines and edges are not drawn.
        "CURVE_STYLE" | "POINT_STYLE" | "SURFACE_STYLE_BOUNDARY" => {}
        _ => {
            // The fill counts before what else is said about a surface.
            let direct = v.iter().filter_map(Value::id);
            let listed = v.iter().flat_map(Value::ids);
            for id in direct.chain(listed) {
                walk(file, id, look, depth + 1);
            }
        }
    }
}
