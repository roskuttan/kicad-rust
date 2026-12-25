//! Keeps work that is not saved, so that a crash or a power cut costs a few seconds at most.
//!
//! Each running program has a folder of its own, far from the projects, and holds a lock on it.
//! The lock goes with the program, however that ends. So a folder that nobody holds has work that
//! was never saved, and the next start offers to bring it back. The files of the project are never
//! touched.

use crate::app::App;
use crate::change::{Stamp, Versions};
use crate::document::Document;
use crate::question::Question;
use ecad_board::Board;
use ecad_schematic::{Design, Page};
use ecad_sexpr::{Doc, Style};
use std::ffi::c_void;
use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Seconds from a change until it is written down. Changes in between go along.
const REST: f64 = 1.5;
/// A folder without anything in it may be one that a program is just setting up.
const FRESH: Duration = Duration::from_secs(3600);
const NAMES: [&str; 2] = ["board", "schematic"];

/// A state of a document. Holding on to it keeps another state from getting the same address.
enum State {
    Board(Weak<Board>),
    Sheets(Weak<ecad_schematic::Nets>),
}

impl State {
    fn of(doc: &Document) -> State {
        match &doc.pages {
            Some(p) => State::Sheets(Arc::downgrade(&p.nets)),
            None => State::Board(Arc::downgrade(&doc.board)),
        }
    }

    fn address(&self) -> *const c_void {
        match self {
            State::Board(b) => b.as_ptr().cast(),
            State::Sheets(n) => n.as_ptr().cast(),
        }
    }
}

/// What a document has that its files have not.
enum Unsaved {
    Board(Arc<Board>),
    Pages(Vec<(PathBuf, Option<Stamp>, Doc)>),
}

struct Job {
    /// The place in `NAMES`.
    half: usize,
    /// `None` if everything is saved.
    work: Option<(PathBuf, Option<Stamp>, Unsaved)>,
}

pub struct Rescue {
    folder: PathBuf,
    /// Held as long as the program runs.
    _lock: File,
    jobs: Option<Sender<Job>>,
    writer: Option<std::thread::JoinHandle<()>>,
    busy: Arc<AtomicBool>,
    /// Why the last state could not be written down.
    trouble: Arc<Mutex<Option<String>>>,
    has_warned: bool,
    kept: [Option<State>; 2],
    due: Option<f64>,
    /// Work of programs that ended before it was saved, the newest first.
    pub lost: Vec<Lost>,
    /// Work that is open again, until it is written down in the new folder.
    returning: Option<Lost>,
}

/// Work that was not saved when a program ended.
#[derive(Debug)]
pub struct Lost {
    folder: PathBuf,
    _lock: File,
    docs: Vec<LostDoc>,
    when: SystemTime,
}

/// A document with files that take the place of those on the disk.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LostDoc {
    pub path: PathBuf,
    /// The file on the disk as it was, what it is, and where its unsaved state lies.
    files: Vec<(Option<Stamp>, PathBuf, PathBuf)>,
}

impl Lost {
    /// The project that it belongs to.
    pub fn name(&self) -> String {
        let name = self.docs.first().and_then(|d| d.path.file_stem());
        name.unwrap_or_default().to_string_lossy().into_owned()
    }

    /// How long ago it was, in words.
    pub fn age(&self) -> String {
        let minutes = self.when.elapsed().unwrap_or_default().as_secs() / 60;
        let (n, unit) = match minutes {
            0 => return "less than a minute ago".to_owned(),
            m if m < 60 => (m, "minute"),
            m if m < 48 * 60 => (m / 60, "hour"),
            m => (m / 60 / 24, "day"),
        };
        format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
    }
}

/// One line for each thing. A path with a line break in it is `None`, as it could not be read again.
fn describe(path: &Path, files: &[(Option<Stamp>, PathBuf, String)]) -> Option<String> {
    let line = |p: &Path| p.to_str().filter(|s| !s.contains('\n')).map(str::to_owned);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut out = format!("time {}\ndoc {}\n", now.as_secs(), line(path)?);
    for (stamp, original, copy) in files {
        let stamp = stamp.map_or("-".to_owned(), |s| s.write());
        out += &format!("file {copy} {stamp} {}\n", line(original)?);
    }
    out += "end\n";
    Some(out)
}

fn understand(folder: &Path) -> Option<(SystemTime, LostDoc)> {
    let text = fs::read_to_string(folder.join("about")).ok()?;
    let mut doc = LostDoc { path: PathBuf::new(), files: Vec::new() };
    let mut when = UNIX_EPOCH;
    for line in text.strip_suffix("end\n")?.lines() {
        match line.split_once(' ')? {
            ("time", t) => when += Duration::from_secs(t.parse().ok()?),
            ("doc", path) => doc.path = path.into(),
            ("file", rest) => {
                let (copy, rest) = rest.split_once(' ')?;
                let (stamp, original) = rest.split_once(' ')?;
                doc.files.push((Stamp::parse(stamp), original.into(), folder.join(copy)));
            }
            _ => {}
        }
    }
    (!doc.files.is_empty() && doc.files.iter().all(|f| f.2.is_file())).then_some((when, doc))
}

fn put(path: &Path, text: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(text)?;
    file.sync_all()
}

/// Writes new copies next to the old ones, and only then a new list of them. So there is a whole
/// state at any time.
fn keep(
    folder: &Path,
    count: usize,
    path: &Path,
    stamp: Option<Stamp>,
    work: Unsaved,
) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let mut files = Vec::new();
    match work {
        Unsaved::Board(board) => {
            let text = board.doc.write(Style::Normal);
            drop(board);
            files.push((stamp, path.to_owned(), format!("{count}.kicad_pcb"), text));
        }
        Unsaved::Pages(pages) => {
            for (i, (original, stamp, doc)) in pages.into_iter().enumerate() {
                let text = doc.write(Style::Normal);
                files.push((stamp, original, format!("{count}-{i}.kicad_sch"), text));
            }
        }
    }
    for (_, _, copy, text) in &files {
        put(&folder.join(copy), text.as_bytes())?;
    }
    let files: Vec<_> =
        files.into_iter().map(|(s, original, copy, _)| (s, original, copy)).collect();
    let about = describe(path, &files)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "this path cannot be kept"))?;
    put(&folder.join("about.new"), about.as_bytes())?;
    fs::rename(folder.join("about.new"), folder.join("about"))?;
    for old in fs::read_dir(folder)?.flatten() {
        let name = old.file_name();
        if name != "about" && !files.iter().any(|f| *f.2 == *name) {
            let _ = fs::remove_file(old.path());
        }
    }
    Ok(())
}

/// Takes away what one half has kept. The list goes first, so that no half of it is left.
fn forget(folder: &Path) {
    let _ = fs::remove_file(folder.join("about"));
    let _ = fs::remove_dir_all(folder);
}

/// Folders in `root` that no program holds any more, and that have something to bring back.
fn find(root: &Path) -> Vec<Lost> {
    let mut out = Vec::new();
    for dir in fs::read_dir(root).into_iter().flatten().flatten() {
        let folder = dir.path();
        let Ok(lock) = File::options().read(true).write(true).open(folder.join("lock")) else {
            continue;
        };
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock | TryLockError::Error(_)) => continue,
        }
        let found: Vec<_> =
            NAMES.iter().rev().filter_map(|n| understand(&folder.join(n))).collect();
        if let Some(when) = found.iter().map(|f| f.0).max() {
            let docs = found.into_iter().map(|f| f.1).collect();
            out.push(Lost { folder, _lock: lock, docs, when });
        } else if dir
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > FRESH))
        {
            forget(&folder);
        }
    }
    out.sort_by_key(|l| std::cmp::Reverse(l.when));
    out
}

impl Rescue {
    /// Keeps things in a new folder in `root`, and looks there for work that was lost.
    pub fn new(root: &Path) -> io::Result<Rescue> {
        fs::create_dir_all(root)?;
        let lost = find(root);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let folder = root.join(format!("{}-{}", now.as_nanos(), std::process::id()));
        fs::create_dir(&folder)?;
        let lock = File::create(folder.join("lock"))?;
        lock.lock()?;
        let (jobs, todo) = channel::<Job>();
        let busy = Arc::new(AtomicBool::new(false));
        let trouble = Arc::new(Mutex::new(None));
        let (own, writing, wrong) = (folder.clone(), busy.clone(), trouble.clone());
        let writer = std::thread::spawn(move || {
            for (count, job) in todo.into_iter().enumerate() {
                let folder = own.join(NAMES[job.half]);
                let result = match job.work {
                    Some((path, stamp, work)) => keep(&folder, count, &path, stamp, work),
                    None => {
                        forget(&folder);
                        Ok(())
                    }
                };
                if let Ok(mut wrong) = wrong.lock() {
                    *wrong = result.err().map(|e| e.to_string());
                }
                writing.store(false, SeqCst);
            }
        });
        Ok(Rescue {
            folder,
            _lock: lock,
            jobs: Some(jobs),
            writer: Some(writer),
            busy,
            trouble,
            has_warned: false,
            kept: [None, None],
            due: None,
            lost,
            returning: None,
        })
    }

    /// For a program that ends as it should: nothing has to be brought back.
    pub fn end(mut self) {
        self.jobs = None;
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        self.forget_returned();
        for half in NAMES {
            forget(&self.folder.join(half));
        }
        let _ = fs::remove_dir_all(&self.folder);
    }

    fn trouble(&self) -> Option<String> {
        self.trouble.lock().ok()?.clone()
    }

    fn forget_returned(&mut self) {
        if let Some(old) = self.returning.take() {
            forget(&old.folder);
        }
    }

    /// Whether the last state has been written down.
    pub fn is_done(&self) -> bool {
        self.due.is_none() && !self.busy.load(SeqCst)
    }
}

impl App {
    /// Seconds until unsaved work is to be written down.
    pub(crate) fn time_to_keep_work(&self) -> Option<f64> {
        let rescue = self.rescue.as_ref()?;
        // Writing takes a moment for large boards. It is asked again until that is done.
        let due = rescue.due.or(rescue.returning.as_ref().map(|_| self.now + 0.5))?;
        Some((due - self.now).max(0.1))
    }

    pub(crate) fn keep_work(&mut self) {
        self.offer_lost();
        let is_reading = self.is_loading() || self.is_loading_other();
        let now = self.now;
        let halves = || self.doc.iter().chain(self.other.iter().map(|o| &o.doc));
        let docs = [false, true]
            .map(|pages| halves().find(|d| d.is_schematic() == pages && d.is_unsaved()));
        let Some(rescue) = &mut self.rescue else { return };
        let is_new = [0, 1].map(|i| {
            let kept = rescue.kept[i].as_ref().map(State::address);
            kept != docs[i].map(|d| State::of(d).address())
        });
        let Some(half) = is_new.iter().position(|n| *n) else {
            rescue.due = None;
            // What was brought back has its new place.
            if !is_reading && rescue.is_done() && rescue.trouble().is_none() {
                rescue.forget_returned();
            }
            return;
        };
        if rescue.busy.load(SeqCst) || now < *rescue.due.get_or_insert(now + REST) {
            return;
        }
        rescue.kept[half] = docs[half].map(State::of);
        if is_new != [true, true] {
            rescue.due = None;
        }
        let work = docs[half].map(|d| {
            let path = std::path::absolute(&d.path).unwrap_or_else(|_| d.path.clone());
            (path, d.versions.stamp, d.unsaved())
        });
        rescue.busy.store(true, SeqCst);
        if let Some(jobs) = &rescue.jobs {
            let _ = jobs.send(Job { half, work });
        }
    }

    /// Asks about lost work before anything else is begun.
    fn offer_lost(&mut self) {
        let is_busy = self.is_loading() || self.is_unsaved() || self.question.is_some();
        let Some(rescue) = &mut self.rescue else { return };
        if !rescue.has_warned
            && let Some(e) = rescue.trouble()
        {
            rescue.has_warned = true;
            let words = format!("Unsaved work cannot be kept safe: {e}. Save often");
            return self.tell(words, true);
        }
        let has_lost = !rescue.lost.is_empty();
        if has_lost && !is_busy {
            self.question = Some(Question::Lost);
        }
    }

    pub(crate) fn bring_back(&mut self) {
        let Some(rescue) = &mut self.rescue else { return };
        if rescue.lost.is_empty() {
            return;
        }
        let lost = rescue.lost.remove(0);
        // One project is open at a time, so others are asked about at the next start.
        rescue.lost.clear();
        self.recovering = lost.docs.clone();
        rescue.returning = Some(lost);
        if let Some(first) = self.recovering.first() {
            self.open(first.path.clone());
        }
    }

    pub(crate) fn throw_away(&mut self) {
        let Some(rescue) = &mut self.rescue else { return };
        if !rescue.lost.is_empty() {
            forget(&rescue.lost.remove(0).folder);
        }
    }

    /// Leaves it for the next start.
    pub(crate) fn ask_later(&mut self) {
        if let Some(rescue) = &mut self.rescue {
            rescue.lost.clear();
        }
    }

    /// It could not be opened, so what was kept has to stay where it is.
    pub(crate) fn stays_lost(&mut self) {
        self.recovering.clear();
        if let Some(rescue) = &mut self.rescue {
            rescue.returning = None;
        }
    }

    /// What takes the place of the files of this document.
    pub(crate) fn recovered(&mut self, path: &Path) -> Option<LostDoc> {
        let i = self.recovering.iter().position(|d| d.path == path)?;
        Some(self.recovering.remove(i))
    }
}

impl Document {
    fn unsaved(&self) -> Unsaved {
        let Some(pages) = &self.pages else { return Unsaved::Board(self.board.clone()) };
        let mut touched: Vec<usize> = self.touched.iter().copied().collect();
        touched.sort_unstable();
        let page = |i: usize| {
            pages.design.is_used(i).then_some(())?;
            let (path, page) = pages.design.pages.get(i)?;
            let stamp = self.versions.page_stamps.get(i).copied().flatten();
            Some((path.clone(), stamp, page.doc.clone()))
        };
        Unsaved::Pages(touched.into_iter().filter_map(page).collect())
    }

    /// Opens a document with the work that was not saved.
    pub(crate) fn recover(lost: &LostDoc) -> Result<Document, String> {
        let read = |copy: &Path| fs::read_to_string(copy).map_err(|e| e.to_string());
        if lost.path.extension().is_none_or(|e| e != "kicad_sch") {
            let (stamp, _, copy) = lost.files.first().ok_or("nothing was kept")?;
            let board = Board::open_as(&lost.path, read(copy)?).map_err(|e| e.to_string())?;
            let mut doc = Document::new(lost.path.clone(), board);
            doc.versions = Versions::unsaved();
            doc.versions.stamp = *stamp;
            return Ok(doc);
        }
        let mut known = Vec::new();
        for (_, original, copy) in &lost.files {
            let page = Page::parse(read(copy)?).map_err(|e| e.to_string())?;
            known.push((original.clone(), page));
        }
        let design = Design::load_with(&lost.path, known).map_err(|e| e.to_string())?;
        let mut doc = Document::schematic(lost.path.clone(), design);
        doc.versions = Versions::unsaved();
        doc.versions.page_stamps = doc.page_stamps();
        for (stamp, original, _) in &lost.files {
            let pages = doc.pages.iter().flat_map(|p| &p.design.pages);
            if let Some(i) = pages.into_iter().position(|(p, _)| p == original) {
                doc.versions.page_stamps[i] = *stamp;
                doc.touched.insert(i);
            }
        }
        Ok(doc)
    }
}
