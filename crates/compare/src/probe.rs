//! Asks a KiCad with `crates/compare/kicad-probe.patch` for its answers, and counts which of ours
//! are the same.

use ecad_schematic::Design;
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

pub type Failure = Box<dyn Error + Send + Sync>;

#[derive(Default)]
pub struct Tally {
    same: usize,
    different: usize,
    samples: Vec<String>,
}

pub type Tallies = BTreeMap<String, Tally>;

/// How many differences are shown of each kind, for each file. `ECAD_SAMPLES` can ask for more.
static SAMPLES: LazyLock<usize> =
    LazyLock::new(|| std::env::var("ECAD_SAMPLES").ok().and_then(|n| n.parse().ok()).unwrap_or(4));

pub fn count(all: &mut Tallies, topic: impl Into<String>, ours: &str, theirs: &str, what: impl FnOnce() -> String) {
    let t = all.entry(topic.into()).or_default();
    if ours == theirs {
        t.same += 1;
        return;
    }
    t.different += 1;
    if t.samples.len() < *SAMPLES {
        t.samples.push(format!("{}\n        ours  {ours}\n        KiCad {theirs}", what()));
    }
}

/// Every board below `path`.
pub fn find(path: &Path, out: &mut Vec<PathBuf>) {
    let Ok(dir) = std::fs::read_dir(path) else { return out.push(path.to_owned()) };
    let mut entries: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    entries.sort();
    entries.iter().filter(|e| e.is_dir()).for_each(|e| find(e, out));
    out.extend(entries.into_iter().filter(|e| e.extension().is_some_and(|x| x == "kicad_pcb")));
}

pub fn run(files: &[PathBuf], compare: impl Fn(&Path) -> Result<Tallies, Failure> + Sync) -> ExitCode {
    let results: Vec<_> = files.par_iter().with_max_len(1).map(|f| (f, compare(f))).collect();
    let mut totals = Tallies::new();
    let mut good = 0;
    for (file, result) in &results {
        match result {
            Err(e) => println!("{}: {e}", file.display()),
            Ok(all) => {
                let wrong: usize = all.values().map(|t| t.different).sum();
                good += usize::from(wrong == 0);
                if wrong > 0 {
                    println!("{}: {wrong} answers differ", file.display());
                }
                for (topic, t) in all {
                    let total = totals.entry(topic.clone()).or_default();
                    total.same += t.same;
                    total.different += t.different;
                    if t.different > 0 {
                        println!("  {topic}: {} of {}", t.different, t.same + t.different);
                        t.samples.iter().for_each(|s| println!("    {s}"));
                    }
                }
            }
        }
    }
    println!("\n{:>9} {:>9}", "same", "different");
    for (topic, t) in &totals {
        println!("{:>9} {:>9}  {topic}", t.same, t.different);
    }
    println!("{good} of {} boards have the same answers", files.len());
    if good == files.len() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Copies all pages of the schematic of a board, if it has one.
fn copy_schematic(board: &Path, to: &Path) -> Result<bool, Failure> {
    let top = std::path::absolute(board.with_extension("kicad_sch"))?;
    let Ok(design) = Design::load(&top) else { return Ok(false) };
    for (page, _) in &design.pages {
        let below = page.strip_prefix(top.parent().unwrap_or(Path::new(""))).unwrap_or(page);
        let copy = to.join(below);
        std::fs::create_dir_all(copy.parent().unwrap_or(to))?;
        std::fs::copy(page, copy)?;
    }
    Ok(true)
}

/// What KiCad writes about a board. `probe` is the variable that tells it what to write, and
/// `inputs` are files it needs, by the variables that name them.
pub fn ask(file: &Path, saved: Option<&Path>, probe: &str, inputs: &[(&str, &str)]) -> Result<String, Failure> {
    let unique = file.to_string_lossy().bytes().fold(0u64, |h, b| h.wrapping_mul(31) + b as u64);
    let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let answers = saved.map(|dir| dir.join(format!("{stem}-{unique:x}.txt")));
    if let Some(text) = answers.as_ref().and_then(|p| std::fs::read(p).ok()) {
        return Ok(String::from_utf8_lossy(&text).into_owned());
    }
    // KiCad may write next to the board, so it gets a copy.
    let work = std::env::temp_dir().join(format!("ecad-probe-{}-{unique:x}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    for extension in ["kicad_pcb", "kicad_pro", "kicad_dru", "pro"] {
        let from = file.with_extension(extension);
        if from.exists() {
            std::fs::copy(&from, work.join(from.file_name().unwrap_or_default()))?;
        }
    }
    // The libraries stay where they are.
    if let Ok(table) = std::fs::read_to_string(file.with_file_name("fp-lib-table")) {
        let folder = std::path::absolute(file)?.parent().map_or(String::new(), |f| f.display().to_string());
        let table = table.replace("${KIPRJMOD}", &folder).replace("$(KIPRJMOD)", &folder);
        std::fs::write(work.join("fp-lib-table"), table)?;
    }
    // One of the answers is a whole board.
    let (name, last) = if probe == "ECAD_REFILL" { ("answers.kicad_pcb", ")\n") } else { ("answers.txt", "end\n") };
    let out = work.join(name);
    let mut command = crate::kicad();
    command.args(["pcb", "drc", "--severity-all", "--all-track-errors", "-o"]).arg(work.join("report.rpt"));
    if probe == "ECAD_DRC" && copy_schematic(file, &work)? {
        command.arg("--schematic-parity");
    }
    if probe == "ECAD_REFILL" {
        command.arg("--refill-zones");
    }
    command.arg(work.join(file.file_name().unwrap_or_default())).env(probe, &out);
    for (name, content) in inputs {
        if std::env::var_os(name).is_none() {
            let list = work.join(name);
            std::fs::write(&list, content)?;
            command.env(name, list);
        }
    }
    let output = command.output()?;
    let text = std::fs::read(&out);
    std::fs::remove_dir_all(&work)?;
    let text = String::from_utf8_lossy(&text.unwrap_or_default()).into_owned();
    if !text.ends_with(last) {
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(format!("KiCad gave no answers: {}", said.lines().last().unwrap_or("")).into());
    }
    if let Some(p) = answers {
        std::fs::create_dir_all(p.parent().unwrap_or(Path::new(".")))?;
        std::fs::write(p, &text)?;
    }
    Ok(text)
}
