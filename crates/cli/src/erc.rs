use ecad_erc::{Finding, Kind, Settings, Severity};
use ecad_library::Libraries;
use ecad_schematic::Design;
use serde_json::{Value, json};
use std::path::Path;
use std::process::ExitCode;

pub fn run(schematic: &str, options: &[&str]) -> crate::Outcome {
    let (mut errors_only, mut all, mut as_json) = (false, false, false);
    let (variant, options) = crate::variants::taken(options)?;
    for option in options {
        match option {
            "--errors" => errors_only = true,
            "--all" => all = true,
            "--json" => as_json = true,
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    let design = crate::variants::design(schematic, variant)?;
    design.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    let folder = Path::new(schematic).parent().unwrap_or(Path::new(""));
    let libraries = Libraries::for_project(folder);
    // Without any library there is nothing to compare with.
    let libraries = Some(&libraries).filter(|l| !l.symbols.is_empty() || !l.footprints.is_empty());
    let mut found = ecad_erc::check(&design, &Settings::of(&design), libraries);
    let excluded = found.iter().filter(|f| f.excluded.is_some()).count();
    found.retain(|f| {
        (all || f.excluded.is_none()) && (!errors_only || f.severity == Severity::Error)
    });
    if as_json {
        let list: Vec<Value> = found.iter().map(|f| to_json(&design, f)).collect();
        println!("{}", serde_json::to_string_pretty(&list)?);
    } else {
        print(&design, &found);
    }
    let is_error = |f: &&Finding<Kind>| f.severity == Severity::Error && f.excluded.is_none();
    let errors = found.iter().filter(is_error).count();
    eprintln!("{errors} errors, {} others, {excluded} excluded", found.len() - errors);
    Ok(if errors > 0 { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

fn mm(v: i32) -> f64 {
    v as f64 / 1e6
}

fn print(design: &Design, found: &[Finding<Kind>]) {
    let mut sheet = None;
    for f in found {
        if f.sheet != sheet {
            sheet = f.sheet;
            println!("Sheet {}", sheet.map_or("", |s| &design.sheets[s].name));
        }
        let note = if f.excluded.is_some() { ", excluded" } else { "" };
        let (x, y) = (mm(f.at.x), mm(f.at.y));
        println!("  {} at {x}, {y}: {} [{}{note}]", f.severity.name(), f.message, f.kind.key());
        for i in &f.items {
            println!("    {} at {}, {}", i.name, mm(i.at.x), mm(i.at.y));
        }
    }
}

fn to_json(design: &Design, f: &Finding<Kind>) -> Value {
    let sheet = |s: Option<usize>| s.map(|s| design.sheets[s].name.clone());
    let at = |p: ecad_geom::Pt| json!({ "x": mm(p.x), "y": mm(p.y) });
    let items: Vec<Value> = f
        .items
        .iter()
        .map(|i| json!({ "name": i.name, "uuid": i.uuid, "sheet": sheet(i.sheet), "at": at(i.at) }))
        .collect();
    json!({
        "kind": f.kind.key(),
        "severity": f.severity.name(),
        "message": f.message,
        "sheet": sheet(f.sheet),
        "at": at(f.at),
        "items": items,
        "excluded": f.excluded,
    })
}
