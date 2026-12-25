use crate::Outcome;
use ecad_board::Board;
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

/// `ecad script BOARD SCRIPT [-o FILE] [--try]`
pub fn run(board: &str, script: &str, mut options: &[&str]) -> Outcome {
    let (mut out, mut only_try) = (board, false);
    loop {
        options = match options {
            [] => break,
            ["-o", file, rest @ ..] => {
                out = file;
                rest
            }
            ["--try", rest @ ..] => {
                only_try = true;
                rest
            }
            [other, ..] => return Err(format!("unknown option '{other}'").into()),
        };
    }
    let script = match script {
        "-" => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            s
        }
        file => std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?,
    };
    let mut b = Board::open(Path::new(board)).map_err(|e| format!("{board}: {e}"))?;
    let answer = ecad_script::run(&mut b, &script, &[]);
    print!("{}", answer.text);
    let must_write = answer.changed || (answer.ok && out != board);
    if must_write && !only_try {
        std::fs::write(out, b.doc.write(Default::default()))?;
        eprintln!("saved {out}");
    }
    Ok(if answer.ok { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
