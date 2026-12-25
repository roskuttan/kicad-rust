use ecad_schematic::{Design, Nets};
use ecad_sim::Samples;
use ecad_simulate::{Circuit, Curve, Measure, Record, Sources, Study, Tab, Unit, Workbook};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

/// What to do, from the command line.
#[derive(Default)]
struct Options<'a> {
    runs: Vec<&'a str>,
    signals: Vec<String>,
    measures: Vec<String>,
    table: Option<&'a str>,
    only_netlist: bool,
    only_signals: bool,
}

impl<'a> Options<'a> {
    fn read(mut options: &[&'a str]) -> Result<Options<'a>, String> {
        let mut out = Options::default();
        loop {
            options = match options {
                ["--run", command, rest @ ..] => {
                    out.runs.push(command);
                    rest
                }
                ["--show", signal, rest @ ..] => {
                    out.signals.push((*signal).to_owned());
                    rest
                }
                ["--measure", measure, rest @ ..] => {
                    out.measures.push((*measure).to_owned());
                    rest
                }
                ["--table", file, rest @ ..] => {
                    out.table = Some(file);
                    rest
                }
                ["--netlist", rest @ ..] => {
                    out.only_netlist = true;
                    rest
                }
                ["--signals", rest @ ..] => {
                    out.only_signals = true;
                    rest
                }
                [] => return Ok(out),
                [other, ..] => return Err(format!("unknown or incomplete option {other}")),
            };
        }
    }
}

pub fn run(schematic: &str, options: &[&str]) -> crate::Outcome {
    let (variant, options) = crate::variants::taken(options)?;
    let options = Options::read(&options)?;
    let design = crate::variants::design(schematic, variant)?;
    let nets = Nets::new(&design);
    let sources = Sources::of(&design);
    let circuit = Circuit::new(&design, &nets, &sources);
    for warning in &design.warnings {
        eprintln!("warning: {warning}");
    }
    for problem in &circuit.problems {
        let part = problem.part.map(|part| format!("{}: ", design.parts[part].reference));
        let end = if problem.is_left_out { ", so it is left out" } else { "" };
        eprintln!("warning: {}{}{end}", part.unwrap_or_default(), problem.text);
    }
    if options.only_netlist {
        print!("{}", circuit.to_spice());
        return Ok(ExitCode::SUCCESS);
    }
    let tabs = tabs(&options, &design, &circuit, &sources)?;
    let mut is_whole = true;
    for (i, tab) in tabs.iter().enumerate() {
        let study = Study::new(&circuit, &sources, Some(&tab.command))?;
        let command = study.commands.first().ok_or("no analysis is given")?;
        if options.only_signals {
            study.signals(command)?.iter().for_each(|signal| println!("{signal}"));
            break;
        }
        let table = options.table.map(|file| numbered(Path::new(file), i));
        is_whole &= analyse(&study, command, tab, table)?;
    }
    Ok(if is_whole { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// The analyses to run: those of the command line, of the workbook or of the schematic.
fn tabs(
    options: &Options,
    design: &Design,
    circuit: &Circuit,
    sources: &Sources,
) -> Result<Vec<Tab>, String> {
    let of = |command: &str| Tab { command: command.to_owned(), ..Tab::default() };
    let mut tabs: Vec<Tab> = options.runs.iter().map(|command| of(command)).collect();
    if tabs.is_empty() {
        tabs = Workbook::of(design).unwrap_or_default().tabs;
    }
    if tabs.is_empty() {
        tabs = Study::new(circuit, sources, None)?.commands.iter().map(|c| of(c)).collect();
    }
    if tabs.is_empty() {
        tabs.push(of(".op"));
    }
    for tab in &mut tabs {
        if !options.signals.is_empty() {
            tab.signals.clone_from(&options.signals);
        }
        tab.measures.extend(options.measures.iter().cloned());
    }
    Ok(tabs)
}

/// `out.csv`, `out-2.csv`, ...
fn numbered(file: &Path, i: usize) -> PathBuf {
    if i == 0 {
        return file.to_owned();
    }
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let end = file.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    file.with_file_name(format!("{stem}-{}{end}", i + 1))
}

/// Runs an analysis and prints what it found. Gives false if some of it is missing.
fn analyse(
    study: &Study,
    command: &str,
    tab: &Tab,
    table: Option<PathBuf>,
) -> Result<bool, Box<dyn std::error::Error>> {
    let mut signals = tab.signals.clone();
    if signals.is_empty() {
        signals = study.signals(command)?;
        if !command.to_lowercase().starts_with(".op") {
            // The voltages of nets that a person named say most.
            signals.retain(|signal| signal.starts_with("V("));
            let is_named = |signal: &String| !signal.starts_with("V(Net-_");
            if signals.iter().any(is_named) {
                signals.retain(is_named);
            }
        }
    }
    let shown = signals.len();
    let mut measures = Vec::new();
    for text in &tab.measures {
        measures.push(Measure::parse(text).map_err(|error| format!("`{text}`: {error}"))?);
    }
    measures.extend(study.measures.iter().filter(|m| m.is_for(command)).cloned());
    for signal in measures.iter().flat_map(Measure::signals) {
        if !signals.iter().any(|other| other == signal) {
            signals.push(signal.to_owned());
        }
    }
    let start = Instant::now();
    let is_watched = std::io::stderr().is_terminal();
    let mut told = start;
    let record = study.run(command, &signals, &mut |part| {
        if is_watched && told.elapsed().as_millis() >= 200 {
            told = Instant::now();
            eprint!("\r{:3.0} %", 100.0 * part);
        }
        true
    });
    if told != start {
        eprint!("\r     \r");
    }
    let record = record?;
    let time = start.elapsed().as_secs_f64();
    let points = record.axis.len();
    match points {
        0 | 1 => println!("{command}  {time:.2} s"),
        _ => println!("{command}  {points} points in {time:.2} s"),
    }
    let shown: Vec<&Curve> =
        signals[..shown].iter().filter_map(|signal| record.curve(signal)).collect();
    print(&record, &shown);
    let mut is_whole = record.stopped.is_none();
    if !measures.is_empty() {
        println!();
        let width = measures.iter().map(|m| m.name.chars().count()).max().unwrap_or(0);
        for measure in &measures {
            let text = match measure.take(&record) {
                Ok((value, unit)) => unit.write(value),
                Err(error) => {
                    is_whole = false;
                    error
                }
            };
            println!("{:<width$}  {text}", measure.name);
        }
    }
    println!();
    for problem in &record.problems {
        eprintln!("warning: {problem}");
    }
    if let Some(reason) = &record.stopped {
        eprintln!("error: {command} ended early: {reason}");
    }
    if let Some(file) = table {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&file)?);
        write_table(&mut out, &record, &shown)?;
        out.flush()?;
    }
    Ok(is_whole)
}

fn print(record: &Record, curves: &[&Curve]) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let axis = &record.axis;
    let is_time = record.unit == Unit::SECOND;
    match curves.first().map(|curve| &curve.samples) {
        None => return,
        _ if axis.len() < 2 => {}
        Some(Samples::Complex(_)) => {
            rows.push(["", "highest", "at", "within 3 dB"].map(str::to_owned).to_vec());
        }
        Some(Samples::Real(_)) => {
            let last = if is_time { "at the end" } else { "last" };
            let heads = ["", "least", "most", "average", last];
            let used = if is_time { 5 } else { 3 };
            rows.push(heads[..used].iter().map(|&head| head.to_owned()).collect());
        }
    }
    for curve in curves {
        let mut row = vec![curve.name.clone()];
        match &curve.samples {
            Samples::Real(values) if axis.len() < 2 => {
                row.extend(values.first().map(|&value| curve.unit.write(value)));
            }
            Samples::Real(values) => {
                let least = values.iter().copied().fold(f64::INFINITY, f64::min);
                let most = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                // Next to large values, what is left of small ones is no signal.
                let noise = 1e-9 * least.abs().max(most.abs());
                let write = |value: f64| {
                    curve.unit.write(if value.abs() < noise { 0.0 } else { value })
                };
                row.extend([least, most].map(write));
                if is_time {
                    let steps = axis.windows(2).zip(values.windows(2));
                    let area: f64 = steps.map(|(x, y)| 0.5 * (x[1] - x[0]) * (y[0] + y[1])).sum();
                    let average = area / (axis[axis.len() - 1] - axis[0]);
                    row.extend([average, values[values.len() - 1]].map(write));
                }
            }
            Samples::Complex(values) => {
                let sizes: Vec<f64> = values.iter().map(|value| value.magnitude()).collect();
                let top = (0..sizes.len()).rev().max_by(|&a, &b| sizes[a].total_cmp(&sizes[b]));
                let Some(top) = top.filter(|&top| sizes[top] > 0.0) else {
                    row.push("none".to_owned());
                    rows.push(row);
                    continue;
                };
                let decibel = |size: f64| 20.0 * size.max(1e-300).log10();
                row.push(Unit::Decibel.write(decibel(sizes[top])));
                row.push(record.unit.write(axis[top]));
                let limit = sizes[top] / std::f64::consts::SQRT_2;
                let low = (0..top).rev().find(|&i| sizes[i] < limit);
                let high = (top..sizes.len()).find(|&i| sizes[i] < limit);
                // Between two points, frequencies and sizes are both taken as logarithms.
                let cut = |a: usize, b: usize| {
                    let part = (limit / sizes[a]).ln() / (sizes[b] / sizes[a]).ln();
                    record.unit.write(axis[a] * (axis[b] / axis[a]).powf(part))
                };
                row.push(match (low, high) {
                    (None, None) => String::new(),
                    (Some(low), None) => format!("from {}", cut(low, low + 1)),
                    (None, Some(high)) => format!("up to {}", cut(high - 1, high)),
                    (Some(low), Some(high)) => {
                        format!("{} to {}", cut(low, low + 1), cut(high - 1, high))
                    }
                });
            }
        }
        rows.push(row);
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let width = |i: usize| rows.iter().filter_map(|row| row.get(i)).map(|t| t.chars().count()).max();
    let widths: Vec<usize> = (0..columns).map(|i| width(i).unwrap_or(0)).collect();
    for row in &rows {
        let cells = row.iter().zip(&widths).enumerate().map(|(i, (cell, &width))| match i {
            0 => format!("{cell:<width$}"),
            _ => format!("{cell:>width$}"),
        });
        println!("{}", cells.collect::<Vec<_>>().join("  ").trim_end());
    }
}

/// Comma separated values, with small signals as gain in dB and phase in degrees.
fn write_table(out: &mut impl Write, record: &Record, curves: &[&Curve]) -> std::io::Result<()> {
    let quote = |text: String| match text.contains([',', '"']) {
        true => format!("\"{}\"", text.replace('"', "\"\"")),
        false => text,
    };
    let axis = match record.unit {
        Unit::SECOND => "time",
        Unit::HERTZ => "frequency",
        _ => "sweep",
    };
    let run = record.axis.len() / record.outer.len().max(1);
    let mut heads = vec![axis.to_owned()];
    if !record.outer.is_empty() {
        heads.insert(0, "outer sweep".to_owned());
    }
    for curve in curves {
        match &curve.samples {
            Samples::Real(_) => heads.push(quote(curve.name.clone())),
            Samples::Complex(_) => {
                heads.push(quote(format!("{} dB", curve.name)));
                heads.push(quote(format!("{} degrees", curve.name)));
            }
        }
    }
    writeln!(out, "{}", heads.join(","))?;
    for (i, at) in record.axis.iter().enumerate() {
        if let Some(outer) = record.outer.get(i / run.max(1)) {
            write!(out, "{outer},")?;
        }
        write!(out, "{at}")?;
        for curve in curves {
            match &curve.samples {
                Samples::Real(values) => write!(out, ",{}", values[i])?,
                Samples::Complex(values) => {
                    let gain = 20.0 * values[i].magnitude().max(1e-300).log10();
                    write!(out, ",{gain},{}", values[i].phase())?;
                }
            }
        }
        writeln!(out)?;
    }
    Ok(())
}
