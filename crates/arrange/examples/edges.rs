//! Checks on finished boards whether connectors and switches at the edge look the way that is found from
//! their footprint: `cargo run --release -p ecad-arrange --example edges -- BOARD...`

use ecad_arrange::edge::{direction, facing};
use ecad_arrange::region::Region;
use ecad_board::{Board, Layer, LayerSet};
use ecad_geom::{Pt, Rect};
use ecad_poly::PolySet;
use ecad_roles::{Kind, Roles};
use ecad_arrange::state::middle as center;
use ecad_shape::closed::board_area;
use ecad_shape::item::drawing;

fn main() {
    let names = ["right", "up", "left", "down"];
    let seen = LayerSet::of(&[Layer::F_SILK, Layer::B_SILK, Layer::F_FAB, Layer::B_FAB]);
    let mut count = [0; 3];
    for path in std::env::args().skip(1) {
        let Ok(board) = Board::open(path.as_ref()) else { continue };
        let area: PolySet = board_area(&board, 5_000).area;
        if area.is_empty() {
            continue;
        }
        let region = Region::new(&area, &[]);
        println!("{path}");
        for (f, p) in board.footprints.iter().zip(&Roles::of(&board).parts) {
            if !matches!(p.kind, Kind::Connector | Kind::Switch) || f.pads.is_empty() {
                continue;
            }
            let drawn = f.shapes.iter().filter(|s| !(s.layers & seen).is_empty());
            let points = drawn.flat_map(|s| drawing(&s.geometry, 0, false, 20_000)).map(|s| s.bounds());
            let r = points.chain(f.pads.iter().map(|p| Rect::of([p.position]))).fold(Rect::EMPTY, |a, b| a.union(b));
            let middle = center(&Rect::of(f.pads.iter().map(|p| p.position)));
            // Where the edge is, as seen from the part.
            let far = |q: u8| {
                let reach = [r.max.x - middle.x, middle.y - r.min.y, middle.x - r.min.x, r.max.y - middle.y][usize::from(q)];
                region.to_edge(middle, q) - f64::from(reach) / 1e6
            };
            let (is, at) = (0..4).map(|q| (q, far(q))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            if at > 2.5 {
                continue;
            }
            let d = direction(is);
            let to = f.transform.invert(middle + Pt { x: d.x * 1_000_000, y: d.y * 1_000_000 }) - f.transform.invert(middle);
            let found = facing(f, p.kind);
            let is_right = found.map(|x| {
                let d = direction(x.quarter);
                i64::from(d.x) * i64::from(to.x) + i64::from(d.y) * i64::from(to.y) > 500_000
            });
            count[match is_right { Some(true) => 0, Some(false) => 1, None => 2 }] += 1;
            if is_right != Some(true) {
                let side = found.map_or("not found", |f| names[usize::from(f.quarter)]);
                println!("  {:10} {side:9} edge {at:6.1} mm to ({:4.1} {:4.1}) {}", p.reference, f64::from(to.x) / 1e6, f64::from(to.y) / 1e6, f.lib_id);
            }
        }
    }
    println!("right {}, wrong {}, not found {}", count[0], count[1], count[2]);
}
