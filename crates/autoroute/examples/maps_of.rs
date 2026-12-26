//! Shows the maps that a board needs, and how much room they take.

use ecad_autoroute::{grid::Maps, task::Task};
use ecad_board::Board;
use ecad_rules::Rules;
use ecad_shape::Places;

fn main() {
    for path in std::env::args().skip(1) {
        let board = Board::open(path.as_ref()).unwrap();
        let places = Places::new(&board);
        let task = Task::new(&board, &Rules::load(&board, &places), &places);
        let step = task.grid_step();
        let maps = Maps::new(&task, step, None);
        let g = &maps.grid;
        println!("{path}: step {:.4} mm, {} x {} points on {} layers, {} maps of tracks and {} of vias", step / 1e6, g.columns, g.rows, g.layers, maps.tracks.len(), maps.vias.len());
        for (i, m) in maps.tracks.iter().enumerate() {
            let nets = maps.of_net.iter().zip(&task.nets).filter(|(of, n)| n.pins.len() > 1 && [of.0, of.1].contains(&(i as u16))).count();
            let widths: Vec<f64> = m.half.iter().map(|h| 2.0 * h / 1e6).collect();
            println!("  {} floor {:?}, {nets} nets: {widths:?}", task.classes[m.class].name, m.floor);
        }
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        status.lines().filter(|l| l.starts_with("VmHWM") || l.starts_with("VmRSS")).for_each(|l| println!("  {l}"));
    }
}
