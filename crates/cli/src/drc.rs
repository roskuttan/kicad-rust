use ecad_board::Board;
use ecad_drc::{Decisions, Finding, Kind, Severity};
use ecad_geom::{Angle, Pt, Transform};
use ecad_schematic::{Audience, Component, Design, Nets};
use serde_json::{Value, json};
use std::path::Path;
use std::process::ExitCode;

pub fn run(board: &str, options: &[&str]) -> crate::Outcome {
    let (mut errors_only, mut all, mut as_json, mut with_schematic) = (false, false, false, true);
    let (variant, options) = crate::variants::taken(options)?;
    let mut options = options.into_iter().peekable();
    let (mut choices, mut why, mut moves) = (Vec::new(), "", Vec::new());
    while let Some(option) = options.next() {
        match option {
            "--errors" => errors_only = true,
            "--all" => all = true,
            "--json" => as_json = true,
            "--no-schematic" => with_schematic = false,
            "--why" => why = options.next().ok_or("--why needs a reason")?,
            "--move" => {
                let name = options.next().ok_or("--move needs the name of a part")?;
                let numbers = std::iter::from_fn(|| options.next_if(|o| o.parse::<f64>().is_ok()));
                let numbers: Vec<f64> = numbers.flat_map(str::parse).collect();
                let ([x, y] | [x, y, _]) = numbers[..] else {
                    return Err("--move needs a part, X and Y, and an angle if it is to be turned".into());
                };
                moves.push((name, ecad_geom::pt(nm(x), nm(y)), numbers.get(2).copied()));
            }
            "--accept" | "--object" | "--hide" | "--show" => {
                let names = std::iter::from_fn(|| options.next_if(|o| !o.starts_with("--")));
                let names: Vec<&str> = names.collect();
                if names.is_empty() {
                    return Err(format!("{option} needs a name, as `ecad drc` tells it in brackets").into());
                }
                choices.push((option, names));
            }
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    if !why.is_empty() && !choices.iter().any(|c| c.0 == "--accept") {
        return Err("--why is the reason for --accept".into());
    }
    if !moves.is_empty() {
        let found = moved(crate::variants::board(board.as_ref(), variant)?, &moves)?;
        let found: Vec<_> = found.iter().filter(|f| !errors_only || f.severity == Severity::Error).collect();
        if as_json {
            let list: Vec<Value> = found.iter().map(|f| to_json(f)).collect();
            println!("{}", serde_json::to_string_pretty(&json!({ "findings": list }))?);
        } else {
            found.iter().for_each(|f| print(f));
        }
        let errors = found.iter().filter(|f| f.severity == Severity::Error).count();
        eprintln!("{errors} errors, {} others with what would move. The file was not changed", found.len() - errors);
        return Ok(if errors == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE });
    }
    let schematic = Path::new(board).with_extension("kicad_sch");
    let has_schematic = with_schematic && schematic.exists();
    let components = if has_schematic { Some(wanted_by(&schematic)?) } else { None };
    let board = crate::variants::board(board.as_ref(), variant)?;
    // What someone wants to hear of again may be hidden still.
    let everything = all || choices.iter().any(|c| c.0 == "--object");
    let checked = ecad_drc::check_against(board.clone(), components.as_deref(), everything);
    let mut found = checked.findings;
    if !choices.is_empty() {
        return decide(&board, &found, &choices, why);
    }
    let accepted = found.iter().filter(|f| f.excluded.is_some()).count();
    found.retain(|f| (all || f.excluded.is_none()) && (!errors_only || f.severity == Severity::Error));
    let of_schematic = ecad_drc::PARITY.iter().copied().filter(|_| !has_schematic);
    let missing: Vec<Kind> = ecad_drc::unchecked().chain(of_schematic).collect();
    let printed = crate::names::find(&board);
    let unwanted = ecad_arrange::broken(&board);
    if as_json {
        let report = json!({
            "findings": found.iter().map(to_json).collect::<Vec<_>>(),
            "left_out": checked.left_out,
            "accepted": accepted,
            "printed": printed.iter().map(|t| json!({ "kind": t.key, "message": t.title, "details": t.says })).collect::<Vec<_>>(),
            "misplaced": unwanted.iter().map(|b| json!({ "message": b.text })).collect::<Vec<_>>(),
            "hidden": checked.hidden.iter().map(|k| k.key()).collect::<Vec<_>>(),
            "rule_error": checked.rule_error.as_ref().map(ToString::to_string),
            "schematic": has_schematic.then(|| schematic.display().to_string()),
            "not_checked": missing.iter().map(|k| k.key()).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        found.iter().for_each(print);
        let is_wanted = |t: &&ecad_guide::Tip| !errors_only || t.level == ecad_guide::Level::Problem;
        crate::names::tell(&printed.iter().filter(is_wanted).cloned().collect::<Vec<_>>());
        unwanted.iter().for_each(|b| println!("error: {}", b.text));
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
    if !names.is_empty() {
        eprintln!("Not checked yet: {}", names.join(", "));
    }
    if !checked.hidden.is_empty() {
        let names: Vec<&str> = checked.hidden.iter().map(|k| k.key()).collect();
        eprintln!("Hidden in this project: {}", names.join(", "));
    }
    let is_open = |f: &&Finding<Kind>| f.excluded.is_none();
    let errors = found.iter().filter(is_open).filter(|f| f.severity == Severity::Error).count();
    let others = found.iter().filter(is_open).count() - errors;
    let misprints = printed.iter().filter(|t| t.level == ecad_guide::Level::Problem).count();
    if misprints > 0 {
        eprintln!("{misprints} names or marks are printed wrong");
    }
    if !unwanted.is_empty() {
        eprintln!("{} parts are not where or as low as they are wanted", unwanted.len());
    }
    let done = Kind::ALL.len() - missing.len();
    let kinds = Kind::ALL.len();
    eprintln!("{errors} errors, {others} others, {accepted} accepted, in {done} of {kinds} kinds of checks");
    let is_good = errors + misprints + unwanted.len() == 0 && checked.left_out == 0 && checked.rule_error.is_none();
    Ok(if is_good { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// What would be in the way of parts if they were at other places, and maybe turned.
fn moved(
    board: Board,
    moves: &[(&str, Pt, Option<f64>)],
) -> Result<Vec<Finding<Kind>>, Box<dyn std::error::Error>> {
    let find = |&(name, to, angle): &(&str, Pt, Option<f64>)| {
        let part = board.footprint(name).ok_or_else(|| format!("there is no part {name} on this board"))?;
        let Transform { translate: from, rotate, .. } = part.transform;
        Ok::<_, String>((part.node, from, to - from, angle.map(|a| Angle(a - rotate.0))))
    };
    let ways = moves.iter().map(find).collect::<Result<Vec<_>, _>>()?;
    let nodes: Vec<_> = ways.iter().map(|w| w.0).collect();
    let found = ecad_drc::Live::new(board, &nodes, &[]).check(|e| {
        ways.iter().try_for_each(|&(node, from, by, turn)| {
            turn.map_or(Ok(()), |a| e.rotate(&[node], from, a))?;
            e.translate(&[node], by)
        })
    })?;
    Ok(found)
}

/// Saves with the project what someone decided about findings, or whole kinds of them.
fn decide(board: &Board, found: &[Finding<Kind>], choices: &[(&str, Vec<&str>)], why: &str) -> crate::Outcome {
    let mut decisions = Decisions::of(board);
    let mut done = Vec::new();
    for (choice, names) in choices {
        for name in names {
            let kind = Kind::parse(name);
            if matches!(*choice, "--hide" | "--show") {
                let kind = kind.ok_or_else(|| format!("there is no kind of finding called {name}"))?;
                let usual = match ecad_drc::usual(kind) {
                    Severity::Ignore => Severity::Warning,
                    usual => usual,
                };
                let was_hidden = decisions.severity(kind) == Severity::Ignore;
                let what = match (*choice, was_hidden) {
                    ("--hide", _) => {
                        decisions.set_severity(kind, Severity::Ignore);
                        "Hidden in this project"
                    }
                    (_, true) => {
                        decisions.set_severity(kind, usual);
                        "Checked again"
                    }
                    _ => "Was not hidden",
                };
                done.push(format!("{what}: {}", kind.title()));
                continue;
            }
            let is_meant = |f: &&Finding<Kind>| match kind {
                Some(k) => f.kind == k,
                None => ecad_drc::code(f).eq_ignore_ascii_case(name),
            };
            let meant: Vec<_> = found.iter().filter(is_meant).collect();
            let first = *meant.first().ok_or_else(|| format!("nothing is called {name} on this board"))?;
            // Two names can be the same by chance. Nobody should accept what they did not see.
            if kind.is_none() && meant.iter().any(|f| !ecad_drc::is_same(f, first)) {
                return Err(format!("several findings are called {name}. Decide in the app about them").into());
            }
            for f in meant {
                match *choice {
                    "--accept" => decisions.exclude(f, why),
                    _ => decisions.include(f),
                }
                let what = if *choice == "--accept" { "Accepted" } else { "Back in the list" };
                done.push(format!("{what}: {} at {}, {}", f.message, mm(f.at.x), mm(f.at.y)));
            }
        }
    }
    decisions.save(board)?;
    done.iter().for_each(|d| println!("{d}"));
    Ok(ExitCode::SUCCESS)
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

fn nm(mm: f64) -> i32 {
    (mm * 1e6).round() as i32
}

/// Findings about whole signals have hundreds of items. The JSON form has them all.
const MOST_ITEMS: usize = 6;

fn print(f: &Finding<Kind>) {
    let layer = f.layer.as_ref().map_or(String::new(), |l| format!(" on {l}"));
    let (x, y) = (mm(f.at.x), mm(f.at.y));
    let (kind, code) = (f.kind.key(), ecad_drc::code(f));
    println!("{} at {x}, {y}{layer}: {} [{kind} {code}]", f.severity.name(), f.message);
    if let Some(why) = &f.excluded {
        println!("    accepted{}{why}", if why.is_empty() { "" } else { ": " });
    }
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
        "code": ecad_drc::code(f),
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
        "excluded": f.excluded,
    })
}
