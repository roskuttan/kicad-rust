//! A program that ends in the middle of the work.

use crate::person::Person;
use ecad_app::document::Document;
use ecad_app::input::Key;
use ecad_app::question::{Next, Question};
use ecad_app::rescue::Rescue;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("ecad-lost-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// What is kept there, without the folders of programs that keep nothing.
fn kept(folder: &Path) -> usize {
    let programs = std::fs::read_dir(folder).into_iter().flatten().flatten();
    programs.filter(|p| ["board", "schematic"].iter().any(|h| p.path().join(h).exists())).count()
}

impl Person {
    /// Opens a schematic and the board beside it. Gives the path of the board.
    fn with_both(name: &str) -> (Person, PathBuf) {
        let (mut p, folder) = Person::with_schematic(&format!("lost-{name}"));
        let path = folder.join("test.kicad_pcb");
        std::fs::write(&path, crate::project::board()).unwrap();
        p.app.meet(Document::open(&path).unwrap());
        (p, path)
    }

    fn keeps_work_in(&mut self, folder: &Path) {
        self.app.rescue = Some(Rescue::new(folder).expect("a folder can be made"));
    }

    fn waits_until_kept(&mut self) {
        self.wait(1.7);
        while !self.app.rescue.as_ref().is_some_and(Rescue::is_done) {
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
        self.wait(0.05);
    }

    fn waits_for_files(&mut self) {
        while self.app.is_loading() || self.app.is_loading_other() {
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
        self.wait(0.05);
    }

    /// Moves a part on both sides of the project.
    fn changes_both(&mut self) {
        self.presses(Key::Tab);
        self.wait(0.5);
        self.clicks(40.0, 20.0);
        self.drags([40.0, 20.0], [40.0, 30.0]);
        self.presses(Key::Tab);
        self.wait(0.5);
        self.changes_the_page();
        assert!(
            self.app
                .doc
                .iter()
                .chain(self.app.other.iter().map(|o| &o.doc))
                .all(Document::is_unsaved)
        );
    }

    fn changes_the_page(&mut self) {
        assert!(self.doc().is_schematic());
        self.clicks(76.2, 50.8);
        self.presses(Key::Delete);
        assert!(self.doc().is_unsaved());
    }

    /// How far R2 was moved, and how many symbols are left.
    fn work(&self) -> (i32, usize) {
        let docs = || self.app.doc.iter().chain(self.app.other.iter().map(|o| &o.doc));
        let board = docs().find(|d| !d.is_schematic()).expect("there is a board");
        let pages = docs().find_map(|d| d.pages.as_ref()).expect("there is a schematic");
        let part = board.board.footprint("R2").expect("it is there");
        (part.transform.translate.y, pages.design.pages[0].1.symbols.len())
    }
}

/// Does the work of a program that is killed. Only runs as a part of the next test.
#[test]
#[ignore = "is started by another test"]
fn victim() {
    let Some(folder) = std::env::var_os("ECAD_VICTIM") else { return };
    let (mut p, path) = Person::with_both("killed");
    p.keeps_work_in(Path::new(&folder));
    p.changes_both();
    p.waits_until_kept();
    let (y, symbols) = p.work();
    println!("\nready {y} {symbols} {}", path.display());
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn work_outlives_a_killed_program() {
    let folder = folder("killed");
    let mut victim = Command::new(std::env::current_exe().expect("this is a program"))
        .args(["rescue::victim", "--exact", "--ignored", "--nocapture"])
        .env("ECAD_VICTIM", &folder)
        .stdout(Stdio::piped())
        .spawn()
        .expect("it can run again");
    let said = BufReader::new(victim.stdout.take().expect("it speaks"));
    let ready = said.lines().map_while(Result::ok).find(|l| l.starts_with("ready"));
    victim.kill().expect("it runs");
    victim.wait().expect("it ends");
    let ready = ready.expect("it got ready");
    let words: Vec<&str> = ready.splitn(4, ' ').collect();
    let work = (words[1].parse().unwrap(), words[2].parse().unwrap());
    let board = PathBuf::from(words[3]);
    let before = std::fs::read_to_string(&board).unwrap();
    let page = std::fs::read_to_string(board.with_extension("kicad_sch")).unwrap();

    // The next start asks at once, and gives everything back.
    let (mut p, _) = Person::with_both("after");
    p.keeps_work_in(&folder);
    p.wait(0.05);
    assert_eq!(p.app.question, Some(Question::Lost));
    p.presses(Key::Enter);
    p.waits_for_files();
    assert_eq!(p.work(), work);
    assert!(p.doc().is_schematic() && p.doc().is_unsaved());
    assert_eq!(std::fs::read_to_string(&board).unwrap(), before, "files are not touched");
    assert_eq!(std::fs::read_to_string(board.with_extension("kicad_sch")).unwrap(), page);
    p.waits_until_kept();
    p.wait(1.0);
    assert_eq!(kept(&folder), 1, "it has moved to the folder of this program");

    p.command('s');
    p.waits_until_kept();
    assert!(!p.app.is_unsaved());
    assert_eq!(kept(&folder), 0);
    let saved = Document::open(&board).unwrap();
    assert_eq!(saved.board.footprint("R2").unwrap().transform.translate.y, work.0);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn only_what_is_not_saved_is_kept() {
    let folder = folder("saved");
    let (mut p, _) = Person::with_both("kept");
    p.keeps_work_in(&folder);
    p.wait(2.0);
    assert_eq!(kept(&folder), 0);
    p.changes_the_page();
    p.waits_until_kept();
    assert_eq!(kept(&folder), 1);
    p.command('z');
    p.waits_until_kept();
    assert_eq!(kept(&folder), 0, "it is as in the file again");

    // Another program that runs at the same time does not take it for lost.
    p.command('y');
    p.waits_until_kept();
    let (mut q, _) = Person::with_both("kept-too");
    q.keeps_work_in(&folder);
    q.wait(0.1);
    assert_eq!(q.app.question, None);
    q.app.rescue.take().unwrap().end();

    // Whoever leaves without saving means it.
    p.app.leave(Next::Close);
    p.app.rescue.take().unwrap().end();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
}

#[test]
fn lost_work_can_wait_or_go() {
    let folder = folder("wait");
    let (mut p, path) = Person::with_both("wait");
    p.keeps_work_in(&folder);
    p.changes_the_page();
    p.waits_until_kept();
    let file = path.with_extension("kicad_sch");
    drop(p);

    let (mut p, _) = Person::with_both("wait-next");
    p.keeps_work_in(&folder);
    p.wait(0.05);
    p.presses(Key::Escape);
    p.wait(0.1);
    assert_eq!((p.app.question.clone(), kept(&folder)), (None, 1));
    p.app.rescue.take().unwrap().end();

    // A file that was changed since then is not overwritten silently.
    p.keeps_work_in(&folder);
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{text}\n")).unwrap();
    p.wait(0.05);
    p.presses(Key::Enter);
    p.waits_for_files();
    p.command('s');
    assert_eq!(p.app.question, Some(Question::ChangedElsewhere(None)));
    p.presses(Key::Escape);
    p.app.rescue = None;

    p.keeps_work_in(&folder);
    let lost = &p.app.rescue.as_ref().unwrap().lost;
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0].age(), "less than a minute ago");
    let _ = std::fs::remove_dir_all(folder);
}
