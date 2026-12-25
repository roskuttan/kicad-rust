//! Writes fabrication files twice, once with our own code and once with KiCad's command line tool,
//! and compares them line by line. Only the names of the programs and the dates may differ.
//!
//! `cargo run --release -p ecad-fab --example compare -- --cache DIR [-v] [--only WORD] [--write DIR] BOARD...`
//!
//! `KICAD_CLI` names the tool, `kicad-cli` by default. What it wrote is kept in the cache, so the
//! second run takes seconds. `--write` keeps our own files as well.

use ecad_board::Board;
use ecad_fab::*;
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

type Failure = Box<dyn Error + Send + Sync>;
type Ours = fn(&Job) -> Vec<File>;

/// A set of files: its name, KiCad's options, and our way to write the same.
struct Case {
    name: &'static str,
    args: &'static [&'static str],
    ours: Ours,
}

const CASES: &[Case] = &[
    Case {
        name: "drill",
        args: &["drill", "--generate-report"],
        ours: |job| {
            let mut files = excellon(job, &ExcellonOptions::default());
            files.push(report(job, ".drl", true));
            files
        },
    },
    Case {
        name: "drill-separate",
        args: &[
            "drill",
            "--generate-report",
            "--excellon-separate-th",
            "--excellon-oval-format=route",
            "--drill-origin=plot",
            "--excellon-units=in",
            "--excellon-zeros-format=suppressleading",
        ],
        ours: |job| {
            let options = ExcellonOptions {
                origin: origin(job.board),
                inches: true,
                zeros: Zeros::SuppressLeading,
                separate_bare: true,
                route_slots: true,
                ..Default::default()
            };
            let mut files = excellon(job, &options);
            files.push(report(job, ".drl", false));
            files
        },
    },
    Case {
        name: "drill-trailing",
        args: &[
            "drill",
            "--excellon-zeros-format=suppresstrailing",
            "--excellon-mirror-y",
            "--excellon-min-header",
        ],
        ours: |job| {
            let options = ExcellonOptions {
                zeros: Zeros::SuppressTrailing,
                mirror_y: true,
                short_header: true,
                ..Default::default()
            };
            excellon(job, &options)
        },
    },
    Case {
        name: "drill-gerber",
        args: &[
            "drill",
            "--format=gerber",
            "--drill-origin=plot",
            "--generate-report",
            "--generate-tenting",
        ],
        ours: |job| {
            let options = GerberDrillOptions { origin: origin(job.board), tenting: true };
            let mut files = gerber_drills(job, &options);
            files.push(report(job, "-drl.gbr", false));
            files
        },
    },
    Case {
        name: "pos",
        args: &["pos", "--units=in"],
        ours: |job| {
            let options = PlaceOptions { inches: true, ..Default::default() };
            vec![File { name: format!("{}.pos", job.name), ..place(job, &options) }]
        },
    },
    Case {
        name: "pos-csv",
        args: &[
            "pos",
            "--units=mm",
            "--format=csv",
            "--bottom-negate-x",
            "--use-drill-file-origin",
            "--exclude-dnp",
        ],
        ours: |job| {
            let options = PlaceOptions {
                origin: origin(job.board),
                csv: true,
                negate_back_x: true,
                skip_dnp: true,
                ..Default::default()
            };
            vec![File { name: format!("{}.csv", job.name), ..place(job, &options) }]
        },
    },
    Case {
        name: "place-gerber-front",
        args: &["pos", "--format=gerber", "--side=front"],
        ours: |job| {
            gerber_places(job, &GerberPlaceOptions::default()).into_iter().take(1).collect()
        },
    },
    Case {
        name: "place-gerber-back",
        args: &[
            "pos",
            "--format=gerber",
            "--side=back",
            "--gerber-board-edge",
            "--exclude-dnp",
            "--exclude-bom",
        ],
        ours: |job| {
            let options = GerberPlaceOptions { edge: true, skip_dnp: true, skip_unlisted: true };
            gerber_places(job, &options).into_iter().skip(1).collect()
        },
    },
    Case {
        name: "tester",
        args: &["ipcd356"],
        ours: |job| vec![test_points(job, origin(job.board))],
    },
    Case {
        name: "gerbers",
        args: &["gerbers"],
        ours: |job| gerbers(job, &GerberOptions::default()),
    },
    Case {
        name: "gerbers-dnp",
        args: &["gerbers", "--sdnp", "--cdnp", "--use-drill-file-origin"],
        ours: |job| {
            let origin = origin(job.board);
            let dnp = GerberOptions { origin, sketch_dnp: true, cross_out_dnp: true, only: None };
            gerbers(job, &dnp)
        },
    },
    Case {
        name: "gerbers-to-make",
        args: &["gerbers", "--layers=*.Cu,*.Mask,*.Paste,*.Silkscreen,Edge.Cuts"],
        ours: |job| gerbers(job, &GerberOptions::to_make()),
    },
];

fn main() -> ExitCode {
    let (mut cache, mut write, mut only, mut verbose) = (None, None, String::new(), false);
    let mut boards = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cache" => cache = args.next().map(PathBuf::from),
            "--write" => write = args.next().map(PathBuf::from),
            "--only" => only = args.next().unwrap_or_default(),
            "-v" => verbose = true,
            _ => find(Path::new(&a), &mut boards),
        }
    }
    let (Some(cache), false) = (cache, boards.is_empty()) else {
        eprintln!("usage: compare --cache DIR [-v] [--only WORD] BOARD...");
        return ExitCode::from(2);
    };
    let results: Vec<_> = boards
        .par_iter()
        .with_max_len(1)
        .map(|b| (b, compare(b, &cache, write.as_deref(), &only)))
        .collect();
    let mut totals: BTreeMap<&str, (usize, usize, usize)> = BTreeMap::new();
    let mut failed = 0;
    for (board, result) in &results {
        match result {
            Ok(files) => {
                for (case, name, difference) in files {
                    let t = totals.entry(case).or_default();
                    t.1 += 1;
                    match difference {
                        Difference::None => t.0 += 1,
                        Difference::Rounding => {
                            t.0 += 1;
                            t.2 += 1;
                        }
                        Difference::Some(d) if verbose => println!("{case}: {name}\n{d}"),
                        Difference::Some(d) => {
                            println!("{case}: {name}: {}", d.lines().next().unwrap_or(""))
                        }
                    }
                }
            }
            Err(e) => {
                failed += 1;
                println!("{}: {e}", board.display());
            }
        }
    }
    for (case, (same, all, rounded)) in &totals {
        println!("{case:<16} {same} of {all} files the same, {rounded} of them but for rounding");
    }
    println!("{} boards, {failed} not compared", boards.len());
    let good = totals.values().all(|(same, all, _)| same == all);
    if good { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// `path` itself, or every board below it.
fn find(path: &Path, out: &mut Vec<PathBuf>) {
    let Ok(dir) = std::fs::read_dir(path) else {
        return out.push(path.to_owned());
    };
    let mut entries: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    entries.sort();
    for e in entries {
        if e.is_dir() || e.extension().is_some_and(|x| x == "kicad_pcb") {
            find(&e, out);
        }
    }
}

type Compared = Vec<(&'static str, String, Difference)>;

enum Difference {
    None,
    /// No number is further off than `ROUNDING`.
    Rounding,
    Some(String),
}

/// In nanometres, for whole numbers.
const ROUNDING: i64 = 3;

fn compare(
    path: &Path,
    cache: &Path,
    write: Option<&Path>,
    only: &str,
) -> Result<Compared, Failure> {
    let mut board = Board::open(path)?;
    // KiCad does so when it opens a board.
    ecad_connect::settle_nets(&mut board);
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let job = Job { board: &board, name: &name, stamp: &Stamp::now() };
    let unique = path.to_string_lossy().bytes().fold(0u64, |h, b| h.wrapping_mul(31) + b as u64);
    let mut out = Vec::new();
    for case in CASES.iter().filter(|c| c.name.contains(only)) {
        let own = Path::new(&format!("{name}-{unique:x}")).join(case.name);
        let dir = cache.join(&own);
        if !dir.exists() {
            export(path, case, &dir)?;
        }
        let mut theirs = BTreeMap::new();
        for file in std::fs::read_dir(&dir)?.flatten() {
            let text = String::from_utf8_lossy(&std::fs::read(file.path())?).into_owned();
            // KiCad writes a comma where the format wants a dot.
            let text = text.replace("%TF,FileFunction", "%TF.FileFunction");
            // In position files it escapes names twice.
            let text = text.replace("\\u005Cu", "\\u");
            theirs.insert(file.file_name().to_string_lossy().into_owned(), text);
        }
        if theirs.is_empty() {
            return Err("KiCad cannot read this board".into());
        }
        for File { name, text } in (case.ours)(&job) {
            if let Some(dir) = write {
                let dir = dir.join(&own);
                std::fs::create_dir_all(&dir)?;
                std::fs::write(dir.join(&name), &text)?;
            }
            let difference = match theirs.remove(&name) {
                Some(theirs) => difference(&text, &theirs),
                None => Difference::Some("only we wrote this file".to_owned()),
            };
            out.push((case.name, name, difference));
        }
        for name in theirs.into_keys() {
            out.push((case.name, name, Difference::Some("only KiCad wrote this file".to_owned())));
        }
    }
    Ok(out)
}

/// Lets KiCad write its files into `dir`, which stays empty if it cannot.
fn export(path: &Path, case: &Case, dir: &Path) -> Result<(), Failure> {
    // KiCad writes settings next to the board, so it gets a copy.
    let work = dir.with_extension("work");
    let files = dir.with_extension("files");
    std::fs::create_dir_all(&work)?;
    std::fs::create_dir_all(&files)?;
    for extension in ["kicad_pcb", "kicad_pro", "kicad_dru"] {
        let from = path.with_extension(extension);
        if from.exists() {
            std::fs::copy(&from, work.join(from.file_name().unwrap_or_default()))?;
        }
    }
    let tool = std::env::var("KICAD_CLI").unwrap_or("kicad-cli".into());
    let board = work.join(path.file_name().unwrap_or_default());
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    // A folder for most, a base name for position files.
    let target = match case.args[0] {
        "pos" => {
            let end = match case.name {
                "pos-csv" => ".csv",
                "place-gerber-front" => "-pnp_top.gbr",
                "place-gerber-back" => "-pnp_bottom.gbr",
                _ => ".pos",
            };
            files.join(format!("{name}{end}"))
        }
        "ipcd356" => files.join(format!("{name}.d356")),
        _ => files.join(""),
    };
    let mut command = Command::new(tool);
    command.args(["pcb", "export"]).args(case.args).arg("-o").arg(&target).arg(&board);
    command.output()?;
    std::fs::remove_dir_all(&work)?;
    std::fs::rename(&files, dir)?;
    Ok(())
}

/// Lines that name the program or the time.
fn is_stamp(line: &str) -> bool {
    [
        "DRILL file",
        "CreationDate",
        "GenerationSoftware",
        "reated on",
        "Printed by",
        "reated by",
        "\"Vendor\"",
        "\"Application\"",
        "\"Version\"",
    ]
    .iter()
    .any(|w| line.contains(w))
}

/// Whether two lines have the same words and almost the same numbers.
fn nearly(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if !a.starts_with(['X', 'D']) && !a.starts_with("%ADD") {
        return false;
    }
    let digit = |c: char| c.is_ascii_digit() || c == '-' || c == '.';
    let split = |s: &str| -> (String, Vec<i64>) {
        let words = s.chars().filter(|c| !digit(*c)).collect();
        // Lengths in millimetres have six decimals.
        let numbers = s.split(|c| !digit(c)).filter(|n| !n.is_empty());
        let numbers = numbers.map(|n| n.replace('.', "").parse().unwrap_or(i64::MAX)).collect();
        (words, numbers)
    };
    let ((words_a, a), (words_b, b)) = (split(a), split(b));
    words_a == words_b
        && a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= ROUNDING as u64)
}

fn difference(ours: &str, theirs: &str) -> Difference {
    let lines = |s| str::lines(s).filter(|l| !is_stamp(l)).collect::<Vec<_>>();
    let (mut a, mut b) = (lines(ours), lines(theirs));
    if a == b {
        return Difference::None;
    }
    if a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| nearly(a, b)) {
        return Difference::Rounding;
    }
    let first = a.iter().zip(&b).position(|(a, b)| !nearly(a, b)).unwrap_or(a.len().min(b.len()));
    let at = |v: &[&str]| v.get(first).copied().unwrap_or("(end)").to_owned();
    let text = format!("line {}: ours '{}', KiCad's '{}'", first + 1, at(&a), at(&b));
    a.sort_unstable();
    b.sort_unstable();
    if a == b {
        return Difference::Some(format!("only the order differs, {text}"));
    }
    let only = |a: &[&str], b: &[&str], sign: char| -> Vec<String> {
        let missing = a.iter().filter(|l| b.binary_search(l).is_err());
        missing.take(5).map(|l| format!("  {sign} {l}")).collect()
    };
    let more = [only(&a, &b, '+'), only(&b, &a, '-')].concat().join("\n");
    Difference::Some(format!("{text}\n{more}"))
}
