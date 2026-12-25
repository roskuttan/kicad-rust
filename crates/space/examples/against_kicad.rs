//! Compares where parts stand with KiCad. For each board there must be a file that KiCad wrote:
//! `kicad-cli pcb export glb --subst-models -o BOARD.glb BOARD.kicad_pcb`
//!
//! `cargo run --release -p ecad-space --example against_kicad -- BOARD.kicad_pcb BOARD.glb ...`

use ecad_compute::{Choice, Compute};
use ecad_library::Places;
use ecad_space::{Finder, Place, Shelf, Space};
use serde_json::Value;
use std::collections::HashMap;
use std::error::Error;
use std::path::Path;

type Bounds = [[f32; 3]; 2];
/// Curves are cut into straight pieces in different places.
const CLOSE: f32 = 0.12;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut same, mut different) = (0, 0);
    for [path, theirs] in args.as_chunks::<2>().0 {
        let board = ecad_board::Board::parse(std::fs::read_to_string(path)?)?;
        let folder = Path::new(path).parent().unwrap_or(Path::new("."));
        let space = Space::new(&board, &mut Finder::new(Places::of_user(folder)));
        let compute = Compute::new(Choice::default());
        let mut shelf = Shelf::new(std::env::var_os("ECAD_MODELS").map(Into::into), compute, || {});
        shelf.fetch(&board, &space);
        shelf.finish();

        let mut ours: HashMap<u32, Bounds> = HashMap::new();
        for p in &space.parts {
            let solid = p.source.as_ref().and_then(|s| shelf.get(s)).flatten();
            for q in solid.iter().flat_map(|s| &s.pieces).flat_map(|p| &p.points) {
                add(ours.entry(p.footprint).or_insert(EMPTY), p.place.point(*q));
            }
        }
        let origin = [space.origin.x, space.origin.y].map(|v| v as f32 * 1e-6);
        let half = space.body.thickness / 2.0;
        let (mut good, mut bad) = (0, 0);
        let mut components = components(theirs)?;
        // Several models of one part stand there one by one.
        components.sort_by(|a, b| a.0.cmp(&b.0));
        components.dedup_by(|b, a| {
            let is_one =
                a.0 == b.0 && board.footprints.iter().filter(|f| f.reference() == a.0).count() == 1;
            is_one && {
                b.1.into_iter().for_each(|p| add(&mut a.1, p));
                true
            }
        });
        for (name, b) in components {
            // Metres, with y up. The bottom of the board is at zero.
            let turn = |p: [f32; 3]| {
                let [x, y, z] = p.map(|v| v * 1000.0);
                [x - origin[0], origin[1] - z, y - half]
            };
            let mut kicad = EMPTY;
            b.map(turn).into_iter().for_each(|p| add(&mut kicad, p));
            let own = board.footprints.iter().zip(0u32..).filter(|(f, _)| f.reference() == name);
            let own: Vec<_> = own.filter_map(|(_, i)| ours.get(&i)).collect();
            if own.is_empty() {
                continue;
            }
            let off = |o: &&&Bounds| {
                let ends = (0..2).flat_map(|e| (0..3).map(move |i| (e, i)));
                ends.map(|(e, i)| (o[e][i] - kicad[e][i]).abs()).fold(0.0, f32::max)
            };
            if own.iter().any(|o| off(&o) < CLOSE) {
                good += 1;
            } else {
                bad += 1;
                println!("  {name}: KiCad {kicad:.2?}, here {:.2?}", own[0]);
            }
        }
        println!("{path}: {good} parts stand where KiCad has them, {bad} do not");
        same += good;
        different += bad;
    }
    println!("in all {same} the same, {different} different");
    Ok(())
}

const EMPTY: Bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];

fn add(b: &mut Bounds, p: [f32; 3]) {
    for i in 0..3 {
        b[0][i] = b[0][i].min(p[i]);
        b[1][i] = b[1][i].max(p[i]);
    }
}

/// The names of what stands on the board, and boxes around them.
fn components(path: &str) -> Result<Vec<(String, Bounds)>, Box<dyn Error>> {
    let file = std::fs::read(path)?;
    let length =
        |at: usize| u32::from_le_bytes([file[at], file[at + 1], file[at + 2], file[at + 3]]);
    let text = 20 + length(12) as usize;
    let json: Value = serde_json::from_slice(&file[20..text])?;
    let data = &file[text + 8..];
    let mut out: Vec<(String, Bounds)> = Vec::new();
    for root in list(&json["scenes"][0]["nodes"]) {
        for i in list(&json["nodes"][index(root)]["children"]) {
            let node = &json["nodes"][index(i)];
            let mut b = EMPTY;
            visit(&json, data, node, Place::default(), &mut b);
            if let Some(name) = node["name"].as_str().filter(|_| b[0][0] <= b[1][0]) {
                out.push((name.to_owned(), b));
            }
        }
    }
    Ok(out)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn index(v: &Value) -> usize {
    v.as_u64().unwrap_or(0) as usize
}

fn visit(json: &Value, data: &[u8], node: &Value, place: Place, b: &mut Bounds) {
    let numbers = |name: &str| -> Vec<f32> {
        list(&node[name]).iter().filter_map(|v| Some(v.as_f64()? as f32)).collect()
    };
    let shift: [f32; 3] = numbers("translation").try_into().unwrap_or([0.0; 3]);
    let [x, y, z, w]: [f32; 4] = numbers("rotation").try_into().unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let turned = Place {
        axes: [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w)],
            [2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w)],
            [2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y)],
        ],
        origin: shift,
    };
    let scale: [f32; 3] = numbers("scale").try_into().unwrap_or([1.0; 3]);
    let place = place.after(&turned).after(&Place::scale(scale));
    if node["mesh"].is_u64() {
        for p in list(&json["meshes"][index(&node["mesh"])]["primitives"]) {
            let points = &json["accessors"][index(&p["attributes"]["POSITION"])];
            let view = &json["bufferViews"][index(&points["bufferView"])];
            let start = index(&view["byteOffset"]) + index(&points["byteOffset"]);
            let step = view["byteStride"].as_u64().unwrap_or(12) as usize;
            for i in 0..index(&points["count"]) {
                let at = start + i * step;
                add(b, place.point(bytemuck::pod_read_unaligned(&data[at..at + 12])));
            }
        }
    }
    for c in list(&node["children"]) {
        visit(json, data, &json["nodes"][index(c)], place, b);
    }
}
