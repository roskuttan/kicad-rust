//! Does it, and says what came of it.

use crate::libraries;
use crate::look::{Design, Plan};
use ecad_formats::{Goal, Imported, Level, free_folder, import};
use ecad_parts::{LeftOut, Store};
use rayon::prelude::*;
use std::any::Any;
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Large boards take much memory, so not too many at once.
const MOST_AT_ONCE: usize = 4;
/// What came of all of it, in the folder with the projects.
const NOTES: &str = "import-notes.txt";
const STACK: usize = 32 << 20;

/// How far it is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Progress {
    /// Designs and libraries that are done.
    pub done: usize,
    pub total: usize,
    /// The last one of them.
    pub last: String,
}

/// What came of a plan.
#[derive(Debug, Default)]
pub struct Done {
    /// The folder with all projects.
    pub folder: PathBuf,
    /// Each design with its project, or why there is none.
    pub designs: Vec<(Design, Result<Imported, String>)>,
    pub libraries: Vec<LibraryDone>,
    /// Why the libraries could not be stored.
    pub library_error: Option<String>,
    /// What could not be brought over, with the reason.
    pub left: Vec<(PathBuf, String)>,
}

/// A library that is one of the user's own now.
#[derive(Clone, Debug, Default)]
pub struct LibraryDone {
    pub name: String,
    pub files: Vec<PathBuf>,
    pub symbols: usize,
    pub footprints: usize,
    /// Symbols that name a footprint which is in none of the libraries, with its name.
    pub without_footprint: Vec<(String, String)>,
    pub left_out: Vec<LeftOut>,
    pub notes: Vec<String>,
    /// The file that has all of its parts already, so nothing was done.
    pub copy_of: Option<PathBuf>,
}

/// A new folder for the projects next to the source, or in another place if nothing can be
/// written there.
pub fn place_for(source: &Path, other: Option<&Path>) -> PathBuf {
    let source = source.canonicalize().unwrap_or_else(|_| source.to_owned());
    let stem = if source.is_dir() { source.file_name() } else { source.file_stem() };
    let name = format!("{} (imported)", stem.unwrap_or_default().to_string_lossy());
    let beside = free_folder(source.parent().unwrap_or(Path::new("")), name.trim_start());
    match (fs::create_dir(&beside), other) {
        (Err(_), Some(other)) => free_folder(other, name.trim_start()),
        _ => beside,
    }
}

impl Plan {
    /// Makes projects of all designs in `folder`, which has to be new or empty, and adds the
    /// libraries to those of the user, or leaves them out without a store. `go_on` is told how far
    /// it is, and can stop it.
    pub fn run(
        &self,
        folder: &Path,
        store: Option<&Store>,
        go_on: &(dyn Fn(Progress) -> bool + Sync),
    ) -> io::Result<Done> {
        if folder.read_dir().is_ok_and(|mut all| all.next().is_some()) {
            let there = format!("{} is not empty", folder.display());
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, there));
        }
        fs::create_dir_all(folder)?;
        let total = self.designs.len() + store.map_or(0, |_| self.libraries.len());
        let count = AtomicUsize::new(0);
        let one_done = |last: &str| {
            let done = count.fetch_add(1, Ordering::Relaxed) + 1;
            go_on(Progress { done, total, last: last.to_owned() })
        };
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let threads = threads.min(MOST_AT_ONCE);
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).stack_size(STACK).build();
        let pool = pool.map_err(io::Error::other)?;
        let stopped = || io::Error::new(io::ErrorKind::Interrupted, "stopped");
        let mut out = pool.install(|| {
            let bring = |design: &Design| {
                let done = bring(design, folder);
                one_done(&design.shown.to_string_lossy()).then(|| (design.clone(), done))
            };
            // One after the other as threads get free: large and small ones are mixed.
            let designs = self.designs.par_iter().with_max_len(1).map(bring);
            let designs: Option<Vec<_>> = designs.collect::<Vec<_>>().into_iter().collect();
            let mut out = Done { designs: designs.ok_or_else(stopped)?, ..Done::default() };
            let Some(store) = store else { return Ok(out) };
            let source = folder.file_name().unwrap_or_default().to_string_lossy();
            let source = source.trim_end_matches(" (imported)");
            let libraries =
                AssertUnwindSafe(|| libraries::bring(&self.libraries, source, store, &one_done));
            match catch_unwind(libraries) {
                Ok(Ok(libraries)) => out.libraries = libraries,
                Ok(Err(e)) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                Ok(Err(e)) => out.library_error = Some(e.to_string()),
                Err(e) => out.library_error = Some(said(&*e)),
            }
            Ok(out)
        })?;
        folder.clone_into(&mut out.folder);
        out.left.clone_from(&self.unreadable);
        for (program, files) in &self.others {
            let why = format!("Files of {program}, which cannot be brought over yet");
            out.left.extend(files.iter().map(|f| (f.clone(), why.clone())));
        }
        if store.is_none() && !self.libraries.is_empty() {
            let files = self.libraries.iter().flatten().map(|f| f.shown.clone());
            let why = "Libraries, where only designs were wanted";
            out.left.extend(files.map(|f| (f, why.to_owned())));
        }
        fs::write(folder.join(NOTES), out.to_string())?;
        Ok(out)
    }
}

/// Imports one design. An error of ours in one of them must not end the others.
fn bring(design: &Design, folder: &Path) -> Result<Imported, String> {
    let goal = folder.join(&design.goal);
    let done = catch_unwind(AssertUnwindSafe(|| import(&design.file, Goal::Folder(&goal))));
    let why = match done {
        Ok(Ok(Some(done))) => return Ok(done),
        Ok(Ok(None)) => "The file cannot be read. It may be damaged, or of another version".into(),
        Ok(Err(e)) => e.to_string(),
        Err(e) => said(&*e),
    };
    // What there is of it would be taken for the whole.
    let _ = fs::remove_dir_all(&goal);
    Err(why)
}

/// What the message of a panic says.
fn said(e: &(dyn Any + Send)) -> String {
    let text = e.downcast_ref::<String>().map(String::as_str);
    let text = text.or_else(|| e.downcast_ref::<&str>().copied()).unwrap_or("no reason is known");
    format!("An error in this program: {text}")
}

impl Done {
    /// The projects that were made.
    pub fn projects(&self) -> impl Iterator<Item = &Imported> {
        self.designs.iter().filter_map(|(_, done)| done.as_ref().ok())
    }

    /// The libraries that have something in them now.
    pub fn new_libraries(&self) -> impl Iterator<Item = &LibraryDone> {
        self.libraries.iter().filter(|l| l.symbols + l.footprints > 0)
    }
}

/// `3 parts`, `1 part`
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// All of it, or lists of a few names only, as in `{done:.8}`.
impl fmt::Display for Done {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let most = f.precision().unwrap_or(usize::MAX);
        let list = |all: &[String]| match all.len().checked_sub(most) {
            Some(more @ 1..) => format!("{} and {more} more", all[..most].join(", ")),
            _ => all.join(", "),
        };
        let failed = self.designs.iter().filter_map(|(d, r)| Some((&d.shown, r.as_ref().err()?)));
        let mut missing: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (file, why) in failed.chain(self.left.iter().map(|(file, why)| (file, why))) {
            missing.entry(why).or_default().push(file.display().to_string());
        }
        if !missing.is_empty() {
            writeln!(f, "Not brought over:")?;
            for (why, files) in missing {
                writeln!(f, "  {why}: {}", list(&files))?;
            }
            writeln!(f)?;
        }
        if let Some(e) = &self.library_error {
            writeln!(f, "The libraries could not be stored: {e}\n")?;
        }
        let projects = self.projects().count();
        writeln!(f, "{}", count(projects, "project", "projects"))?;
        for (design, done) in &self.designs {
            let Ok(done) = done else { continue };
            let place = done.project.strip_prefix(&self.folder).unwrap_or(&done.project);
            write!(f, "  {}, from {} ({})", place.display(), design.shown.display(), done.source)?;
            let lost = done.report.notes.iter().filter(|n| n.level == Level::Lost).count();
            match (lost, done.report.notes.is_empty()) {
                (0, true) => writeln!(f)?,
                (0, false) => writeln!(f, ", with notes in its folder")?,
                (n, _) => {
                    let things = count(n, "thing is", "things are");
                    writeln!(f, ", where {things} missing: see the notes in its folder")?;
                }
            }
        }
        if self.libraries.is_empty() {
            return Ok(());
        }
        let libraries = self.new_libraries().count();
        writeln!(f, "\n{} of your own", count(libraries, "library", "libraries"))?;
        for l in &self.libraries {
            let files: Vec<_> = l.files.iter().map(|f| f.display().to_string()).collect();
            let files = list(&files);
            if let Some(other) = &l.copy_of {
                writeln!(f, "  {files} has the same parts as {}", other.display())?;
                continue;
            }
            let symbols = count(l.symbols, "symbol", "symbols");
            let footprints = count(l.footprints, "footprint", "footprints");
            writeln!(f, "  {}: {symbols} and {footprints}, from {files}", l.name)?;
            for left in &l.left_out {
                writeln!(f, "    not brought over: {}: {}", left.file, left.why)?;
            }
            for note in &l.notes {
                writeln!(f, "    {note}")?;
            }
            if !l.without_footprint.is_empty() {
                let names = l.without_footprint.iter().map(|(s, w)| format!("{s} ({w})"));
                let names: Vec<_> = names.collect();
                let names = list(&names);
                writeln!(f, "    symbols whose footprint is in none of the libraries: {names}")?;
            }
        }
        Ok(())
    }
}
