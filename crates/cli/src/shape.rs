use ecad_board::Board;
use ecad_geom::{MM, Pt, format_mm, pt};
use ecad_outline::{Form, find, put, room};
use std::path::Path;
use std::process::ExitCode;

/// `ecad shape BOARD [SHAPE] [-o FILE]`: which shape a board has, or another one for it.
pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let (mut words, mut out) = (Vec::new(), path);
    let mut options = options.iter();
    while let Some(o) = options.next() {
        match *o {
            "-o" => out = options.next().ok_or("expected a file after -o")?,
            word => words.push(word),
        }
    }
    let mut board = Board::open(Path::new(path))?;
    if words.is_empty() {
        tell(&board);
        return Ok(ExitCode::SUCCESS);
    }
    let form: Form = words.join(" ").parse()?;
    let lost = draw(&mut board, &form)?;
    if lost > 0 {
        println!("{lost} drawings on the edge were outside of it and are gone");
    }
    std::fs::write(out, board.doc.write(Default::default()))?;
    tell(&board);
    println!("wrote {out}");
    Ok(ExitCode::SUCCESS)
}

/// Gives a board another shape, where the old one was. Gives how many cut-outs did not fit.
pub fn draw(board: &mut Board, form: &Form) -> Result<usize, ecad_board::EditError> {
    let old = find(board);
    let center = old.as_ref().map_or_else(|| middle_of(board), |o| o.center());
    let paths = form.paths(center);
    Ok(board.edit("Change the shape of the board", |e| put(e, old.as_ref(), &paths))?.1)
}

/// Where the parts are, or else the middle of the page.
fn middle_of(board: &Board) -> Pt {
    let r = ecad_geom::Rect::of(board.footprints.iter().map(|f| f.transform.translate));
    if r.is_empty() {
        return pt(148 * MM, 105 * MM);
    }
    let round = |a: i32, b: i32| (a / 2 + b / 2) / MM * MM;
    pt(round(r.min.x, r.max.x), round(r.min.y, r.max.y))
}

fn tell(board: &Board) {
    let Some(found) = find(board) else { return println!("The board has no edge yet") };
    let (w, h) = found.bounds.size();
    let mm = |v: i64| format_mm(((v + 5_000) / 10_000 * 10_000) as i32);
    let area = match found.form {
        Some(form) => {
            println!("{form}");
            let sizes = form.sizes().into_iter().filter(|s| s.1 > 0);
            sizes.for_each(|(name, v)| println!("  {name}: {} mm", format_mm(v)));
            form.area()
        }
        None => {
            println!("a shape of its own, {} x {} mm", mm(w), mm(h));
            ecad_shape::closed::board_area(board, 5_000).area.area().abs() / 1e12
        }
    };
    let need = room(board);
    if need > 0.0 {
        println!("  {:.1} cm², and its parts need about {:.1}", area / 100.0, need / 100.0);
    }
}
