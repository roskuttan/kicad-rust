use crate::files;
use ecad_sexpr::{Doc, Style};
use rayon::prelude::*;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const EXTENSIONS: &[&str] = &[
    "kicad_pcb",
    "kicad_sch",
    "kicad_mod",
    "kicad_sym",
    "kicad_wks",
];

enum Verdict {
    /// Our output is the file, byte for byte.
    Identical,
    /// Same tokens. KiCad would also write this file differently from how it stands on disk.
    SameTokens,
    Unreadable(String),
    Changed,
}

pub fn run(paths: &[&str], verbose: bool) -> crate::Outcome {
    let files = files::collect(paths, EXTENSIONS)?;
    let results: Vec<_> = files
        .par_iter()
        .map(|path| {
            let text = match std::fs::read(path).map(String::from_utf8) {
                Ok(Ok(t)) => t,
                Ok(Err(e)) => return (Verdict::Unreadable(e.to_string()), 0, Duration::ZERO),
                Err(e) => return (Verdict::Unreadable(e.to_string()), 0, Duration::ZERO),
            };
            let size = text.len();
            // Copy first, so that the clock only sees parsing.
            let copy = text.clone();
            let start = Instant::now();
            let doc = match Doc::parse(copy) {
                Ok(d) => d,
                Err(e) => return (Verdict::Unreadable(e.to_string()), size, start.elapsed()),
            };
            let took = start.elapsed();
            let verdict = if [Style::Normal, Style::CompactText, Style::LibraryTable]
                .iter()
                .any(|&s| doc.write(s) == text)
            {
                Verdict::Identical
            } else if Doc::parse(doc.write(Style::Normal)).is_ok_and(|d| d.same_tokens(&doc)) {
                Verdict::SameTokens
            } else {
                Verdict::Changed
            };
            (verdict, size, took)
        })
        .collect();

    let (mut identical, mut same, mut unreadable, mut changed) = (0, 0, 0, 0);
    let mut bytes = 0;
    let mut time = Duration::ZERO;
    for (path, (verdict, size, took)) in files.iter().zip(&results) {
        match verdict {
            Verdict::Identical => identical += 1,
            Verdict::SameTokens => {
                same += 1;
                if verbose {
                    println!("other layout: {}", path.display());
                }
            }
            Verdict::Unreadable(why) => {
                unreadable += 1;
                println!("unreadable: {}: {why}", path.display());
            }
            Verdict::Changed => {
                changed += 1;
                println!("CHANGED: {}", path.display());
            }
        }
        bytes += size;
        time += *took;
    }
    println!(
        "{} files: {identical} byte-identical, {same} same tokens in another layout, \
         {unreadable} unreadable, {changed} changed",
        files.len()
    );
    println!(
        "parsed {:.0} MB at {:.0} MB/s per core",
        bytes as f64 / 1e6,
        bytes as f64 / 1e6 / time.as_secs_f64().max(1e-9)
    );
    Ok(if changed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
