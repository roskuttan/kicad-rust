//! Compares the netlists that schematics make for a simulation with those KiCad writes.
//!
//! `ecad-compare --spice FOLDER...` takes the same schematics as `--nets`. With `--saved`, it
//! reads the `.cir` files next to the schematics instead of running KiCad.
//!
//! Parts without a model are left out of ours, while KiCad writes lines that no simulator reads.
//! Libraries are compared by the names of their files.

use ecad_schematic::{Design, Nets};
use ecad_simulate::{Circuit, Sources};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

struct Outcome {
    lines: usize,
    differences: Vec<String>,
    /// What we tell about the schematic.
    problems: Vec<String>,
}

type Compared = Result<Option<Outcome>, Box<dyn Error + Send + Sync>>;

pub fn run(files: &[PathBuf], newest: u32, saved: bool) -> ExitCode {
    let compared = files.par_iter().with_max_len(1).map(|f| (f, compare(f, newest, saved)));
    let results: Vec<(&PathBuf, Compared)> = compared.collect();
    let (mut checked, mut same, mut lines) = (0, 0, 0);
    for (file, result) in &results {
        let outcome = match result {
            Ok(Some(outcome)) => outcome,
            Ok(None) => continue,
            Err(e) => {
                println!("{}: {e}", file.display());
                continue;
            }
        };
        checked += 1;
        lines += outcome.lines;
        let all = &outcome.differences;
        same += usize::from(all.is_empty());
        if !all.is_empty() || !outcome.problems.is_empty() {
            println!("{}: {} lines differ", file.display(), all.len());
        }
        all.iter().take(12).for_each(|line| println!("    {line}"));
        outcome.problems.iter().take(12).for_each(|text| println!("    note: {text}"));
    }
    println!("{checked} schematics with {lines} lines, {same} are the same");
    if same == checked { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn compare(file: &Path, newest: u32, saved: bool) -> Compared {
    let netlist = file.with_extension("cir");
    if saved && !netlist.exists() {
        return Ok(None);
    }
    let design = Design::load(file)?;
    if design.pages.iter().any(|(_, p)| p.version > newest) {
        return Ok(None);
    }
    let circuit = Circuit::new(&design, &Nets::new(&design), &Sources::of(&design));
    let format = "spice";
    let theirs = if saved { std::fs::read(netlist)? } else { crate::nets::export(file, format)? };
    let (ours, theirs) = (lines(&circuit.to_spice()), lines(&String::from_utf8_lossy(&theirs)));
    let mut count: BTreeMap<&str, i32> = BTreeMap::new();
    theirs.iter().for_each(|line| *count.entry(line).or_default() += 1);
    ours.iter().for_each(|line| *count.entry(line).or_default() -= 1);
    let differences = count.iter().filter(|(_, n)| **n != 0).map(|(line, n)| {
        let who = if *n > 0 { "only KiCad:" } else { "only ours: " };
        let text: String = line.chars().take(200).collect();
        format!("{who} {text}")
    });
    let mut differences: Vec<String> = differences.collect();
    // What belongs to the same part should be together.
    let order = |line: &str| line.split_whitespace().nth(2).unwrap_or("").to_owned();
    differences.sort_by_key(|line| order(line));
    let problems = circuit.problems.into_iter().map(|p| p.text).collect();
    Ok(Some(Outcome { lines: theirs.len(), differences, problems }))
}

/// The lines of a netlist, whole and with single spaces.
fn lines(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for line in text.lines() {
        let words = |line: &str| line.split_whitespace().collect::<Vec<_>>().join(" ");
        match (line.strip_prefix('+'), all.last_mut()) {
            (Some(rest), Some(last)) => *last += &format!(" {}", words(rest)),
            _ if line.starts_with(".include") => {
                let file = line.trim_end_matches('"').rsplit(['/', '"']).next().unwrap_or("");
                all.push(format!(".include {file}"));
            }
            _ => all.push(words(line)),
        }
    }
    let name = |line: &String| Some(line.strip_prefix(".model ")?.split(' ').next()?.to_owned());
    let models: HashSet<String> = all.iter().filter_map(name).collect();
    let has_model = |line: &String| {
        let last = line.rsplit(' ').next().unwrap_or("");
        !last.starts_with("__") || models.contains(last) || line.starts_with('.')
    };
    all.retain(|line| !line.is_empty() && has_model(line));
    // SPICE does not tell capitals from small letters.
    all.into_iter().map(|line| line.to_lowercase()).collect()
}
