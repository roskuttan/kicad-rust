use ecad_drc::{Finding, Kind, Severity};
use ecad_schematic::{Audience, Component, Design, Nets};
use serde_json::{Value, json};
use std::path::Path;
use std::process::ExitCode;

pub fn run(board: &str, options: &[&str]) -> crate::Outcome {
    let (mut errors_only, mut all, mut as_json, mut with_schematic) = (false, false, false, true);
    let (variant, options) = crate::variants::taken(options)?;
    for option in options {
        match option {
            "--errors" => errors_only = true,
            "--all" => all = true,
            "--json" => as_json = true,
            "--no-schematic" => with_schematic = false,
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    let schematic = Path::new(board).with_extension("kicad_sch");
    let has_schematic = with_schematic && schematic.exists();
    let components = if has_schematic { Some(wanted_by(&schematic)?) } else { None };
    let board = crate::variants::board(board.as_ref(), variant)?;
    let checked = ecad_drc::check_against(board, components.as_deref(), all);
    let mut found = checked.findings;
    found.retain(|f| !errors_only || f.severity == Severity::Error);
    let of_schematic = ecad_drc::PARITY.iter().copied().filter(|_| !has_schematic);
    let missing: Vec<Kind> = ecad_drc::unchecked().chain(of_schematic).collect();
    if as_json {
        let report = json!({
            "findings": found.iter().map(to_json).collect::<Vec<_>>(),
            "left_out": checked.left_out,
            "rule_error": checked.rule_error.as_ref().map(ToString::to_string),
            "schematic": has_schematic.then(|| schematic.display().to_string()),
            "not_checked": missing.iter().map(|k| k.key()).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        found.iter().for_each(print);
    }
    if let Some(e) = &checked.rule_error {
        eprintln!("The rule file has a mistake, so none of its rules were used: {e}");
    }
    if checked.left_out > 0 {
        eprintln!("{} more things are too close to each other than listed here", checked.left_out);
    }
    // Nobody should take a board for good that was only half checked.
    if with_schematic && !has_schematic {
        eprintln!("There is no {}, so the board was not compared with its schematic", schematic.display());
    }
    let names: Vec<&str> = ecad_drc::unchecked().map(Kind::title).collect();
    eprintln!("Not checked yet: {}", names.join(", "));
    let errors = found.iter().filter(|f| f.severity == Severity::Error).count();
    let (done, others) = (Kind::ALL.len() - missing.len(), found.len() - errors);
    eprintln!("{errors} errors, {others} others in {done} of {} kinds of checks", Kind::ALL.len());
    let is_good = errors == 0 && checked.left_out == 0 && checked.rule_error.is_none();
    Ok(if is_good { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// What a schematic asks the board to have.
fn wanted_by(schematic: &Path) -> Result<Vec<Component>, Box<dyn std::error::Error>> {
    let design = Design::load(schematic);
    let design = design.map_err(|e| {
        let name = schematic.display();
        format!("{name} cannot be read: {e}. `--no-schematic` checks the board alone")
    })?;
    Ok(design.components(&Nets::new(&design), Audience::Board))
}

fn mm(v: i32) -> f64 {
    v as f64 / 1e6
}

/// Findings about whole signals have hundreds of items. The JSON form has them all.
const MOST_ITEMS: usize = 6;

fn print(f: &Finding<Kind>) {
    let layer = f.layer.as_ref().map_or(String::new(), |l| format!(" on {l}"));
    let (x, y) = (mm(f.at.x), mm(f.at.y));
    println!("{} at {x}, {y}{layer}: {} [{}]", f.severity.name(), f.message, f.kind.key());
    for i in f.items.iter().take(MOST_ITEMS) {
        println!("    {} at {}, {}", i.name, mm(i.at.x), mm(i.at.y));
    }
    f.details.iter().for_each(|d| println!("    {d}"));
    if f.items.len() > MOST_ITEMS {
        println!("    and {} more", f.items.len() - MOST_ITEMS);
    }
}

fn to_json(f: &Finding<Kind>) -> Value {
    let at = |p: ecad_geom::Pt| json!({ "x": mm(p.x), "y": mm(p.y) });
    let items = f.items.iter().map(|i| json!({ "name": i.name, "uuid": i.uuid, "at": at(i.at) }));
    let path = f.path.iter().map(|p| at(*p)).collect::<Vec<_>>();
    json!({
        "kind": f.kind.key(),
        "severity": f.severity.name(),
        "message": f.message,
        "layer": f.layer,
        "at": at(f.at),
        "items": items.collect::<Vec<_>>(),
        "rule": f.rule,
        "wanted": f.wanted.map(mm),
        "actual": f.actual.map(mm),
        "path": path,
        "details": f.details,
    })
}
