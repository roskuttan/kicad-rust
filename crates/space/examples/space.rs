//! Tells what boards look like in space: `cargo run --release -p ecad-space --example space -- BOARDS`

use ecad_compute::{Choice, Compute};
use ecad_library::Places;
use ecad_space::{Finder, Shelf, Space};
use std::path::Path;
use std::time::Instant;

fn main() {
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    for path in std::env::args().skip(1).map(std::path::PathBuf::from) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let Ok(text) = std::fs::read_to_string(&path) else {
            println!("{name}: cannot be read");
            continue;
        };
        let board = match ecad_board::Board::parse(text) {
            Ok(board) => board,
            Err(e) => {
                println!("{name}: {e}");
                continue;
            }
        };
        let mut finder = Finder::new(Places::of_user(path.parent().unwrap_or(Path::new("."))));
        let start = Instant::now();
        let space = Space::new(&board, &mut finder);
        let built = ms(start);
        let start = Instant::now();
        let compute = Compute::new(Choice::default());
        let mut shelf = Shelf::new(std::env::var_os("ECAD_MODELS").map(Into::into), compute, || {});
        shelf.fetch(&board, &space);
        shelf.finish();
        let b = &space.body;
        println!(
            "{name}: {built:.1} ms, {:.1} x {:.1} mm{}, {} holes ({} on an edge), {} wall \
             triangles, {} parts without a model, {} with one, read in {:.0} ms",
            b.bounds[1][0] - b.bounds[0][0],
            b.bounds[1][1] - b.bounds[0][1],
            if b.has_outline { "" } else { " without an outline" },
            b.holes.len(),
            b.holes.iter().filter(|h| h.in_outline).count(),
            b.walls.triangles.len() + b.plating.triangles.len(),
            space.parts.iter().filter(|p| p.source.is_none()).count(),
            space.parts.iter().filter(|p| p.source.is_some()).count(),
            ms(start),
        );
        if std::env::var_os("ECAD_MISSING").is_some() {
            space.missing.iter().for_each(|m| println!("  missing {m}"));
            shelf.problems.iter().for_each(|(s, p)| println!("  {s:?}: {p}"));
        }
    }
}
