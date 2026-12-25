//! Shows what the router knows about the pins of a net near a place: BOARD NET X Y RADIUS
use ecad_autoroute::{plane::{Islands, sheets}, route::Router, task::Task};
use ecad_board::Board;
use ecad_rules::Rules;
use ecad_shape::Places;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let board = Board::open(std::path::Path::new(&args[1])).unwrap();
    let n: Vec<f64> = args[3..].iter().map(|a| a.parse().unwrap()).collect();
    let places = Places::new(&board);
    let rules = Rules::load(&board, &places);
    let task = Task::new(&board, &rules, &places);
    let watch = Default::default();
    let router = Router::new(&task, task.grid_step(), &watch);
    let net = args[2].parse().ok().or(board.nets.iter().position(|n| *n == args[2]).map(|n| n as u32)).unwrap();
    println!("net {}", board.nets[net as usize]);
    let sheets = sheets(&task, &router.maps);
    // With the board's tracks as fixed things.
    let islands = Islands::find(&router.maps, net, &sheets[net as usize], None);
    println!("pieces {:?} kept {:?}", islands.sizes, islands.kept);
    let grid = &router.maps.grid;
    let place = ecad_geom::Vec2::new(n[0] * 1e6, n[1] * 1e6);
    for t in task.things.iter().filter(|t| t.net != net) {
        let far = t.solid.distance(place, n[2] * 1e6);
        if far < n[2] * 1e6 {
            println!("{:.3} mm to a thing of {:?} on {:b}, tracks {} vias {}: {:?}", far / 1e6, board.nets[t.net as usize], t.layers, t.stops_tracks, t.stops_vias, t.solid.parts.first());
        }
    }
    for &p in &task.nets[net as usize].pins {
        let pin = &task.pins[p as usize];
        let c = pin.center.scaled(1e-6);
        if (c.x - n[0]).hypot(c.y - n[1]) > n[2] {
            continue;
        }
        let mut at: Vec<_> = router.entries[p as usize].ports.iter().filter_map(|q| {
            let i = q.node as usize % grid.sheet;
            islands.at(q.node as usize / grid.sheet, i % grid.columns, i / grid.columns).map(|k| (q.node as usize / grid.sheet, k))
        }).collect();
        at.sort_unstable();
        at.dedup();
        let joined: Vec<u32> = islands.joined.iter().filter(|j| j.0 == p).map(|j| j.1).collect();
        println!("pin {p} at {:.3} {:.3} pad {} width {} layers {:b} group {} joints {:?}: lies on {at:?}, spokes to {joined:?}, {} ports", c.x, c.y, pin.is_pad, pin.width, pin.layers(), pin.group, pin.joints.iter().map(|j| (j.plane, j.layer, j.gap, j.spokes.len())).collect::<Vec<_>>(), router.entries[p as usize].ports.len());
    }
}
