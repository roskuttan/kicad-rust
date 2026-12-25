use crate::Outcome;
use ecad_board::Board;
use ecad_schematic::Design;
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

/// `ecad script FILE SCRIPT [-o FILE] [--try]`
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
    if board.ends_with(".kicad_sch") {
        if out != board {
            return Err("a schematic can have several files, so -o is only for boards".into());
        }
        return on_sheets(board, &script, only_try);
    }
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

fn on_sheets(top: &str, script: &str, only_try: bool) -> Outcome {
    let mut design = crate::convert::load_to_change(Path::new(top))?;
    let texts = |d: &Design| -> Vec<String> {
        d.pages.iter().map(|(_, p)| p.doc.write(Default::default())).collect()
    };
    let before = texts(&design);
    let answer = ecad_script::run_on_sheets(&mut design, script, 0, &[]);
    print!("{}", answer.text);
    if answer.changed && !only_try {
        for (i, new) in texts(&design).iter().enumerate() {
            if before.get(i) != Some(new) {
                let path = &design.pages[i].0;
                std::fs::write(path, new)?;
                eprintln!("saved {}", path.display());
            }
        }
    }
    Ok(if answer.ok { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
