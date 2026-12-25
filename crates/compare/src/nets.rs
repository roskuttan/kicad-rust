//! Compares the nets and components of schematics with those KiCad finds.
//!
//! `ecad-compare --nets FOLDER...` takes every schematic with a project next to it, and those
//! without one that no other schematic in the folder uses. With `--saved`, it reads the `.net`
//! files next to the schematics instead of running KiCad.

use ecad_schematic::{Design, Nets, Page};
use ecad_sexpr::{Doc, Kind, NodeId};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

type Pad = (String, String);

#[derive(Default)]
struct Outcome {
    nets: usize,
    pads: usize,
    /// Nets that have other pads than in KiCad.
    wrong: Vec<String>,
    /// Nets with the right pads and another name.
    names: Vec<String>,
    /// What is different about components.
    parts: Vec<String>,
}

/// Every schematic below `path` that is not just a page of another one.
pub fn find(path: &Path, out: &mut Vec<PathBuf>) {
    let Ok(dir) = std::fs::read_dir(path) else { return out.push(path.to_owned()) };
    let mut entries: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    entries.sort();
    entries.iter().filter(|e| e.is_dir()).for_each(|e| find(e, out));
    let pages = entries.iter().filter(|e| e.extension().is_some_and(|x| x == "kicad_sch"));
    let (tops, others): (Vec<_>, Vec<_>) =
        pages.partition(|p| p.with_extension("kicad_pro").exists());
    out.extend(tops.into_iter().cloned());
    let mut used = HashSet::new();
    for p in &entries {
        let page = std::fs::read_to_string(p).ok().and_then(|t| Page::parse(t).ok());
        used.extend(page.iter().flat_map(|p| &p.sheets).map(|s| path.join(&s.file)));
    }
    out.extend(others.into_iter().filter(|p| !used.contains(*p)).cloned());
}

pub fn run(files: &[PathBuf], newest: u32, saved: bool) -> ExitCode {
    let results: Vec<_> = files
        .par_iter()
        .with_max_len(1)
        .map(|f| (f, compare(f, newest, saved)))
        .collect();
    let (mut checked, mut right, mut named, mut nets, mut pads, mut listed) = (0, 0, 0, 0, 0, 0);
    for (file, result) in &results {
        match result {
            Ok(None) => {}
            Err(e) => println!("{}: {e}", file.display()),
            Ok(Some(o)) => {
                checked += 1;
                nets += o.nets;
                pads += o.pads;
                right += o.wrong.is_empty() as usize;
                named += (o.wrong.is_empty() && o.names.is_empty()) as usize;
                listed += o.parts.is_empty() as usize;
                if !o.parts.is_empty() {
                    println!("{}: components differ", file.display());
                }
                for line in o.parts.iter().take(6) {
                    println!("    {line}");
                }
                if !o.wrong.is_empty() || !o.names.is_empty() {
                    let (w, n) = (o.wrong.len(), o.names.len());
                    println!("{}: {w} nets differ, {n} have another name", file.display());
                }
                for line in o.wrong.iter().chain(&o.names).take(6) {
                    println!("    {line}");
                }
            }
        }
    }
    println!("{checked} schematics with {nets} nets and {pads} pads");
    println!("{right} connect the same, {named} also have the same names, {listed} the same components");
    if named == checked && listed == checked { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

type Compared = Result<Option<Outcome>, Box<dyn Error + Send + Sync>>;

fn compare(file: &Path, newest: u32, saved: bool) -> Compared {
    let netlist = file.with_extension("net");
    if saved && !netlist.exists() {
        return Ok(None);
    }
    let design = Design::load(file)?;
    if design.pages.iter().any(|(_, p)| p.version > newest) {
        return Ok(None);
    }
    let ours = Nets::new(&design).to_netlist(&design);
    let theirs = match saved {
        true => std::fs::read_to_string(netlist)?,
        false => String::from_utf8(export(file, "kicadsexpr")?)?,
    };
    let parts = differing_parts(&ours, &theirs)?;
    let (ours, theirs) = (pads(&ours)?, pads(&theirs)?);
    // Unnumbered parts share their pads' names, so only whole nets can be compared.
    let by_pads = |nets: &BTreeMap<String, BTreeSet<Pad>>| {
        let mut all: BTreeMap<BTreeSet<Pad>, BTreeSet<String>> = BTreeMap::new();
        for (name, pads) in nets {
            all.entry(pads.clone()).or_default().insert(name.clone());
        }
        all
    };
    let show = |pads: &BTreeSet<Pad>| {
        let some: Vec<_> = pads.iter().take(6).map(|(r, p)| format!("{r}.{p}")).collect();
        format!("{}{}", some.join(" "), if pads.len() > 6 { " ..." } else { "" })
    };
    let mut o = Outcome { nets: theirs.len(), parts, ..Outcome::default() };
    o.pads = theirs.values().map(BTreeSet::len).sum();
    let (ours, theirs) = (by_pads(&ours), by_pads(&theirs));
    for (pads, names) in &theirs {
        match ours.get(pads) {
            None => o.wrong.push(format!("only KiCad: {names:?} {}", show(pads))),
            Some(own) if own != names => o.names.push(format!("{own:?} should be {names:?}")),
            _ => {}
        }
    }
    for (pads, names) in ours.iter().filter(|(p, _)| !theirs.contains_key(*p)) {
        o.wrong.push(format!("only ours:  {names:?} {}", show(pads)));
    }
    Ok(Some(o))
}

/// The netlist that KiCad writes in one of its formats.
pub fn export(file: &Path, format: &str) -> Result<Vec<u8>, Box<dyn Error + Send + Sync>> {
    let unique = file.to_string_lossy().bytes().fold(0u64, |h, b| h.wrapping_mul(31) + b as u64);
    let out = std::env::temp_dir().join(format!("ecad-{}-{unique:x}.net", std::process::id()));
    let mut command = crate::kicad();
    let output = command
        .args(["sch", "export", "netlist", "--format", format, "-o"])
        .arg(&out)
        .arg(file)
        .output()?;
    let text = std::fs::read(&out);
    let _ = std::fs::remove_file(&out);
    text.map_err(|_| {
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        format!("KiCad failed: {}", said.lines().last().unwrap_or("")).into()
    })
}

/// Every difference between the components of two netlists.
fn differing_parts(
    ours: &str,
    theirs: &str,
) -> Result<Vec<String>, Box<dyn Error + Send + Sync>> {
    let (ours, theirs) = (parts(ours)?, parts(theirs)?);
    let references: BTreeSet<_> = ours.keys().chain(theirs.keys()).collect();
    let mut all = Vec::new();
    for r in references {
        let empty = BTreeSet::new();
        let (own, other) = (ours.get(r).unwrap_or(&empty), theirs.get(r).unwrap_or(&empty));
        all.extend(other.difference(own).map(|f| format!("{r}: only KiCad: {f}")));
        all.extend(own.difference(other).map(|f| format!("{r}: only ours:  {f}")));
    }
    Ok(all)
}

/// The lines about each component. Those with the same reference are put together.
type Parts = BTreeMap<String, BTreeSet<String>>;

fn parts(netlist: &str) -> Result<Parts, Box<dyn Error + Send + Sync>> {
    fn words(doc: &Doc, n: NodeId, out: &mut Vec<String>) {
        for c in doc.children(n) {
            match doc.kind(c) {
                Kind::List => words(doc, c, out),
                _ => out.push(doc.text(c).into_owned()),
            }
        }
    }
    let doc = Doc::parse(netlist)?;
    let mut all = Parts::new();
    let list = doc.find(doc.root(), "components").ok_or("no components")?;
    for c in doc.find_all(list, "comp") {
        let reference = doc.find(c, "ref").and_then(|r| doc.arg(r, 0));
        let reference = reference.map_or(String::new(), |a| doc.text(a).into_owned());
        let lines = all.entry(reference).or_default();
        for n in doc.args(c) {
            let head = doc.head(n).unwrap_or("");
            let of = match head {
                "fields" | "units" | "variants" => doc.args(n).collect(),
                _ => vec![n],
            };
            for n in of {
                let mut line = Vec::new();
                words(&doc, n, &mut line);
                line = line.iter().map(|w| w.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
                line.retain(|w| !w.is_empty() && w != "value");
                // The order of units on a page, and of pins in one place, is left to chance.
                if matches!(head, "tstamps" | "units") {
                    line[1..].sort();
                }
                let mut line = line.join(" ");
                // Without a project, KiCad puts the way to the file into its name.
                if line.contains("Sheetfile ../") {
                    line = format!("property name Sheetfile {}", line.rsplit('/').next().unwrap_or(""));
                }
                lines.insert(line.trim_end().to_owned());
            }
        }
    }
    for v in doc.find(doc.root(), "variants").into_iter().flat_map(|v| doc.find_all(v, "variant")) {
        let mut line = Vec::new();
        words(&doc, v, &mut line);
        all.entry("variants".to_owned()).or_default().insert(line.join(" "));
    }
    // What the pins of each component are called and are for.
    let text = |n, head| {
        let value = doc.find(n, head).and_then(|c| doc.arg(c, 0));
        value.map_or(String::new(), |a| doc.text(a).into_owned())
    };
    let nets = doc.find(doc.root(), "nets").into_iter().flat_map(|n| doc.find_all(n, "net"));
    for n in nets.flat_map(|n| doc.find_all(n, "node")) {
        let pin = format!("pin {} {} {}", text(n, "pin"), text(n, "pinfunction"), text(n, "pintype"));
        all.entry(text(n, "ref")).or_default().insert(pin);
    }
    Ok(all)
}

fn pads(netlist: &str) -> Result<BTreeMap<String, BTreeSet<Pad>>, Box<dyn Error + Send + Sync>> {
    let doc = Doc::parse(netlist)?;
    let nets = doc.find(doc.root(), "nets").ok_or("no nets")?;
    let text = |n, head| {
        let value = doc.find(n, head).and_then(|c| doc.arg(c, 0));
        value.map_or(String::new(), |a| doc.text(a).into_owned())
    };
    let pads = |net| doc.find_all(net, "node").map(|n| (text(n, "ref"), text(n, "pin"))).collect();
    let mut all: BTreeMap<String, BTreeSet<Pad>> = BTreeMap::new();
    for net in doc.find_all(nets, "net") {
        let pads: BTreeSet<Pad> = pads(net);
        all.entry(text(net, "name")).or_default().extend(pads);
    }
    Ok(all)
}
