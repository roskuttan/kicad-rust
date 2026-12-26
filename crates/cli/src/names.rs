use ecad_board::Board;
use ecad_guide::{Change, Level, Tip};
use ecad_roles::Roles;
use std::path::Path;
use std::process::ExitCode;

/// `ecad names BOARD [--fix] [-o FILE]`: names and marks on the board that mislead.
pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let (mut fixes, mut out) = (false, path);
    let mut options = options.iter();
    while let Some(o) = options.next() {
        match *o {
            "--fix" => fixes = true,
            "-o" => out = options.next().ok_or("expected a file after -o")?,
            _ => return Err(format!("unknown option {o}").into()),
        }
    }
    let mut board = Board::open(Path::new(path))?;
    let mut tips = find(&board);
    let count = tips.len();
    if fixes {
        for tip in &tips {
            let Some(Change::Board(change)) = tip.fix.as_ref().map(|f| &f.change) else { continue };
            board.edit("Correct printed names", |e| change(e))?;
            println!("{}: {}", tip.title, tip.fix.as_ref().map_or("", |f| &f.label));
        }
        std::fs::write(out, board.doc.write(Default::default()))?;
        println!("wrote {out}");
        tips = find(&board);
    }
    tell(&tips);
    match (count, tips.len()) {
        (_, 0) => eprintln!("All printed names are right"),
        (_, left) if fixes => eprintln!("{left} things are left for you"),
        (_, left) => eprintln!("{left} things; --fix corrects those with an answer in brackets"),
    }
    Ok(if tips.iter().any(|t| t.level == Level::Problem) { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

pub fn find(board: &Board) -> Vec<Tip> {
    ecad_advice::names(board, &Roles::of(board))
}

pub fn tell(tips: &[Tip]) {
    for tip in tips {
        let level = if tip.level == Level::Problem { "error" } else { "warning" };
        let fix = tip.fix.as_ref().map_or(String::new(), |f| format!(" [{}]", f.label));
        println!("{level}: {}{fix}\n    {}", tip.title, tip.says);
    }
}
