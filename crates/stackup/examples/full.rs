//! How full finished boards are, to compare with what the estimate for the number of layers says.
//!
//!     full BOARD...

use ecad_board::{Board, Layer};
use ecad_geom::MM;
use ecad_roles::{Drawn, NetKind, Roles};
use ecad_shape::closed::board_area;
use ecad_stackup::Needs;
use std::error::Error;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    println!("{:28} layers  cm² signals fast supply ground pads%F pads%B  mm/mm² estimate", "board");
    for path in std::env::args().skip(1) {
        let board = Board::open(Path::new(&path))?;
        let roles = Roles::with_hints(&board, &Drawn::default());
        let mm = f64::from(MM);
        let area = board_area(&board, MM / 10).area.area() / (mm * mm);
        let count = |kind: NetKind| -> usize {
            let nets = roles.nets.iter().filter(|n| n.kind == kind);
            nets.map(|n| n.pads.len().saturating_sub(1)).sum()
        };
        let covered = |side: Layer| {
            let pads = board.footprints.iter().flat_map(|f| &f.pads).filter(|p| p.layers.contains(side));
            let sizes = pads.map(|p| p.stack.on(side).size);
            sizes.map(|s| (s.x as f64 / mm + 0.3) * (s.y as f64 / mm + 0.3)).sum::<f64>() / area * 100.0
        };
        let tracks: f64 = board.tracks.iter().map(|t| t.start.distance(t.end) / mm).sum();
        let copper = board.layers.iter().filter(|l| l.layer.is_copper()).count();
        let needs = Needs::of(&board, &roles);
        let room = needs.room;
        let filled = [2, 4, 6, 8, 10, 12].map(|n| format!("{:.2}", room.filled(n))).join(" ");
        println!(
            "{:28} {copper:6} {:5.0} {:7} {:4} {:6} {:6} {:6.0} {:6.0} {:7.2} {:.2} {:.2} [{filled}] {}: {}",
            Path::new(&path).file_stem().unwrap_or_default().to_string_lossy(),
            area / 100.0,
            count(NetKind::Signal),
            room.fast,
            count(NetKind::Supply),
            count(NetKind::Ground),
            covered(Layer::F_CU),
            covered(Layer::B_CU),
            tracks / area,
            room.pitch,
            room.via,
            needs.layers(),
            needs.all.first().map_or("", |n| &n.why),
        );
    }
    Ok(())
}
