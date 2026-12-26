use crate::Outcome;
use ecad_library::outside::Outside;
use ecad_library::pack::{About, PackedLibrary};
use ecad_library::search::{Query, Searchable};
use ecad_library::{Libraries, Library, Places, SymbolInfo};
use ecad_schematic::Design;
use ecad_datasheet::make::Ready;
use ecad_package::{Density, Form, PinTable, Symbol, match_pads};
use ecad_parts::sheet::{self, Awaited};
use ecad_parts::{Added, Found, Same, Store};
use rayon::prelude::*;
use std::collections::HashMap;
use std::error::Error;
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

const SHOWN: usize = 20;

pub fn run(what: &str, words: &[&str]) -> Outcome {
    match what {
        "find" => find(words),
        "add" => add(words),
        "make" => make(words),
        "read" => read_sheets(words),
        "get" => get(words),
        "packages" => packages(),
        "packs" => packs(words),
        "share" => share(words),
        "keep" => keep(words),
        _ => {
            let all = "find, add, make, read, get, packages, packs, share and keep";
            Err(format!("ecad parts can {all}, not {what}").into())
        }
    }
}

/// Copies the parts of a schematic that others may not have into the folder of its project.
fn keep(words: &[&str]) -> Outcome {
    let [schematic] = words else { return Err("say: ecad parts keep SCHEMATIC".into()) };
    let design = Design::load(Path::new(schematic))?;
    let kept = keep_with(&design, Path::new(schematic))?;
    if kept.new.is_empty() && kept.notes.is_empty() {
        println!("nothing new to keep");
    }
    Ok(if kept.notes.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// The same for a schematic that is open, and tells what was done.
pub fn keep_with(design: &Design, schematic: &Path) -> Result<ecad_parts::Kept, Box<dyn Error>> {
    let places = Places::of_user(schematic.parent().unwrap_or(Path::new("")));
    let kept = ecad_parts::keep(&places, &design.from_libraries(), true)?;
    kept.new.iter().for_each(|n| println!("kept with the project: {n}"));
    kept.notes.iter().for_each(|n| eprintln!("warning: {n}"));
    Ok(kept)
}

/// Packs of parts outside of the program: which there are, and adding and removing them.
fn packs(words: &[&str]) -> Outcome {
    let outside = Outside::of_user().ok_or("no folder for own parts is known")?;
    let (all, wrong) = outside.all();
    wrong.iter().for_each(|w| eprintln!("warning: {w}"));
    let show = |a: &ecad_library::outside::Added| {
        let count = |l: &[PackedLibrary]| l.iter().map(|l| l.parts.len()).sum::<usize>();
        let (size, here) = a.size();
        let mb = |n: usize| n as f64 / 1e6;
        let about = &a.pack.about;
        println!("{}  {}", about.name, a.address);
        let (symbols, footprints) = (count(&a.pack.symbols), count(&a.pack.footprints));
        println!("  {symbols} symbols, {footprints} footprints, licence: {}", about.licence);
        if !about.credits.is_empty() {
            println!("  by {}", about.credits);
        }
        println!("  {:.2} of {:.2} MB are on this computer", mb(here), mb(size));
    };
    let named = |name: &str| -> Result<Vec<_>, Box<dyn Error>> {
        let path = std::path::absolute(name).unwrap_or_default();
        let is_it = |a: &&ecad_library::outside::Added| {
            a.pack.about.name == name || a.address == name || Path::new(&a.address) == path
        };
        let found: Vec<_> = all.iter().filter(is_it).collect();
        if found.is_empty() { Err(format!("there is no pack {name}").into()) } else { Ok(found) }
    };
    match words {
        [] if all.is_empty() => println!("no packs; add one with: ecad parts packs add ADDRESS"),
        [] => all.iter().for_each(show),
        ["add", addresses @ ..] if !addresses.is_empty() => {
            for address in addresses {
                let added = outside.add(address)?;
                show(&added);
                let mine = |l: &&Library| {
                    l.pack.as_ref().is_some_and(|p| std::sync::Arc::ptr_eq(p, &added.pack))
                };
                let all = Libraries::for_project(Path::new("."));
                let shown = |list: &[Library]| -> Vec<String> {
                    list.iter().filter(mine).map(|l| l.name.clone()).collect()
                };
                let all = [
                    (&added.pack.symbols, shown(&all.symbols)),
                    (&added.pack.footprints, shown(&all.footprints)),
                ];
                for (own, shown) in all {
                    for hidden in own.iter().filter(|l| !shown.contains(&l.name)) {
                        eprintln!(
                            "note: {} is not used, as there is another library of this name",
                            hidden.name
                        );
                    }
                }
            }
        }
        ["load", names @ ..] if !names.is_empty() => {
            for name in names {
                for added in named(name)? {
                    added.load_all()?;
                    show(added);
                }
            }
        }
        ["remove", names @ ..] if !names.is_empty() => {
            for name in names {
                for added in named(name)? {
                    outside.remove(&added.address)?;
                    println!("removed {}", added.address);
                }
            }
        }
        _ => return Err("say: ecad parts packs add ADDRESS, load NAME or remove NAME".into()),
    }
    Ok(ExitCode::SUCCESS)
}

/// Makes a pack of the own parts for others.
fn share(words: &[&str]) -> Outcome {
    let (mut file, mut libraries, mut about) = (None, Vec::new(), About::default());
    let mut folder = None;
    let mut words = words.iter();
    while let Some(&word) = words.next() {
        let mut next = || words.next().copied().ok_or(format!("{word} needs a value"));
        match word {
            "--name" => about.name = next()?.to_owned(),
            "--licence" | "--license" => about.licence = next()?.to_owned(),
            "--credits" => about.credits = next()?.to_owned(),
            "--library" => libraries.push(next()?.to_owned()),
            "--from" => folder = Some(next()?),
            w if w.starts_with("--") => return Err(format!("unknown option {w}").into()),
            w if file.is_none() => file = Some(w),
            _ => return Err("one file is enough".into()),
        }
    }
    let file = Path::new(file.ok_or("name the file to write, for example my-parts.pack")?);
    if about.licence.is_empty() {
        return Err("others need to know what they may do with the parts: \
                    add for example --licence CC0-1.0 or --licence CC-BY-4.0"
            .into());
    }
    if about.name.is_empty() {
        about.name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    }
    let store = match folder {
        Some(f) => Store::at(std::path::absolute(f)?),
        None => Store::of_user().ok_or("no folder for own parts is known: use --from FOLDER")?,
    };
    let shared = store.share(&libraries, about)?;
    shared.notes.iter().for_each(|n| eprintln!("note: {n}"));
    if shared.symbols + shared.footprints == 0 {
        return Err("there are no parts to share".into());
    }
    std::fs::write(file, &shared.bytes)?;
    println!(
        "{}: {} symbols, {} footprints, {} 3D files, {:.2} MB",
        file.display(),
        shared.symbols,
        shared.footprints,
        shared.models,
        shared.bytes.len() as f64 / 1e6
    );
    Ok(ExitCode::SUCCESS)
}

/// Looks through all libraries, those inside the program included.
fn find(words: &[&str]) -> Outcome {
    let (mut footprints, mut folder, mut query) = (false, ".", Vec::new());
    let mut words = words.iter();
    while let Some(&word) = words.next() {
        match word {
            "--footprints" => footprints = true,
            "--project" => folder = words.next().ok_or("--project needs a folder")?,
            w if w.starts_with("--") => return Err(format!("unknown option {w}").into()),
            w => query.push(w),
        }
    }
    let query = Query::new(&query.join(" "));
    if query.is_empty() {
        return Err("what are you looking for?".into());
    }
    let libraries = Libraries::for_project(Path::new(folder));
    libraries.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    let list = if footprints { &libraries.footprints } else { &libraries.symbols };
    let read = |l: &Library| -> Vec<(String, SymbolInfo, Searchable)> {
        let all = if footprints { l.footprint_infos() } else { l.symbol_infos() };
        let all = all.unwrap_or_else(|e| {
            eprintln!("warning: {e}");
            Vec::new()
        });
        let entry = |(name, info): (String, SymbolInfo)| {
            let id = format!("{}:{name}", l.name);
            let text = Searchable::new(&id, &info);
            (id, info, text)
        };
        all.into_iter().map(entry).collect()
    };
    let all: Vec<_> =
        list.par_iter().filter(|l| !l.disabled && !l.hidden).flat_map_iter(read).collect();
    let search = |query: &Query| {
        let score = |(id, info, text): &'_ (String, SymbolInfo, Searchable)| {
            Some((query.score(text)?, id.clone(), info.clone()))
        };
        let mut hits: Vec<_> = all.par_iter().filter_map(score).collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        hits
    };
    let mut hits = search(&query);
    if hits.is_empty() {
        hits = search(&query.loose());
    }
    for (_, id, info) in hits.iter().take(SHOWN) {
        println!("{id}\t{}", info.description);
    }
    match hits.len() {
        0 => eprintln!("nothing found among {} parts", all.len()),
        n if n > SHOWN => eprintln!("the best {SHOWN} of {n}"),
        _ => {}
    }
    Ok(if hits.is_empty() { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

/// Where parts go, and what happens to one of the same name.
struct Goal<'a> {
    folder: Option<&'a str>,
    same: Same,
}

impl Goal<'_> {
    fn store(&self, found: &Found) -> Outcome {
        let store = match self.folder {
            Some(f) => Store::at(std::path::absolute(f)?),
            None => Store::of_user().ok_or("no folder for own parts is known: use --to FOLDER")?,
        };
        found.left_out.iter().for_each(|l| eprintln!("left out: {}: {}", l.file, l.why));
        found.notes.iter().for_each(|n| eprintln!("note: {n}"));
        let added = store.add(found, self.same)?;
        added.iter().for_each(|a| println!("{}", line(a)));
        if added.is_empty() {
            return Err("there is no part in it".into());
        }
        Ok(ExitCode::SUCCESS)
    }
}

fn line(a: &Added) -> String {
    let mut line = a.name.clone();
    if let Some(f) = a.footprint.as_ref().filter(|f| **f != a.name) {
        line += &format!("  with {f}");
    }
    if !a.models.is_empty() {
        line += "  and a 3D model";
    }
    if a.was_there {
        line += "  (was there already)";
    }
    if !a.without_pad.is_empty() {
        line += &format!("\n  pins without a pad: {}", a.without_pad.join(", "));
    }
    line
}

fn add(words: &[&str]) -> Outcome {
    let (mut found, mut any) = (Found::default(), false);
    let mut goal = Goal { folder: None, same: Same::KeepBoth };
    let mut words = words.iter();
    while let Some(&word) = words.next() {
        match word {
            "--replace" => goal.same = Same::Replace,
            "--to" => goal.folder = Some(words.next().ok_or("--to needs a folder")?),
            w if w.starts_with("--") => return Err(format!("unknown option {w}").into()),
            file => {
                std::fs::metadata(file).map_err(|e| format!("{file}: {e}"))?;
                found.open(Path::new(file));
                any = true;
            }
        }
    }
    if !any {
        return Err("which file? A zip, a library, a symbol or a footprint".into());
    }
    goal.store(&found)
}

fn make(words: &[&str]) -> Outcome {
    let mut goal = Goal { folder: None, same: Same::KeepBoth };
    let mut symbol = Symbol::default();
    let (mut pins, mut package, mut density) = (None, None, Density::default());
    let mut column = 0;
    let mut answers: HashMap<&str, &str> = HashMap::new();
    let mut words = words.iter();
    while let Some(&word) = words.next() {
        let mut next = || words.next().copied().ok_or(format!("{word} needs a value"));
        match word {
            "--pins" => pins = Some(next()?),
            "--column" => {
                let n: usize = next()?.parse()?;
                column = n.checked_sub(1).ok_or("columns are counted from 1")?;
            }
            "--package" => package = Some(next()?),
            "--footprint" => next()?.clone_into(&mut symbol.footprint),
            "--description" => next()?.clone_into(&mut symbol.description),
            "--keywords" => next()?.clone_into(&mut symbol.keywords),
            "--datasheet" => next()?.clone_into(&mut symbol.datasheet),
            "--reference" => next()?.clone_into(&mut symbol.reference),
            "--small-pads" => density = Density::Least,
            "--large-pads" => density = Density::Most,
            "--replace" => goal.same = Same::Replace,
            "--to" => goal.folder = Some(next()?),
            w if w.starts_with("--") => return Err(format!("unknown option {w}").into()),
            w => match w.split_once('=') {
                Some((key, value)) => drop(answers.insert(key, value)),
                None if symbol.name.is_empty() => w.clone_into(&mut symbol.name),
                None => return Err(format!("what is {w}? Dimensions look like pitch=1.27").into()),
            },
        }
    }
    let made = match package {
        Some(name) => {
            let form = Form::named(name)
                .ok_or(format!("{name} is no known package: see ecad parts packages"))?;
            let known = |key: &str| form.fields().iter().any(|f| f.key == key);
            if let Some(key) = answers.keys().find(|k| !known(k)) {
                let all: Vec<_> = form.fields().iter().map(|f| f.key).collect();
                return Err(format!("{name} has no {key}, but {}", all.join(", ")).into());
            }
            let get = |key: &str| answers.get(key).copied().unwrap_or_default();
            Some(ecad_casing::footprint(form, name, density, get)?)
        }
        None if !answers.is_empty() => return Err("dimensions need a --package".into()),
        None => None,
    };
    let mut found = Found::default();
    if let Some(file) = pins {
        symbol.pins = read_pins(file, column)?;
        if let Some(made) = &made {
            let lone = match_pads(&mut symbol.pins, made);
            if !lone.pads.is_empty() {
                eprintln!("pads without a pin: {}", lone.pads.join(", "));
            }
            symbol.footprint.clone_from(&made.name);
        }
        let guessed = symbol.pins.iter().filter(|p| !p.is_kind_given);
        let guessed: Vec<_> =
            guessed.map(|p| format!("{} {} {}", p.number, p.name, p.kind.in_file())).collect();
        if !guessed.is_empty() {
            eprintln!("kinds taken from the names of pins, check them: {}", guessed.join(", "));
        }
        found.add("made.kicad_sym", symbol.make()?.text.as_bytes());
    } else if made.is_none() {
        return Err("a part needs --pins, a --package or both".into());
    }
    if let Some(made) = made {
        found.add(&format!("{}.kicad_mod", made.name), made.text.as_bytes());
    }
    goal.store(&found)
}

/// Parts out of the data sheets themselves. Each thing that was not found twice is told.
fn read_sheets(words: &[&str]) -> Outcome {
    let mut goal = Goal { folder: None, same: Same::KeepBoth };
    let (mut files, mut only_look, mut density) = (Vec::new(), false, Density::default());
    let mut words = words.iter();
    while let Some(&word) = words.next() {
        match word {
            "--look" => only_look = true,
            "--small-pads" => density = Density::Least,
            "--large-pads" => density = Density::Most,
            "--replace" => goal.same = Same::Replace,
            "--to" => goal.folder = Some(words.next().ok_or("--to needs a folder")?),
            w if w.starts_with("--") => return Err(format!("unknown option {w}").into()),
            w => files.push(w),
        }
    }
    if files.is_empty() {
        return Err("which data sheet? Name one PDF or more".into());
    }
    let mut found = Found::default();
    for file in files {
        let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
        let pages = ecad_datasheet::read(bytes).map_err(|e| format!("{file}: {e}"))?;
        let all = ecad_datasheet::make::parts(&pages, density);
        if all.is_empty() {
            eprintln!("{file}: no table or drawing of pins was found");
        }
        for part in &all {
            println!("{}", about(part));
            for (name, text) in part.files() {
                found.add(&name, text.as_bytes());
            }
        }
    }
    if only_look { Ok(ExitCode::SUCCESS) } else { goal.store(&found) }
}

/// How long to wait for a data sheet, in seconds.
const PATIENCE: u64 = 900;

/// Opens the page with the data sheet of a part, waits until the person has saved it, and makes
/// the part from it.
fn get(words: &[&str]) -> Outcome {
    let mut goal = Goal { folder: None, same: Same::KeepBoth };
    let (mut order, mut only_link, mut from) = (None, false, sheet::downloads());
    let mut words = words.iter();
    while let Some(&word) = words.next() {
        match word {
            "--link" => only_link = true,
            "--from" => from = Some(words.next().ok_or("--from needs a folder")?.into()),
            "--replace" => goal.same = Same::Replace,
            "--to" => goal.folder = Some(words.next().ok_or("--to needs a folder")?),
            w if w.starts_with("--") => return Err(format!("unknown option {w}").into()),
            w if order.is_none() => order = Some(w),
            w => return Err(format!("one part at a time, not also {w}").into()),
        }
    }
    let order = order.ok_or("which part? Name its order number, such as TPS54331DR")?;
    let page = sheet::page(order);
    if only_link {
        println!("{page}");
        return Ok(ExitCode::SUCCESS);
    }
    let folder = from.ok_or("where does the browser save files? Say it with --from FOLDER")?;
    let mut wait = Awaited::new(order, folder);
    if open_page(&page).is_err() {
        eprintln!("the browser did not open");
    }
    eprintln!("{page}\nsave the data sheet of {order} in {}", wait.folder.display());
    for _ in 0..PATIENCE {
        std::thread::sleep(std::time::Duration::from_secs(1));
        for file in wait.look() {
            let name = file.display();
            let pages = match std::fs::read(&file).map(ecad_datasheet::read) {
                Ok(Ok(pages)) => pages,
                Ok(Err(e)) => {
                    eprintln!("{name}: {e}");
                    continue;
                }
                Err(e) => {
                    eprintln!("{name}: {e}");
                    continue;
                }
            };
            let all = ecad_datasheet::make::parts(&pages, Density::default());
            let mine = ecad_datasheet::make::ordered(&pages, order, all);
            if mine.is_empty() {
                eprintln!("{name}: {order} was not found in it, waiting for another");
                continue;
            }
            let mut found = Found::default();
            for part in &mine {
                println!("{}", about(part));
                part.files().iter().for_each(|(name, text)| found.add(name, text.as_bytes()));
            }
            return goal.store(&found);
        }
    }
    Err(format!("no data sheet of {order} came to {}", wait.folder.display()).into())
}

fn open_page(page: &str) -> std::io::Result<()> {
    let program = match () {
        () if cfg!(windows) => "explorer",
        () if cfg!(target_os = "macos") => "open",
        () => "xdg-open",
    };
    std::process::Command::new(program).arg(page).stderr(std::process::Stdio::null()).spawn()?;
    Ok(())
}

fn about(part: &Ready) -> String {
    let pages: Vec<String> = part.pages.iter().map(usize::to_string).collect();
    let package = if part.package.is_empty() { "package unknown" } else { &part.package };
    let pins = part.pins.len();
    let mut text = format!("{} {package}, {pins} pins, pages {}", part.name, pages.join(" and "));
    if part.open.is_empty() {
        text += ": checked twice";
    }
    for open in &part.open {
        text += &format!("\n    look at this: {open}");
    }
    text
}

fn read_pins(file: &str, column: usize) -> Result<Vec<ecad_package::Pin>, Box<dyn Error>> {
    let mut text = String::new();
    match file {
        "-" => drop(std::io::stdin().read_to_string(&mut text)?),
        file => text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?,
    }
    let table = PinTable::read(&text, column);
    for (line, text) in &table.left_out {
        eprintln!("line {line} has no pin: {text}");
    }
    if table.packages.len() > 1 {
        let names = table.packages.join(", ");
        eprintln!("the table has numbers for {names}: --column says which to take");
    }
    if table.pins.is_empty() {
        return Err("there are no pins in the table. Each line needs a number and a name".into());
    }
    Ok(table.pins)
}

fn packages() -> Outcome {
    for form in Form::ALL {
        println!("{}  {}", form.name(), form.about());
        for f in form.fields() {
            let example = if f.example.is_empty() {
                String::new()
            } else {
                format!(", such as {}", f.example)
            };
            let free = if f.is_needed { "" } else { " (can be left out)" };
            println!("    {:<9} {}{example}{free}", f.key, f.label);
        }
    }
    println!("All in millimetres. A size can have limits: 5.8..6.2 or 6.0±0.2.");
    println!("Names that end the same mean the same: --package TSSOP asks what SOIC does.");
    Ok(ExitCode::SUCCESS)
}
