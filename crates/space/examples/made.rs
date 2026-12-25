//! Makes bodies for footprints that have a model, and compares them:
//! `made STEP [LIBRARY]` takes each `STEP`th footprint of the built-in ones.

use ecad_board::Board;
use ecad_library::pack::built_in;
use ecad_space::{Finder, Source, Space, made_body};

fn main() {
    let mut args = std::env::args().skip(1);
    let step = args.next().and_then(|a| a.parse().ok()).unwrap_or(50);
    let only = args.next();
    let pack = built_in();
    let mut finder = Finder::default();
    let mut all: Vec<([f32; 3], f32, String)> = Vec::new();
    let mut without = 0;
    for library in &pack.footprints {
        if only.as_ref().is_some_and(|o| *o != library.name) {
            continue;
        }
        for part in library.parts.iter().step_by(step) {
            let text = pack.text(part).unwrap();
            let name = format!("(footprint \"{}:{}\" (at 0 0)", library.name, part.name);
            let Some((_, rest)) = text.split_once("(layer") else { continue };
            let text = format!(
                "(kicad_pcb (version 20240108) (general (thickness 1.6)) (layers (0 \"F.Cu\" \
                 signal) (2 \"B.Cu\" signal)) {name} (layer{rest})"
            );
            let Ok(board) = Board::parse(text) else {
                println!("{}: cannot be read", part.name);
                continue;
            };
            let Some(body) = made_body(&board, 0, 1.6) else {
                without += 1;
                continue;
            };
            let space = Space::new(&board, &mut finder);
            let Some(p) = space.parts.first() else { continue };
            let Some(Source::BuiltIn(model)) = p.source else { continue };
            // Others would find their own model as the most similar one.
            let of = ecad_models::built_in().names().nth(model).unwrap_or("");
            if of.rsplit('/').next() != Some(&part.name) {
                continue;
            }
            let Ok(true_body) = ecad_models::built_in().read(model) else { continue };
            let points = true_body.pieces.iter().flat_map(|p| &p.points);
            let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
            for q in points {
                let q = p.place.point(*q);
                for i in 0..3 {
                    low[i] = low[i].min(q[i]);
                    high[i] = high[i].max(q[i]);
                }
            }
            // Without an edge the board has its middle elsewhere.
            let [a, b] = body.bounds().unwrap();
            let shift = p.room.place.origin;
            let [a, b] = [a, b].map(|c| [c[0] + shift[0], c[1] + shift[1], c[2]]);
            // The height over the board, and how much of the area over it is shared.
            let height = high[2] - 0.8;
            let shared: f32 =
                (0..2).map(|i| (b[i].min(high[i]) - a[i].max(low[i])).max(0.0)).product();
            let own: f32 = (0..2).map(|i| b[i] - a[i]).product();
            let true_area: f32 = (0..2).map(|i| high[i] - low[i]).product();
            let overlap = shared / (own + true_area - shared);
            all.push((
                [b[2], height, overlap],
                b[2] / height,
                format!("{}:{}", library.name, part.name),
            ));
        }
    }
    all.sort_by(|a, b| a.1.total_cmp(&b.1));
    let n = all.len();
    let good = |by: f32| all.iter().filter(|a| a.1 > 1.0 / by && a.1 < by).count() * 100 / n.max(1);
    println!("{n} compared, {without} are no parts");
    println!("height within 10 %: {} %, within 25 %: {} %", good(1.1), good(1.25));
    let mut overlaps: Vec<(f32, &str)> = all.iter().map(|a| (a.0[2], a.2.as_str())).collect();
    overlaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    if let (Some(middle), Some(tenth)) = (overlaps.get(n / 2), overlaps.get(n / 10)) {
        println!("shared area: half have {:.2} or more, nine of ten {:.2}", middle.0, tenth.0);
    }
    for (o, name) in overlaps.iter().take(12) {
        println!("  shared {o:.2}  {name}");
    }
    for (h, r, name) in all.iter().take(8).chain(all.iter().rev().take(8)) {
        println!("  height {:.2} for {:.2} ({r:.2})  {name}", h[0], h[1]);
    }
}
