use ecad_board::{Board, Layer};
use ecad_geom::{Nm, parse_mm};
use ecad_signal::{Known, Lines, Place, Stack};
use std::ops::RangeInclusive;
use std::path::Path;
use std::process::ExitCode;

const WIDTHS: RangeInclusive<Nm> = 60_000..=5_000_000;

pub fn run(board: &str, options: &[&str]) -> crate::Outcome {
    let gap = match options {
        [] => 150_000,
        ["--gap", mm] => parse_mm(mm).filter(|g| *g > 0).ok_or("expected a gap in millimetres")?,
        _ => return Err("expected --gap MM".into()),
    };
    let stack = Stack::of(&Board::open(Path::new(board))?);
    match stack.known {
        Known::Described => {}
        Known::Untouched => println!("Note: the board's stack looks like KiCad's first proposal, not like a real one."),
        Known::Assumed => println!("Note: the board does not say its stack. This is a usual one."),
    }
    for (i, c) in stack.copper.iter().enumerate() {
        println!("{:<8} {:.4} mm copper", c.layer.name(), c.thickness);
        if let Some(b) = stack.between.get(i) {
            let sheets: Vec<String> =
                b.sheets.iter().map(|s| format!("{:.4} mm, permittivity {}", s.height, s.permittivity)).collect();
            println!("         {}", sheets.join(" + "));
        }
    }
    println!("\nWidths in mm, with planes on the layers next to each, and pairs with {} mm between:", mm(Some(gap)));
    println!("{:<8} {:>8} {:>8} {:>8} {:>8}", "", "50 ohm", "85 pair", "90 pair", "100 pair");
    let lines = Lines::new(stack);
    let layers: Vec<Layer> = lines.stack.copper.iter().map(|c| c.layer).collect();
    for (i, &layer) in layers.iter().enumerate() {
        let front = i.checked_sub(1).map(|i| layers[i]);
        let place = Place { layer, front, back: layers.get(i + 1).copied(), beside: None };
        let single = mm(lines.width_for(&place, 50.0, WIDTHS));
        let [a, b, c] = [85.0, 90.0, 100.0].map(|ohms| mm(lines.pair_width_for(&place, ohms, gap, WIDTHS)));
        println!("{:<8} {single:>8} {a:>8} {b:>8} {c:>8}", layer.name());
    }
    Ok(ExitCode::SUCCESS)
}

fn mm(length: Option<Nm>) -> String {
    length.map_or("-".to_owned(), |l| format!("{:.3}", l as f64 * 1e-6))
}
