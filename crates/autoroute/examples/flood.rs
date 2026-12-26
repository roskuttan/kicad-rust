//! Draws where a net can get to from one of its pins if other nets do not matter, and where walls
//! are: BOARD NET X Y RADIUS LAYER OUT.ppm. The pin is the one closest to the middle.
use ecad_autoroute::grid::{BLOCKED, FREE, STEP_BITS, STEPS};
use ecad_autoroute::{route::Router, task::Task};
use ecad_board::Board;
use ecad_geom::Vec2;
use ecad_rules::Rules;
use ecad_shape::Places;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let board = Board::open(std::path::Path::new(&args[1])).unwrap();
    let n: Vec<f64> = args[3..7].iter().map(|a| a.parse().unwrap()).collect();
    let places = Places::new(&board);
    let rules = Rules::load(&board, &places);
    let task = Task::new(&board, &rules, &places);
    let watch = Default::default();
    let step = std::env::var("STEP").ok().and_then(|s| s.parse().ok()).map_or(task.grid_step(), |mm: f64| mm * 1e6);
    let router = Router::new(&task, step, &watch);
    let net = board.nets.iter().position(|n| *n == args[2]).unwrap() as u32;
    let (maps, grid) = (&router.maps, &router.maps.grid);
    let neck = &maps.tracks[maps.of_net[net as usize].1 as usize];
    let vias = &maps.vias[maps.via_of[task.nets[net as usize].class][1] as usize];
    let can = |cell: u32| cell & BLOCKED == FREE || cell & BLOCKED == net;
    let middle = Vec2::new(n[0] * 1e6, n[1] * 1e6);
    let far = |p: u32| (task.pins[p as usize].center - middle).length();
    let pin = task.nets[net as usize].pins.iter().copied().min_by(|&a, &b| far(a).total_cmp(&far(b))).unwrap();
    let mut seen = vec![false; grid.sheet * grid.layers];
    let mut todo: Vec<usize> = router.entries[pin as usize].ports.iter().map(|p| p.node as usize).collect();
    println!("half {:?} neck {:?}, {} ports: {:?}", maps.tracks[maps.of_net[net as usize].0 as usize].half, neck.half, todo.len(), router.entries[pin as usize].landings);
    todo.iter().for_each(|&i| seen[i] = true);
    let mut via_count = 0;
    while let Some(here) = todo.pop() {
        let (x, y) = (here % grid.sheet % grid.columns, here % grid.sheet / grid.columns);
        for (d, (dx, dy)) in STEPS.iter().enumerate() {
            let (nx, ny) = (x as i32 + dx, y as i32 + dy);
            if nx < 0 || ny < 0 || nx as usize >= grid.columns || ny as usize >= grid.rows {
                continue;
            }
            let there = here / grid.sheet * grid.sheet + ny as usize * grid.columns + nx as usize;
            let wall = if d < 4 { here } else { there };
            if !seen[there] && can(neck.cells[there]) && neck.cells[wall] >> (STEP_BITS + (d as u32 & 3)) & 1 == 0 {
                seen[there] = true;
                todo.push(there);
            }
        }
        if can(vias.cells[here % grid.sheet]) {
            via_count += 1;
            for l in 0..grid.layers {
                let there = l * grid.sheet + here % grid.sheet;
                if !seen[there] && can(neck.cells[there]) {
                    seen[there] = true;
                    todo.push(there);
                }
            }
        }
    }
    for l in 0..grid.layers {
        println!("layer {l}: {} points", seen[l * grid.sheet..(l + 1) * grid.sheet].iter().filter(|s| **s).count());
    }
    println!("{via_count} places for vias");
    // Each point of the picture shows the closest point of the grid.
    let (size, layer) = (1000usize, n[3] as usize);
    let mut out = format!("P6 {size} {size} 255\n").into_bytes();
    let place = |v: f64, c: f64| ((v - c) / grid.step).round();
    for py in 0..size {
        for px in 0..size {
            let at = |p: usize| (p as f64 / size as f64 - 0.5) * 2.0 * n[2] * 1e6;
            let p = middle + Vec2::new(at(px), at(py));
            let (x, y) = (place(p.x, grid.corner.x), place(p.y, grid.corner.y));
            let mut color = [40u8, 40, 40];
            if x >= 0.0 && y >= 0.0 && (x as usize) < grid.columns && (y as usize) < grid.rows {
                let i = y as usize * grid.columns + x as usize;
                let node = layer * grid.sheet + i;
                let owner = neck.cells[node] & BLOCKED;
                color = match () {
                    _ if (maps.place(layer, i) - p).length() < 0.12 * grid.step => [0, 0, 0],
                    _ if seen[node] => [90, 200, 90],
                    _ if can(owner) => [230, 230, 230],
                    _ if owner == BLOCKED => [200, 80, 80],
                    _ => [230, 160, 90],
                };
            }
            let on = |net_is_own: bool| task.things.iter().any(|t| {
                t.layers >> layer & 1 == 1 && t.stops_tracks && (t.net == net) == net_is_own
                    && t.solid.bounds.grown(1000).contains(p.round()) && t.solid.distance(p, 1000.0) <= 0.0
            });
            if on(false) {
                color = color.map(|c| c / 2);
            } else if on(true) {
                color = [60, 60, 220];
            }
            out.extend(color);
        }
    }
    std::fs::write(&args[7], out).unwrap();
}
