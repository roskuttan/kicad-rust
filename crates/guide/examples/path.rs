//! Prints how far projects are: `path FILE.kicad_sch|FILE.kicad_pcb...`

use ecad_board::Board;
use ecad_guide::Path;
use ecad_schematic::{Design, Nets};
use std::time::Instant;

fn main() {
    for file in std::env::args().skip(1).map(std::path::PathBuf::from) {
        let design = Design::load(&file.with_extension("kicad_sch")).ok();
        let nets = design.as_ref().map(Nets::new);
        let board = Board::open(&file.with_extension("kicad_pcb")).ok();
        let from = Instant::now();
        let path = Path::of(design.as_ref().zip(nets.as_ref()), board.as_ref());
        println!("{}  {:.1?}", file.display(), from.elapsed());
        for s in &path.steps {
            let (stage, state) = (s.stage.name(), format!("{:?}", s.state));
            println!("  {stage:<10} {state:<8} {:>5} of {:<5} {}", s.done, s.total, s.note());
            for t in s.tips.iter().take(6) {
                println!("      {:?} {}: {}", t.level, t.key, t.title);
            }
        }
        if let Some(n) = path.next() {
            println!("  next: {} ({:?})", n.title, n.act);
        }
    }
}
