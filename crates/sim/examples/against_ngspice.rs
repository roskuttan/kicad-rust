//! Runs netlists here and in ngspice, and lists where the results differ.
//!
//! `cargo run --release -p ecad-sim --example against_ngspice -- FILE...`
//!
//! `NGSPICE` names the program, `BEHAVIOUR` the dialect (`ltpsa` as in KiCad, or empty).
//! With `LIST=1` all quantities are listed, not only the worst.

use ecad_sim::{Error, Failure, Probe, Results, Samples, Simulation};
use ecad_spice::{Analysis, Dialect, Netlist};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

/// One table of a raw file. Complex numbers have two values.
struct Plot {
    name: String,
    variables: Vec<String>,
    /// For each variable, its values.
    values: Vec<Vec<[f64; 2]>>,
}

fn plots(bytes: &[u8]) -> Vec<Plot> {
    let mut plots = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let (mut name, mut complex, mut count, mut points) = (String::new(), false, 0, 0);
        let mut variables = Vec::new();
        let mut in_variables = false;
        loop {
            let Some(end) = bytes[at..].iter().position(|&b| b == b'\n') else { return plots };
            let line = String::from_utf8_lossy(&bytes[at..at + end]).to_string();
            at += end + 1;
            if line == "Binary:" {
                break;
            }
            if in_variables && line.starts_with('\t') {
                variables.push(line.split('\t').nth(2).unwrap_or("").to_ascii_lowercase());
                continue;
            }
            let (key, value) = line.split_once(':').unwrap_or((&line, ""));
            match key {
                "Plotname" => name = value.trim().to_string(),
                "Flags" => complex = value.contains("complex"),
                "No. Variables" => count = value.trim().parse().unwrap_or(0),
                "No. Points" => points = value.trim().parse().unwrap_or(0),
                "Variables" => in_variables = true,
                _ => {}
            }
        }
        let mut values = vec![Vec::with_capacity(points); count];
        let mut number = || {
            let bytes = bytes.get(at..at + 8).map_or([0; 8], |b| b.try_into().unwrap());
            at += 8;
            f64::from_le_bytes(bytes)
        };
        for _ in 0..points {
            for list in &mut values {
                let real = number();
                list.push([real, if complex { number() } else { 0.0 }]);
            }
        }
        plots.push(Plot { name, variables, values });
    }
    plots
}

fn probe(simulation: &Simulation, name: &str) -> Option<Probe> {
    if let Some(node) = name.strip_prefix("v(").and_then(|rest| rest.strip_suffix(')')) {
        return simulation.voltage(node);
    }
    if let Some(name) = name.strip_prefix("i(").and_then(|rest| rest.strip_suffix(')')) {
        let name = name.strip_suffix("#branch").unwrap_or(name);
        // Inside subcircuits, ngspice puts the letter of the element first: `v.x1.vin`.
        let inner = name.get(1..2).filter(|dot| *dot == ".").map(|_| &name[2..]);
        return simulation.current(inner.unwrap_or(name));
    }
    simulation.voltage(name)
}

fn between(axis: &[f64], values: &[[f64; 2]], at: f64) -> [f64; 2] {
    let next = axis.partition_point(|&x| x < at);
    if next == 0 {
        return values[0];
    }
    if next >= axis.len() {
        return values[axis.len() - 1];
    }
    let part = (at - axis[next - 1]) / (axis[next] - axis[next - 1]);
    let (low, high) = (values[next - 1], values[next]);
    [low[0] + part * (high[0] - low[0]), low[1] + part * (high[1] - low[1])]
}

fn compare(analysis: &Analysis, results: &Results, plot: &Plot, places: &[usize], list: bool) {
    let axis: Vec<f64> = plot.values[0].iter().map(|v| v[0]).collect();
    let mine = &results.axis;
    let mut same_axis = mine.len() == axis.len();
    if same_axis {
        let close = |(a, b): (&f64, &f64)| (a - b).abs() <= 1e-6 * a.abs().max(b.abs());
        same_axis =
            matches!(analysis, Analysis::OperatingPoint) || mine.iter().zip(&axis).all(close);
    }
    let mut worst: Vec<(f64, f64, String)> = Vec::new();
    for (probe, &place) in places.iter().enumerate() {
        let theirs = &plot.values[place];
        let values: Vec<[f64; 2]> = match &results.samples[probe] {
            Samples::Real(list) => list.iter().map(|&v| [v, 0.0]).collect(),
            Samples::Complex(list) => list.iter().map(|v| [v.re, v.im]).collect(),
        };
        let name = &plot.variables[place];
        let is_current = name.starts_with("i(");
        let size = theirs.iter().map(|v| v[0].hypot(v[1])).fold(0.0, f64::max);
        // Differences below what the simulation settles to do not count.
        let least = if is_current { 1e-9 } else { 1e-3 };
        let least = match analysis {
            Analysis::SmallSignal { .. } => {
                if is_current {
                    1e-12
                } else {
                    1e-9
                }
            }
            _ => least,
        };
        let (mut most, mut sum) = (0f64, 0f64);
        for (i, value) in values.iter().enumerate() {
            let other = match same_axis {
                true => theirs[i],
                false => between(&axis, theirs, mine[i]),
            };
            let difference = (value[0] - other[0]).hypot(value[1] - other[1]);
            let difference = if difference.is_nan() { f64::INFINITY } else { difference };
            most = most.max(difference / size.max(least));
            sum += (difference / size.max(least)).powi(2);
        }
        let average = (sum / values.len().max(1) as f64).sqrt();
        worst.push((most, average, format!("{name} (up to {size:.4e})")));
    }
    worst.sort_by(|a, b| b.0.total_cmp(&a.0));
    if list && !same_axis && !matches!(analysis, Analysis::OperatingPoint) {
        // Where the steps part, and how much the values differed just before.
        let same = mine.iter().zip(&axis).take_while(|(a, b)| (*a - *b).abs() <= 1e-9 * b.abs());
        let count = same.count();
        println!(
            "    the same steps up to {}: {:?} here, {:?} there",
            count,
            mine.get(count),
            axis.get(count)
        );
        for at in count.saturating_sub(4)..count {
            for (probe, &place) in places.iter().enumerate() {
                if let Samples::Real(list) = &results.samples[probe] {
                    let (a, b) = (list[at], plot.values[place][at][0]);
                    println!(
                        "      {at} {:.6e} {:<12} {a:.12e} {:.1e}",
                        mine[at],
                        plot.variables[place],
                        a - b
                    );
                }
            }
        }
    }
    let points = match same_axis {
        true => format!("{} points, the same", mine.len()),
        false => format!("{} points, ngspice has {}", mine.len(), axis.len()),
    };
    let most = worst.first().map_or(0.0, |w| w.0);
    let average = worst.iter().map(|w| w.1).fold(0.0, f64::max);
    println!(
        "  {}: {points}; {} quantities, difference at most {:.2e}, on average {average:.1e}",
        plot.name,
        worst.len(),
        most
    );
    let shown = if list {
        worst.len()
    } else if most > 1e-3 {
        3
    } else {
        0
    };
    for (most, average, name) in worst.iter().take(shown) {
        println!("    {most:.2e} {average:.2e} {name}");
    }
}

fn run(file: &str) -> Result<(), String> {
    let behaviour = std::env::var("BEHAVIOUR").unwrap_or("ltpsa".to_string());
    let list = std::env::var_os("LIST").is_some();
    let raw = std::env::temp_dir().join(format!("against-{}.raw", std::process::id()));
    let folder = Path::new(file).parent().filter(|p| !p.as_os_str().is_empty());
    let name = Path::new(file).file_name().unwrap();
    let mut command = Command::new(std::env::var("NGSPICE").unwrap_or("ngspice".to_string()));
    if !behaviour.is_empty() {
        command.arg("-D").arg(format!("ngbehavior={behaviour}"));
    }
    command.arg("-b").arg("-r").arg(&raw).arg(name).current_dir(folder.unwrap_or(Path::new(".")));
    let began = Instant::now();
    let output = command.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let time = began.elapsed().as_secs_f64();
    let plots = plots(&std::fs::read(&raw).unwrap_or_default());
    let _ = std::fs::remove_file(&raw);
    if plots.is_empty() {
        let text = String::from_utf8_lossy(&output.stderr).to_string();
        let lines: Vec<&str> =
            text.lines().filter(|l| l.to_ascii_lowercase().contains("error")).take(3).collect();
        println!("  ngspice gives nothing: {}", lines.join(" | "));
    }

    let dialect = if behaviour.is_empty() { Dialect::NGSPICE } else { Dialect::LTSPICE_PSPICE };
    let began = Instant::now();
    let netlist = Netlist::open(Path::new(file), dialect).map_err(|e| e.to_string())?;
    let simulation = Simulation::new(&netlist).map_err(|e| e.to_string())?;
    let mut plots = plots.iter().filter(|plot| {
        // `.tran` and `.ac` also give their state at rest when `.op` is there.
        plot.values.first().is_some_and(|first| !first.is_empty())
    });
    let mut left: Vec<&Plot> = plots.by_ref().collect();
    for analysis in netlist.analyses().map_err(|e| e.to_string())? {
        let word = match &analysis {
            Analysis::OperatingPoint => "Operating",
            Analysis::Transient { .. } => "Transient",
            Analysis::SmallSignal { .. } => "AC",
            Analysis::Sweep(_) => "DC",
        };
        // Of several analyses of a kind, ngspice runs the last one first.
        let plot = left.iter().rposition(|plot| plot.name.starts_with(word));
        let plot = plot.map(|at| left.remove(at));
        let mut probes = Vec::new();
        let mut places = Vec::new();
        if let Some(plot) = plot {
            for (place, name) in plot.variables.iter().enumerate() {
                let is_axis = place == 0 && word != "Operating";
                if is_axis {
                    continue;
                }
                match probe(&simulation, name) {
                    Some(probe) => {
                        probes.push(probe);
                        places.push(place);
                    }
                    None if list => println!("    not here: {name}"),
                    None => {}
                }
            }
        }
        let results = match simulation.run(&analysis, &probes, &mut |_| true) {
            Ok(results) => results,
            Err(Error::Partly(failure, results)) => {
                println!("  {word}: ended early: {failure}");
                if matches!(failure, Failure::NoSolution(_)) && results.axis.is_empty() {
                    continue;
                }
                *results
            }
            Err(error) => {
                println!("  {word}: {error}");
                continue;
            }
        };
        match plot {
            Some(plot) => compare(&analysis, &results, plot, &places, list),
            None => println!("  {word}: ngspice has no results, here {}", results.axis.len()),
        }
        if list {
            println!("    solved {} times", results.rounds);
        }
    }
    println!("  {:.2} s here, {time:.2} s in ngspice", began.elapsed().as_secs_f64());
    Ok(())
}

fn main() {
    for file in std::env::args().skip(1) {
        println!("{file}");
        if let Err(error) = run(&file) {
            println!("  {error}");
        }
    }
}
