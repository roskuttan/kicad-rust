//! Says how much of the tracks of others is at crystals, and how far pads are from the next way down to the
//! ground areas on other layers: `clear BOARD...`.

use ecad_autoroute::{quiet::length_inside, task::Task};
use ecad_board::Board;
use ecad_rules::Rules;
use ecad_shape::Places;

fn main() {
    for path in std::env::args().skip(1) {
        let board = Board::open(path.as_ref()).unwrap();
        let places = Places::new(&board);
        let task = Task::new(&board, &Rules::load(&board, &places), &places);
        println!("{path}: {} crystals", task.quiet.len());
        let mut sum = std::collections::BTreeMap::new();
        for t in &board.tracks {
            let long = length_inside(&task, t.net.0, t.start.vec(), t.end.vec()) / 1e6;
            if long > 0.05 {
                *sum.entry((&board.nets[t.net.0 as usize], t.layer.name())).or_insert(0.0) += long;
            }
        }
        let mut away: Vec<f64> = Vec::new();
        for (n, net) in task.nets.iter().enumerate().filter(|n| n.1.is_ground) {
            let layers = task.planes.iter().filter(|p| p.net == n as u32).fold(0, |all, p| all | p.layers);
            let holes: Vec<_> = board.vias.iter().filter(|v| v.net.0 == n as u32).map(|v| v.position.vec()).collect();
            let pads = board.footprints.iter().flat_map(|f| &f.pads).filter(|p| p.net.0 == n as u32 && p.drill.is_some());
            let holes: Vec<_> = holes.into_iter().chain(pads.map(|p| p.position.vec())).collect();
            let pins = net.pins.iter().map(|&p| &task.pins[p as usize]).filter(|p| p.is_pad && p.layers().count_ones() == 1 && layers & !p.layers() != 0);
            let far = |p: &ecad_autoroute::task::Pin| holes.iter().map(|&h| p.copper[0].1.distance(h, 1e9)).fold(1e9, f64::min) / 1e6;
            away.extend(pins.map(far));
        }
        away.sort_by(f64::total_cmp);
        let count = away.len();
        let (mean, most) = (away.iter().sum::<f64>() / count.max(1) as f64, away.last().unwrap_or(&0.0));
        println!("  {count} pads on ground, {mean:.1} mm from a way down, at most {most:.1}, {} more than 3", away.iter().filter(|a| **a > 3.0).count());
        sum.iter().for_each(|((net, layer), long)| println!("  {long:5.1} mm of {net} on {layer}"));
    }
}
