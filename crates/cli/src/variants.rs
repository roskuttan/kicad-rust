use ecad_board::Board;
use ecad_schematic::{Audience, Design, EditAll, EditError, Nets, Setting, Vary};
use std::path::Path;
use std::process::ExitCode;

type Error = Box<dyn std::error::Error>;

/// Takes `--variant NAME` out of the options of a command.
pub fn taken<'a>(options: &[&'a str]) -> Result<(Option<&'a str>, Vec<&'a str>), Error> {
    let Some(at) = options.iter().position(|o| *o == "--variant") else {
        return Ok((None, options.to_vec()));
    };
    let name = *options.get(at + 1).ok_or("--variant needs a name")?;
    Ok((Some(name), [&options[..at], &options[at + 2..]].concat()))
}

/// Reads a design and shows it in a variant.
pub fn design(path: &str, variant: Option<&str>) -> Result<Design, Error> {
    let mut design = Design::load(path.as_ref())?;
    match variant.filter(|v| !design.choose_variant(v)) {
        Some(name) => Err(unknown(name, &design.variants())),
        None => Ok(design),
    }
}

/// Reads a board and shows it in a variant.
pub fn board(path: &Path, variant: Option<&str>) -> Result<Board, Error> {
    let mut board = Board::open(path)?;
    match variant.filter(|v| !board.choose_variant(v)) {
        Some(name) => Err(unknown(name, &board.variants())),
        None => Ok(board),
    }
}

fn unknown(name: &str, all: &[ecad_schematic::Variant]) -> Error {
    let names: Vec<&str> = all.iter().map(|v| v.name.as_str()).collect();
    match names.is_empty() {
        true => format!("there is no variant {name}, and no other").into(),
        false => format!("there is no variant {name}, only {}", names.join(", ")).into(),
    }
}

/// Lists the variants of a design, or makes and changes one.
pub fn run(schematic: &str, words: &[&str]) -> crate::Outcome {
    let Some((&name, words)) = words.split_first() else {
        return list(&Design::load(schematic.as_ref())?);
    };
    let mut design = crate::convert::load_to_change(schematic.as_ref())?;
    design.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    if name.starts_with("--") || name.trim().is_empty() {
        return Err("the name of the variant comes before the options".into());
    }
    let is_known = |d: &Design, name: &str| d.variants().iter().any(|v| v.name == name);
    let mut changes: Vec<(&str, Vec<&str>)> = Vec::new();
    for &word in words {
        match word.strip_prefix("--") {
            Some(option) => changes.push((option, Vec::new())),
            None => changes.last_mut().ok_or(format!("what is {word} for?"))?.1.push(word),
        }
    }
    let mut now = name;
    let is_new = !is_known(&design, name);
    if let Some((_, from)) = changes.iter().find(|(option, _)| *option == "like") {
        let [from] = from[..] else { return Err("--like needs the name of one variant".into()) };
        if !is_known(&design, from) {
            return Err(format!("there is no variant {from}").into());
        }
        design.copy_variant(from, name)?;
    } else if is_new {
        let gone = changes.iter().any(|(option, _)| matches!(*option, "delete" | "rename"));
        let other = |v: &ecad_schematic::Variant| v.name.to_lowercase() == name.to_lowercase();
        if let Some(near) = design.variants().into_iter().find(other) {
            return Err(format!("there is no variant {name}, but one called {}", near.name).into());
        }
        if gone {
            return Err(format!("there is no variant {name}").into());
        }
        design.describe_variant(name, "");
    }
    for (option, words) in &changes {
        match (*option, &words[..]) {
            ("like", _) => {}
            ("about", words) => design.describe_variant(now, &words.join(" ")),
            ("rename", [new]) => {
                design.rename_variant(now, new)?;
                now = new;
            }
            ("delete", []) => design.delete_variant(now)?,
            ("without", parts) => vary(&mut design, now, parts, |all, part| {
                all.vary(part, now, Vary::Setting(Setting::Fitted, Some(false)))
            })?,
            ("with", parts) => vary(&mut design, now, parts, |all, part| {
                all.vary(part, now, Vary::Setting(Setting::Fitted, Some(true)))
            })?,
            ("set", [part, fields @ ..]) if !fields.is_empty() => {
                for field in fields {
                    let (field, value) = field.split_once('=').ok_or("--set needs FIELD=VALUE")?;
                    vary(&mut design, now, &[part], |all, part| {
                        all.vary(part, now, Vary::Field(field, Some(value)))
                    })?;
                }
            }
            ("same", parts) => {
                vary(&mut design, now, parts, |all, part| all.vary(part, now, Vary::Same))?
            }
            _ => return Err(format!("this is not how --{option} is used").into()),
        }
    }
    for (path, page) in design.changed_pages() {
        std::fs::write(path, page.doc.write(Default::default()))?;
    }
    design.save_variants()?;
    list(&design)
}

fn vary(
    design: &mut Design,
    variant: &str,
    parts: &[&str],
    f: impl Fn(&mut EditAll, &str) -> Result<(), EditError>,
) -> Result<(), Box<dyn std::error::Error>> {
    let parts = parts.iter().flat_map(|p| p.split(',')).map(str::trim).filter(|p| !p.is_empty());
    for part in parts {
        design
            .edit_all(format!("Change {part} in {variant}"), |all| f(all, part))
            .map_err(|e| format!("{part}: {e}"))?;
    }
    Ok(())
}

fn list(design: &Design) -> crate::Outcome {
    let variants = design.variants();
    if variants.is_empty() {
        println!("no variants");
    }
    let components = design.components(&Nets::new(design), Audience::Board);
    for v in &variants {
        match v.description.is_empty() {
            true => println!("{}", v.name),
            false => println!("{}: {}", v.name, v.description),
        }
        for c in &components {
            let Some(d) = c.variants.iter().find(|d| d.name == v.name) else { continue };
            let yes = |on: Option<bool>, yes: &str, no: &str| {
                on.map(|on| if on { yes.to_owned() } else { no.to_owned() })
            };
            let settings = [
                yes(d.dnp, "not fitted", "fitted"),
                yes(d.in_bom, "in the parts list", "not in the parts list"),
                yes(d.in_simulation, "in simulations", "not in simulations"),
                yes(d.in_position_files, "in position files", "not in position files"),
                d.lib_id.as_ref().map(|id| format!("symbol {id}")),
            ];
            let fields = d.fields.iter().map(|(name, value)| format!("{name} {value}"));
            let all: Vec<_> = settings.into_iter().flatten().chain(fields).collect();
            println!("  {:6} {}", c.reference, all.join(", "));
        }
    }
    Ok(ExitCode::SUCCESS)
}
