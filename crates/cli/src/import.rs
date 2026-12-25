use crate::Outcome;
use ecad_formats::Goal;
use ecad_migrate::{Plan, place_for};
use ecad_parts::Store;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Makes a project of a design from another program, or of all designs in a folder or a zip.
pub fn run(words: &[&str]) -> Outcome {
    let (mut files, mut parts, mut with_parts) = (Vec::new(), None, true);
    let mut words = words.iter();
    while let Some(&word) = words.next() {
        match word {
            "--no-parts" => with_parts = false,
            "--parts-to" => parts = Some(words.next().ok_or("--parts-to needs a folder")?),
            w if w.starts_with("--") => return Err(format!("unknown option {w}").into()),
            w => files.push(w),
        }
    }
    let (file, folder) = match files[..] {
        [file] => (file, None),
        [file, folder] => (file, Some(folder)),
        _ => return Err("what is to be imported? A file, a folder or a zip".into()),
    };
    let path = Path::new(file);
    let is_zip = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if path.is_dir() || (is_zip && !ecad_formats::is_design(path)) {
        let store = match parts {
            _ if !with_parts => None,
            Some(folder) => Some(Store::at(std::path::absolute(folder)?)),
            None => {
                Some(Store::of_user().ok_or("no folder for own parts is known: use --parts-to")?)
            }
        };
        return all(path, folder, store.as_ref());
    }
    let goal = match folder {
        Some(f) => Goal::Folder(Path::new(f)),
        None => Goal::Beside(None),
    };
    let Some(done) = ecad_formats::import(path, goal)? else {
        if ecad_formats::read_library(file, &std::fs::read(file)?).is_some() {
            return Err(format!("{file} is a library of parts: add it with ecad parts add").into());
        }
        return Err(format!("{file} is not a design of a program we know").into());
    };
    println!("{} design in {}", done.source, done.project.display());
    print!("{}", done.report);
    Ok(ExitCode::SUCCESS)
}

fn all(source: &Path, folder: Option<&str>, store: Option<&Store>) -> Outcome {
    let plan = Plan::look(source, &|_| true)?;
    if plan.is_empty() {
        let own = if !plan.own.is_empty() { ". Those of KiCad open as they are" } else { "" };
        let others: Vec<_> = plan.others.keys().copied().collect();
        let others = match others[..] {
            [] => String::new(),
            _ => format!(", but files of {}, which cannot be read yet", others.join(", ")),
        };
        let source = source.display();
        return Err(
            format!("{source} has no designs or libraries to bring over{others}{own}").into()
        );
    }
    let folder = folder.map_or_else(|| place_for(source, None), PathBuf::from);
    let is_terminal = std::io::stderr().is_terminal();
    let shown = AtomicUsize::new(0);
    let done = plan.run(&folder, store, &|p| {
        if is_terminal && shown.fetch_max(p.done, Ordering::Relaxed) < p.done {
            // Over the line before.
            eprint!("\r\x1b[K{} of {}: {}", p.done, p.total, p.last);
            let _ = std::io::stderr().flush();
        }
        true
    })?;
    if is_terminal {
        eprintln!("\r\x1b[K");
    }
    println!("{}\n", folder.display());
    print!("{done:.8}");
    let is_whole = done.designs.iter().all(|(_, d)| d.is_ok()) && done.library_error.is_none();
    Ok(if is_whole { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
