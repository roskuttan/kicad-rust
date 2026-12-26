use crate::route::follow;
use ecad_arrange::Form;
use ecad_compute::{Choice, Compute};
use ecad_finish::{Aim, Allowed, Ask, Layout, layouts};
use ecad_library::Libraries;
use ecad_schematic::Design;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

/// `ecad layouts SCHEMATIC [--to FOLDER] [--round] [--keep THING]... [--seconds N]`
pub fn run(schematic: &str, options: &[&str]) -> crate::Outcome {
    let schematic = Path::new(schematic);
    let (mut folder, mut form, mut allowed) = (schematic.with_file_name("layouts"), Form::Rectangle, Allowed::ALL);
    let mut seconds = None;
    let mut options = options.iter();
    while let Some(o) = options.next() {
        let mut next = || options.next().ok_or(format!("expected something after {o}"));
        match *o {
            "--to" => folder = PathBuf::from(next()?),
            "--round" => form = Form::Round,
            "--seconds" => seconds = Some(Duration::from_secs(next()?.parse()?)),
            "--keep" => match *next()? {
                "packages" => allowed.small_parts = false,
                "one-side" => allowed.both_sides = false,
                "tracks" => allowed.fine = false,
                "layers" => allowed.layers = false,
                "all" => allowed = Allowed::NONE,
                other => return Err(format!("{other} is none of packages, one-side, tracks, layers and all").into()),
            },
            _ => return Err(format!("unknown option {o}").into()),
        }
    }
    if folder.exists() {
        return Err(format!("there is a folder {} already; choose another one with --to", folder.display()).into());
    }
    let design = Design::load(schematic)?;
    design.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    let libraries = Libraries::for_project(schematic.parent().unwrap_or(Path::new("")));
    libraries.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    let compute = Compute::new(Choice::default());
    let (all, is_stopped) = follow(seconds, |watch| {
        let mut made = |l: &Layout| println!("{:12} {}", l.name, line(l));
        let ask = Ask { form, allowed, ..Ask::default() };
        layouts(&design, schematic, &folder, &libraries, ask, &compute, watch, &mut made)
    });
    let all = all.map_err(|e| e.to_string())?;
    if all.is_empty() {
        eprintln!("No board got all its connections in that time");
        return Ok(ExitCode::FAILURE);
    }
    println!();
    for l in all.iter().filter(|l| !l.aims.is_empty()) {
        tell(l, &all[0]);
    }
    if is_stopped {
        eprintln!("The time was up before everything was tried");
    }
    println!("All of them are in {}", folder.display());
    Ok(ExitCode::SUCCESS)
}

/// The numbers of a board in one line.
fn line(l: &Layout) -> String {
    let f = &l.facts;
    let warm = f.warmth.as_ref().map_or(String::new(), |w| {
        format!(", {} gets {:.0} °C above the air", w.name, w.part)
    });
    let left = match (f.open, f.faults) {
        (0, 0) => String::new(),
        (open, faults) => format!(", {open} connections open, {faults} places break a rule"),
    };
    let [w, h] = f.size;
    format!(
        "{w} x {h} mm, {} layers, {:.0} mm of tracks, {} vias, {} parts on the back{warm}{left}",
        f.layers, f.length, f.vias, f.on_back
    )
}

fn tell(l: &Layout, usual: &Layout) {
    let aims: Vec<&str> = l.aims.iter().map(|a| match a {
        Aim::Usual => "Usual",
        Aim::Smallest => "Smallest",
        Aim::Cheapest => "Cheapest to make",
        Aim::Coolest => "Coolest",
    }).collect();
    println!("{} ({}): {}", aims.join(", "), l.name, line(l));
    let share = l.facts.area / usual.facts.area;
    if (share - 1.0).abs() > 0.01 {
        let what = if share < 1.0 { "smaller" } else { "larger" };
        println!("    {:.0} % {what} than the usual one", 100.0 * (share - 1.0).abs());
    }
    if !l.why.is_empty() {
        println!("    by: {}", l.why.join("; "));
    }
    l.extras.iter().for_each(|e| println!("    costs extra: {e}"));
    if l.facts.tips > usual.facts.tips {
        println!("    {} more tips about signals and supplies than the usual one", l.facts.tips - usual.facts.tips);
    }
    if !l.built.swaps.is_empty() {
        let names: Vec<&str> = l.built.swaps.iter().map(|s| s.reference.as_str()).collect();
        println!("    change these footprints in the schematic too, and check the part numbers: {}", names.join(", "));
        let mut kinds: Vec<(&str, &str)> = l.built.swaps.iter().map(|s| (s.from.as_str(), s.to.as_str())).collect();
        kinds.sort_unstable();
        kinds.dedup();
        kinds.iter().for_each(|(from, to)| println!("        {from} becomes {to}"));
    }
}
