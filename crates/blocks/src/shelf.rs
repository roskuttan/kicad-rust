//! Blocks that are kept for other projects, in a folder of the form that KiCad 9 and newer have
//! for design blocks: `Mine.kicad_blocks/Name.kicad_block/Name.kicad_sch`, with a text in
//! `Name.json`. The pages below the block lie next to it.

use crate::put::add;
use crate::{Put, Refusal, file_name};
use ecad_geom::Pt;
use ecad_schematic::{Design, Page};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

pub struct Shelf {
    folder: PathBuf,
}

/// A block on the shelf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub name: String,
    pub description: String,
    /// The schematic in it.
    pub file: PathBuf,
}

fn io_error(path: &Path) -> impl Fn(io::Error) -> Refusal + '_ {
    |e| Refusal::Read(path.to_owned(), e.to_string())
}

impl Shelf {
    /// The blocks in a folder, which is made once something is kept.
    pub fn new(folder: impl Into<PathBuf>) -> Shelf {
        Shelf { folder: folder.into() }
    }

    /// Where a person's blocks are for all projects.
    pub fn usual() -> Option<Shelf> {
        let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let data = if cfg!(windows) {
            set("APPDATA")
        } else if cfg!(target_os = "macos") {
            set("HOME").map(|h| h.join("Library/Application Support"))
        } else {
            set("XDG_DATA_HOME").or_else(|| set("HOME").map(|h| h.join(".local/share")))
        };
        Some(Shelf::new(data?.join("ecad/blocks/Mine.kicad_blocks")))
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// All blocks, by name.
    pub fn list(&self) -> Vec<Kept> {
        let entries = std::fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let mut all: Vec<Kept> = entries.filter_map(|e| Kept::read(&e.path())).collect();
        all.sort_by_key(|k| k.name.to_lowercase());
        all
    }

    pub fn find(&self, name: &str) -> Option<Kept> {
        self.list().into_iter().find(|k| k.name.eq_ignore_ascii_case(name.trim()))
    }

    /// Keeps the page of a sheet with all pages below it. One with the same name is only written
    /// over if `replace` says so.
    pub fn keep(
        &self,
        design: &Design,
        sheet: usize,
        name: &str,
        description: &str,
        replace: bool,
    ) -> Result<Kept, Refusal> {
        let file = file_name(name);
        let name = file.trim_end_matches(".kicad_sch").to_owned();
        let folder = self.folder.join(format!("{name}.kicad_block"));
        if folder.exists() && !replace {
            return Err(Refusal::Exists(folder));
        }
        let top = design.sheets[sheet].page;
        let path = format!("{}/", design.sheets[sheet].path);
        let mut pages = vec![top];
        for s in design.sheets.iter().filter(|s| s.path.starts_with(&path)) {
            if !pages.contains(&s.page) {
                pages.push(s.page);
            }
        }
        let names = flat_names(&pages, &file, |p| design.pages[p].0.as_path());
        let mut texts = Vec::new();
        for page in &pages {
            let (own, page_now) = &design.pages[*page];
            let page_new = with_names(page_now, own, |p| {
                let known = design.pages.iter().position(|(q, _)| q == p)?;
                names.get(&known).cloned()
            })?;
            texts.push((folder.join(&names[page]), page_new.doc.write(Default::default())));
        }
        std::fs::create_dir_all(&folder).map_err(io_error(&folder))?;
        for (path, text) in texts {
            std::fs::write(&path, text).map_err(io_error(&path))?;
        }
        let words = format!(
            "{{\n  \"description\": {},\n  \"fields\": {{}},\n  \"keywords\": \"\"\n}}\n",
            json(description)
        );
        let path = folder.join(format!("{name}.json"));
        std::fs::write(&path, words).map_err(io_error(&path))?;
        Kept::read(&folder).ok_or(Refusal::No("the block was not kept"))
    }

    /// Puts a block that was kept on a sheet. Its pages become pages of the design, in files next
    /// to that of the sheet. A block that is there already with the same content is used again.
    pub fn put(
        &self,
        design: &mut Design,
        sheet: usize,
        block: &Kept,
        near: Option<Pt>,
    ) -> Result<Put, Refusal> {
        let source = Design::load(&block.file)
            .map_err(|e| Refusal::Read(block.file.clone(), e.to_string()))?;
        let parent = design.sheets[sheet].page;
        let folder = design.pages[parent].0.parent().unwrap_or(Path::new("")).to_owned();
        let same = |a: &Page, b: &Page| a.uuid == b.uuid && content(a) == content(b);
        // All pages of it have to be there as they are.
        let there: Vec<Option<usize>> = (source.pages.iter())
            .map(|(_, p)| {
                let used = |(i, q): &(usize, &(PathBuf, Page))| design.is_used(*i) && same(&q.1, p);
                design.pages.iter().enumerate().find(used).map(|(i, _)| i)
            })
            .collect();
        let top = source.sheets.first().map_or(0, |s| s.page);
        if let (Some(page), true) = (there[top], there.iter().all(Option::is_some)) {
            let path = design.pages[page].0.clone();
            return add(design, sheet, &path, Vec::new(), &block.name, near);
        }
        let mut names: HashMap<usize, String> = HashMap::new();
        for (i, (path, _)) in source.pages.iter().enumerate() {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let more = (2..).map(|k| format!("{stem}_{k}.kicad_sch"));
            let name = std::iter::once(format!("{stem}.kicad_sch"))
                .chain(more)
                .find(|n| design.can_add_page(&folder.join(n)) && !names.values().any(|o| o == n));
            names.insert(i, name.unwrap_or_default());
        }
        let mut new = Vec::new();
        for (i, (path, page)) in source.pages.iter().enumerate() {
            let page = with_names(page, path, |p| {
                let known = source.pages.iter().position(|(q, _)| q == p)?;
                names.get(&known).cloned()
            })?;
            new.push((folder.join(&names[&i]), page));
        }
        let path = new[top].0.clone();
        add(design, sheet, &path, new, &block.name, near)
    }
}

impl Kept {
    fn read(folder: &Path) -> Option<Kept> {
        if folder.extension()? != "kicad_block" {
            return None;
        }
        let name = folder.file_stem()?.to_string_lossy().into_owned();
        let file = folder.join(format!("{name}.kicad_sch"));
        let words =
            std::fs::read_to_string(folder.join(format!("{name}.json"))).unwrap_or_default();
        let description = json_text(&words, "description").unwrap_or_default();
        file.is_file().then_some(Kept { name, description, file })
    }
}

/// What a page says apart from the numbers of its parts, which differ from project to project.
fn content(page: &Page) -> String {
    let mut doc = page.doc.clone();
    let root = doc.root();
    let all: Vec<_> = doc.args(root).collect();
    for n in all {
        doc.remove_where(n, |doc, c| {
            doc.head(c) == Some("instances")
                || (doc.head(c) == Some("property")
                    && doc.arg(c, 0).is_some_and(|a| {
                        matches!(&*doc.text(a), "Reference" | "Sheetfile" | "Sheet file")
                    }))
        });
    }
    doc.remove_where(root, |doc, c| {
        matches!(
            doc.head(c),
            Some(
                "version"
                    | "generator"
                    | "generator_version"
                    | "sheet_instances"
                    | "symbol_instances"
            )
        )
    });
    doc.write(Default::default()).to_string()
}

/// A file name for each page, all in one folder.
fn flat_names<'a>(
    pages: &[usize],
    first: &str,
    path: impl Fn(usize) -> &'a Path,
) -> HashMap<usize, String> {
    let mut names: HashMap<usize, String> = HashMap::new();
    for &p in pages {
        let stem = path(p).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let own = if names.is_empty() { first.to_owned() } else { format!("{stem}.kicad_sch") };
        let more = (2..).map(|k| format!("{stem}_{k}.kicad_sch"));
        let taken = |n: &String| names.values().any(|o| o.eq_ignore_ascii_case(n));
        let name = std::iter::once(own).chain(more).find(|n| !taken(n));
        names.insert(p, name.unwrap_or_default());
    }
    names
}

/// A copy of a page whose sheet symbols name other files. It has no numbers of other projects.
fn with_names(
    page: &Page,
    path: &Path,
    name: impl Fn(&Path) -> Option<String>,
) -> Result<Page, Refusal> {
    let folder = path.parent().unwrap_or(Path::new(""));
    let mut doc = page.doc.clone();
    for s in &page.symbols {
        doc.remove_where(s.node, |doc, c| doc.head(c) == Some("instances"));
    }
    for s in &page.sheets {
        doc.remove_where(s.node, |doc, c| doc.head(c) == Some("instances"));
        let file = folder.join(s.file.replace('\\', "/"));
        let file = file.canonicalize().unwrap_or(file);
        let field = s.fields.iter().find(|f| matches!(f.name.as_str(), "Sheetfile" | "Sheet file"));
        if let (Some(name), Some(field)) = (name(&file), field)
            && let Some(value) = doc.arg(field.node, 1)
        {
            doc.set_str(value, &name);
        }
    }
    let root = doc.root();
    doc.remove_where(root, |doc, c| {
        matches!(doc.head(c), Some("symbol_instances" | "sheet_instances"))
    });
    Page::from_doc(doc).map_err(|e| Refusal::Read(path.to_owned(), e.to_string()))
}

fn json(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text under a key, which is all that is needed from these files.
fn json_text(all: &str, key: &str) -> Option<String> {
    let rest = &all[all.find(&format!("\"{key}\""))? + key.len() + 2..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    loop {
        match chars.next()? {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                'u' => {
                    let code: String = chars.by_ref().take(4).collect();
                    out.extend(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32));
                }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
}
