//! Compares the edge of boards with what is read from drawings that KiCad made of it with
//! `kicad-cli pcb export dxf --layers Edge.Cuts`: `outlines FOLDER`, where `x.dxf` is of
//! `x.kicad_pcb`.

use ecad_board::Board;
use ecad_outline::Plan;
use ecad_poly::PolySet;
use ecad_shape::closed::board_area;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::args().nth(1).ok_or("outlines FOLDER")?;
    let mut files: Vec<_> = std::fs::read_dir(folder)?.map(|e| e.map(|e| e.path())).collect::<Result<_, _>>()?;
    files.retain(|f| f.extension().is_some_and(|e| e == "dxf"));
    files.sort();
    for file in files {
        let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let plan = match Plan::read(&std::fs::read(&file)?) {
            Ok(plan) => plan,
            Err(why) => {
                println!("{name}: {why}");
                continue;
            }
        };
        let board = Board::parse(&std::fs::read_to_string(file.with_extension("kicad_pcb"))?)?;
        let own = board_area(&board, 5_000);
        let mut read = PolySet::new();
        let paths = plan.paths()?;
        for (i, path) in paths.iter().enumerate() {
            let ring = PolySet::from(path.ring());
            if i == 0 { read = ring } else { read.subtract(&ring) }
        }
        let (a, b) = (own.area.bounds(), read.bounds());
        read.shift(a.min - b.min);
        let (size, pieces) = (own.area.area().abs() / 1e12, paths.iter().map(|p| p.0.len()).sum::<usize>());
        read.xor(&own.area);
        let d = &plan.drawing;
        println!(
            "{name}: {size:.1} mm², off by {:.3} mm², {} holes, {pieces} pieces, {} open, {} mended, unit {} mm{}",
            read.area().abs() / 1e12,
            plan.holes.len(),
            d.open,
            d.mended,
            d.unit,
            if own.is_good { "" } else { ", not closed on the board either" },
        );
    }
    Ok(())
}
