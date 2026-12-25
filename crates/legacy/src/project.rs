//! A whole schematic: the root page, all below it, and the symbols they use.

use crate::Error;
use crate::library::{Library, Symbol, escape_name};
use crate::page::{Page, Part, Sheet};
use crate::write::{Field, Look, mm, quote};
use ecad_sexpr::{Doc, id_from};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::{self, Write};
use std::path::{Path, PathBuf};

/// The version of KiCad 9, which every later one reads.
const HEAD: &str = "(kicad_sch (version 20250114) (generator \"ecad\") (generator_version \"9.0\")";

/// A page that could not be read.
#[derive(Debug)]
pub enum Failure {
    Io(PathBuf, std::io::Error),
    Read(PathBuf, Error),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Failure::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Failure::Read(path, e) => write!(f, "{}: {e}", path.display()),
        }
    }
}

impl std::error::Error for Failure {}

/// What all pages need to know.
struct Whole<'a> {
    name: &'a str,
    symbols: Symbols,
    /// The number of each sheet by the ids on the way to it.
    numbers: HashMap<String, usize>,
}

struct File {
    path: PathBuf,
    page: Page,
    /// The file behind each sheet, if it is there.
    children: Vec<Option<usize>>,
    /// Every way to get here from the root: the new ids of the sheets, and those in the files.
    ways: Vec<Way>,
}

#[derive(Clone, Default)]
struct Way {
    new: String,
    old: Vec<String>,
}

/// Reads a `.sch` file and the pages below it, and gives them as `.kicad_sch` files with the
/// paths where KiCad would save them. Nothing is written. Pages that are missing are left out.
pub fn schematic(root: &Path) -> Result<Vec<(PathBuf, String)>, Failure> {
    let folder = root.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let folder = folder.canonicalize().map_err(|e| Failure::Io(folder.to_owned(), e))?;
    let root = folder.join(root.file_name().unwrap_or_default());
    let mut files = Vec::new();
    open(&root, &mut files)?;

    let name = root.file_stem().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let root_id = id_from(&format!("page {name}"));
    let mut seen = HashSet::new();
    let mut old_ids = Vec::new();
    for (i, file) in files.iter_mut().enumerate() {
        old_ids.push(file.page.sheets.iter().map(|s| s.id.clone()).collect());
        let mut fresh = |id: &mut String, what: &str, n: usize| {
            // Copies from other files often have the same id.
            if id.is_empty() || !seen.insert(id.clone()) {
                *id = id_from(&format!("{name} {i} {what} {n} {id}"));
            }
        };
        for (n, s) in file.page.sheets.iter_mut().enumerate() {
            fresh(&mut s.id, "sheet", n);
        }
        for (n, p) in file.page.parts.iter_mut().enumerate() {
            fresh(&mut p.id, "part", n);
        }
    }
    let mut numbers = HashMap::new();
    let start = Way { new: format!("/{root_id}"), old: Vec::new() };
    walk(&mut files, &old_ids, 0, start, &mut Vec::new(), &mut numbers);
    let whole = Whole { name: &name, symbols: Symbols::beside(&root), numbers };

    let write = |(i, f): (usize, &File)| {
        let id = if i == 0 { root_id.clone() } else { id_from(&format!("page {name} {i}")) };
        (f.path.with_extension("kicad_sch"), write_page(f, &id, i == 0, &whole))
    };
    Ok(files.iter().enumerate().map(write).collect())
}

fn open(path: &Path, files: &mut Vec<File>) -> Result<usize, Failure> {
    if let Some(i) = files.iter().position(|f| f.path == path) {
        return Ok(i);
    }
    let bytes = std::fs::read(path).map_err(|e| Failure::Io(path.to_owned(), e))?;
    let page = Page::parse(&text_of(bytes)).map_err(|e| Failure::Read(path.to_owned(), e))?;
    let folder = path.parent().unwrap_or(Path::new("")).to_owned();
    let below: Vec<_> = page.sheets.iter().map(|s| s.file.replace('\\', "/")).collect();
    let here = files.len();
    let (children, ways) = (Vec::new(), Vec::new());
    files.push(File { path: path.to_owned(), page, children, ways });
    for file in below {
        let path = folder.join(file).with_extension("sch");
        let child = match open(&path.canonicalize().unwrap_or(path), files) {
            Ok(i) => Some(i),
            Err(Failure::Io(..)) => None,
            Err(e) => return Err(e),
        };
        files[here].children.push(child);
    }
    Ok(here)
}

/// The oldest files are not in UTF-8.
fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect())
}

fn walk(
    files: &mut [File],
    old_ids: &[Vec<String>],
    i: usize,
    way: Way,
    above: &mut Vec<usize>,
    numbers: &mut HashMap<String, usize>,
) {
    // A page inside itself has no end.
    if above.contains(&i) {
        return;
    }
    numbers.insert(way.new.clone(), numbers.len() + 1);
    files[i].ways.push(way.clone());
    above.push(i);
    let sheets = &files[i].page.sheets;
    let mut order: Vec<usize> = (0..sheets.len()).collect();
    order.sort_by_key(|&n| (sheets[n].at, &sheets[n].id));
    for n in order {
        let Some(child) = files[i].children[n] else { continue };
        let mut next = way.clone();
        write!(next.new, "/{}", files[i].page.sheets[n].id).unwrap();
        next.old.push(old_ids[i][n].clone());
        walk(files, old_ids, child, next, above, numbers);
    }
    above.pop();
}

/// The libraries of an old project.
struct Symbols {
    /// All symbols that the schematic used when it was saved. It is the best source, because the
    /// libraries may have changed since.
    cache: Library,
    /// From the table of the project, by name.
    named: HashMap<String, Library>,
    /// Others in the folder.
    loose: Vec<Library>,
}

impl Symbols {
    fn beside(root: &Path) -> Symbols {
        let folder = root.parent().unwrap_or(Path::new(""));
        let read = |path: &Path| {
            let text = text_of(std::fs::read(path).ok()?);
            let notes = std::fs::read(path.with_extension("dcm")).ok().map(text_of);
            Library::parse(&text, notes.as_deref()).ok()
        };
        let stem = root.file_stem().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let caches = ["-cache.lib", ".cache.lib"].map(|end| folder.join(format!("{stem}{end}")));
        let cache = caches.iter().find_map(|p| read(p)).unwrap_or_default();

        let table = std::fs::read_to_string(folder.join("sym-lib-table")).unwrap_or_default();
        let mut named = HashMap::new();
        if let Ok(doc) = Doc::parse(table) {
            for row in doc.find_all(doc.root(), "lib") {
                let word = |head| {
                    let n = doc.arg(doc.find(row, head)?, 0)?;
                    Some(doc.text(n).into_owned())
                };
                let (Some(name), Some(place)) = (word("name"), word("uri")) else { continue };
                let place = place.replace("${KIPRJMOD}", &folder.to_string_lossy());
                if place.ends_with(".lib") {
                    named.extend(read(&folder.join(place)).map(|l| (name, l)));
                }
            }
        }

        let all =
            std::fs::read_dir(folder).into_iter().flatten().filter_map(|f| Some(f.ok()?.path()));
        let is_lib = |p: &PathBuf| p.extension().is_some_and(|e| e == "lib") && !caches.contains(p);
        let loose: BTreeSet<_> = all.filter(is_lib).collect();
        let loose = loose.iter().filter_map(|p| read(p)).collect();
        Symbols { cache, named, loose }
    }

    /// Also gives the name that the library has for it.
    fn find(&self, id: &str) -> Option<(&Symbol, String)> {
        let (library, name) = id.split_once(':').unwrap_or(("", id));
        let joined = id.replacen(':', "_", 1);
        let of = |l: &'_ Library, name: &str| l.find(name).is_some().then(|| name.to_owned());
        if let Some(name) = of(&self.cache, &joined).or_else(|| of(&self.cache, name)) {
            return Some((self.cache.find(&name)?, name));
        }
        let mut others = self.named.get(library).into_iter().chain(&self.loose);
        others.find_map(|l| Some((l.find(name)?, name.to_owned())))
    }
}

fn write_page(f: &File, id: &str, is_root: bool, whole: &Whole) -> String {
    let page = &f.page;
    let mut out = format!("{HEAD} (uuid \"{id}\")\n{}\n{}\n", page.paper, page.title);
    let used: BTreeSet<&str> = page.parts.iter().map(|p| p.symbol.as_str()).collect();
    let found: HashMap<&str, (&Symbol, String)> =
        used.iter().filter_map(|id| Some((*id, whole.symbols.find(id)?))).collect();
    out.push_str("(lib_symbols\n");
    for id in &used {
        if let Some((symbol, name)) = found.get(id) {
            out.push_str(&symbol.write(id, name));
        }
    }
    out.push_str(")\n");
    for alias in &page.aliases {
        writeln!(out, "{alias}").unwrap();
    }
    for (n, item) in page.items.iter().enumerate() {
        put(&mut out, item, &format!("{id} item {n}"));
    }
    for part in &page.parts {
        let net = found.get(part.symbol.as_str()).and_then(|(s, _)| s.net());
        write_part(&mut out, part, net, &f.ways, whole.name);
    }
    for sheet in &page.sheets {
        write_sheet(&mut out, sheet, &f.ways, whole);
    }
    if is_root {
        out.push_str("(sheet_instances (path \"/\" (page \"1\")))\n");
    }
    out.push_str(")\n");
    out
}

/// Writes an item with an id made from this name.
fn put(out: &mut String, item: &str, name: &str) {
    // The place for the id is the only one outside of quotes.
    let mut is_inside = false;
    let mut is_escaped = false;
    for c in item.chars() {
        match c {
            '@' if !is_inside => write!(out, "(uuid \"{}\")", id_from(name)).unwrap(),
            c => out.push(c),
        }
        is_inside ^= c == '"' && !is_escaped;
        is_escaped = c == '\\' && !is_escaped;
    }
    out.push('\n');
}

fn write_part(out: &mut String, part: &Part, net: Option<&str>, ways: &[Way], project: &str) {
    let symbol = match part.symbol.split_once(':') {
        Some((library, name)) => format!("{library}:{}", escape_name(name)),
        None => escape_name(&part.symbol),
    };
    // The numbers for the root are in the part itself.
    let own = (part.fields[0].text.as_str(), part.unit);
    let place = |way: &Way| {
        let place = part.places.iter().find(|p| p.path == way.old && !p.path.is_empty());
        place.map_or(own, |p| (&p.reference, p.unit))
    };
    let (reference, unit) = ways.first().map_or(own, place);
    let ([x, y], turn) = (part.at.map(mm), part.turn);
    write!(out, "(symbol (lib_id {}) (at {x} {y} {turn} (unit {})", quote(&symbol), unit).unwrap();
    if part.body > 1 {
        write!(out, " (convert {})", part.body).unwrap();
    }
    write!(out, " (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no)").unwrap();
    writeln!(out, " (uuid \"{}\")", part.id).unwrap();
    for f in &part.fields {
        let mut f = f.clone();
        match (f.name.as_str(), net) {
            ("Reference", _) => f.text = reference.to_owned(),
            ("Value", Some(net)) => f.text = net.to_owned(),
            _ => {}
        }
        writeln!(out, "{}", f.write()).unwrap();
    }
    write!(out, "(instances (project {}", quote(project)).unwrap();
    for way in ways {
        let (reference, unit) = place(way);
        let (path, reference) = (quote(&way.new), quote(reference));
        write!(out, " (path {path} (reference {reference}) (unit {unit}))").unwrap();
    }
    out.push_str(")))\n");
}

/// Port of `SCH_SHEET::AutoplaceFields`, because the old files do not say where the texts are.
fn write_sheet(out: &mut String, sheet: &Sheet, ways: &[Way], whole: &Whole) {
    const EDGE: i32 = 762 + 4;
    let ([x, y], [w, h]) = (sheet.at, sheet.size);
    let ([a, b], [c, d]) = ([x, y].map(mm), [w, h].map(mm));
    write!(
        out,
        "(sheet (at {a} {b}) (size {c} {d}) (exclude_from_sim no) (in_bom yes) (on_board yes)"
    )
    .unwrap();
    out.push_str(
        " (dnp no) (fields_autoplaced yes) (stroke (width 0) (type solid)) (fill (color 0 0 0 0))",
    );
    writeln!(out, " (uuid \"{}\")", sheet.id).unwrap();
    let file = Path::new(&sheet.file.replace('\\', "/")).with_extension("kicad_sch");
    let texts = [("Sheetname", sheet.name.clone()), ("Sheetfile", file.to_string_lossy().into())];
    let above = EDGE + sheet.sizes[0] / 2;
    let below = EDGE + (sheet.sizes[1] as f64 * 0.4).round() as i32;
    let at = match sheet.is_upright {
        true => [[x - above, y + h], [x + w + below, y + h]],
        false => [[x, y - above], [x, y + h + below]],
    };
    for (i, (name, text)) in texts.into_iter().enumerate() {
        let mut look = Look::sized(sheet.sizes[i]);
        (look.across, look.upright) = (Some('L'), Some(['B', 'T'][i]));
        let name = name.to_owned();
        let field = Field { name, text, at: at[i], turned: sheet.is_upright, look };
        writeln!(out, "{}", field.write()).unwrap();
    }
    for (n, pin) in sheet.pins.iter().enumerate() {
        put(out, pin, &format!("{} pin {n}", sheet.id));
    }
    write!(out, "(instances (project {}", quote(whole.name)).unwrap();
    for way in ways {
        let number = whole.numbers.get(&format!("{}/{}", way.new, sheet.id));
        let number = number.map_or(String::new(), usize::to_string);
        write!(out, " (path {} (page \"{number}\"))", quote(&way.new)).unwrap();
    }
    out.push_str(")))\n");
}
